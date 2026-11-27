use crate::config::{AppConfigStore, Config, ConfigSource};
use crate::index::MediaIndex;
use crate::mdns::{MdnsHandle, MDNS_HOSTNAME};
use crate::metadata::TmdbClient;
use crate::network::{default_lan_base_url, detect_primary_lan_ip};
use crate::routes::{create_router_with_options, RouterOptions};
use crate::scanner::MediaScanner;
use crate::streamer::StreamTracker;
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerControlCommand {
    Shutdown,
    Restart,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ServerStatus {
    Stopped,
    Running {
        port: u16,
        base_url: String,
        lan_url: String,
        lan_ip: Option<String>,
        started_at: String,
    },
    Error {
        message: String,
    },
}

struct RunningInstance {
    config: Config,
    config_source: ConfigSource,
    scanner: Arc<MediaScanner>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    server_task: JoinHandle<()>,
    control_task: JoinHandle<()>,
}

/// Manages an in-process Lanio server lifecycle (start, stop, restart, rescan,
/// and active-stream inspection) without terminating the host process.
#[derive(Clone)]
pub struct ServerController {
    op_lock: Arc<Mutex<()>>,
    inner: Arc<Mutex<Option<RunningInstance>>>,
    last_source: Arc<Mutex<Option<(Config, ConfigSource)>>>,
    status: Arc<RwLock<ServerStatus>>,
    stream_tracker: Arc<StreamTracker>,
}

impl Default for ServerController {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerController {
    pub fn new() -> Self {
        Self {
            op_lock: Arc::new(Mutex::new(())),
            inner: Arc::new(Mutex::new(None)),
            last_source: Arc::new(Mutex::new(None)),
            status: Arc::new(RwLock::new(ServerStatus::Stopped)),
            stream_tracker: Arc::new(StreamTracker::new()),
        }
    }

    pub fn status(&self) -> ServerStatus {
        self.status
            .read()
            .map(|s| s.clone())
            .unwrap_or(ServerStatus::Stopped)
    }

    pub fn stream_tracker(&self) -> Arc<StreamTracker> {
        Arc::clone(&self.stream_tracker)
    }

    pub fn active_stream_count(&self) -> usize {
        self.stream_tracker.active_count()
    }

    pub fn is_streaming_recently(&self, within_secs: u64) -> bool {
        self.stream_tracker.is_streaming_recently(within_secs)
    }

    pub async fn current_config(&self) -> Option<Config> {
        let guard = self.inner.lock().await;
        if let Some(ref inst) = *guard {
            return Some(inst.config.clone());
        }
        drop(guard);
        self.last_source
            .lock()
            .await
            .as_ref()
            .map(|(cfg, _)| cfg.clone())
    }

    pub async fn trigger_rescan(&self) -> anyhow::Result<()> {
        let scanner = {
            let guard = self.inner.lock().await;
            guard.as_ref().map(|inst| Arc::clone(&inst.scanner))
        };
        match scanner {
            Some(s) => {
                tokio::spawn(async move {
                    if let Err(e) = s.scan().await {
                        tracing::error!("Rescan failed: {}", e);
                    }
                });
                Ok(())
            }
            None => anyhow::bail!("Server is not running"),
        }
    }

    pub async fn start_from_source(
        &self,
        config_source: ConfigSource,
        listener: Option<TcpListener>,
    ) -> anyhow::Result<ServerStatus> {
        let config = match &config_source {
            ConfigSource::JsonFile(p) => AppConfigStore::load_or_init_json(p)?,
            ConfigSource::EnvFile(_) => Config::from_env()?,
        };
        self.start(config, config_source, listener).await
    }

    pub fn start(
        &self,
        config: Config,
        config_source: ConfigSource,
        listener: Option<TcpListener>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<ServerStatus>> + Send + '_>> {
        Box::pin(self.start_inner(config, config_source, listener))
    }

    async fn start_inner(
        &self,
        config: Config,
        config_source: ConfigSource,
        listener: Option<TcpListener>,
    ) -> anyhow::Result<ServerStatus> {
        let _op = self.op_lock.lock().await;
        self.start_locked(config, config_source, listener).await
    }

    fn start_locked(
        &self,
        config: Config,
        config_source: ConfigSource,
        listener: Option<TcpListener>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<ServerStatus>> + Send + '_>> {
        Box::pin(self.start_locked_impl(config, config_source, listener))
    }

    async fn start_locked_impl(
        &self,
        config: Config,
        config_source: ConfigSource,
        listener: Option<TcpListener>,
    ) -> anyhow::Result<ServerStatus> {
        self.stop_locked().await;

        let mut config = config.normalized();

        let listener = match listener {
            Some(l) => l,
            None => {
                let addr = format!("0.0.0.0:{}", config.port);
                match TcpListener::bind(&addr).await {
                    Ok(l) => l,
                    Err(e) => {
                        let msg = if e.kind() == std::io::ErrorKind::AddrInUse {
                            format!(
                                "Port {} is already in use by another process (close any other Lanio instance or change the port in Server Setup)",
                                config.port
                            )
                        } else {
                            format!("Failed to bind {}: {}", addr, e)
                        };
                        if let Ok(mut st) = self.status.write() {
                            *st = ServerStatus::Error {
                                message: msg.clone(),
                            };
                        }
                        return Err(anyhow::anyhow!(msg));
                    }
                }
            }
        };

        let local_addr = listener.local_addr()?;
        config.port = local_addr.port();
        let is_loopback_only = local_addr.ip().is_loopback();

        let lan_ip = detect_primary_lan_ip();
        let lan_url = default_lan_base_url(config.port);
        let base_url = config
            .public_url
            .clone()
            .or_else(|| config.base_url.clone())
            .unwrap_or_else(|| lan_url.clone());

        let config_arc = Arc::new(config.clone());
        let cache_path = match &config_source {
            ConfigSource::JsonFile(p) => Some(p.with_file_name("tmdb-cache.json")),
            ConfigSource::EnvFile(p) => Some(p.with_file_name(".lanio-tmdb-cache.json")),
        };
        let tmdb_client = Arc::new(TmdbClient::with_cache_file(
            config_arc.tmdb_api_key.clone(),
            config_arc.tmdb_base_url.clone(),
            config_arc.tmdb_image_base_url.clone(),
            cache_path,
        ));
        let index = Arc::new(MediaIndex::new());
        let scanner = Arc::new(MediaScanner::new(
            Arc::clone(&index),
            Arc::clone(&tmdb_client),
            Arc::clone(&config_arc),
        ));

        let (control_tx, mut control_rx) = mpsc::unbounded_channel();
        let app = create_router_with_options(
            Arc::clone(&scanner),
            Arc::clone(&config_arc),
            RouterOptions {
                config_source: config_source.clone(),
                stream_tracker: Arc::clone(&self.stream_tracker),
                control_tx: Some(control_tx),
            },
        );

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let scanner_for_serve = Arc::clone(&scanner);
        let status_for_serve = Arc::clone(&self.status);
        let mdns_handle = if is_loopback_only {
            None
        } else {
            MdnsHandle::start(config.port)
        };
        if mdns_handle.is_some() {
            tracing::info!("Phone console also reachable via http://{}:{}", MDNS_HOSTNAME, config.port);
        }

        let server_task = tokio::spawn(async move {
            let _mdns_guard = mdns_handle;
            let serve = axum::serve(listener, app).with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            });
            if let Err(e) = serve.await {
                tracing::error!("Lanio HTTP server error: {}", e);
                if let Ok(mut st) = status_for_serve.write() {
                    *st = ServerStatus::Error {
                        message: e.to_string(),
                    };
                }
            }
            scanner_for_serve.stop();
        });

        let controller_clone = self.clone();
        let control_task = tokio::spawn(async move {
            if let Some(cmd) = control_rx.recv().await {
                match cmd {
                    ServerControlCommand::Shutdown => {
                        tracing::info!("In-process server shutdown requested");
                        tokio::spawn(async move {
                            controller_clone.stop().await;
                        });
                    }
                    ServerControlCommand::Restart => {
                        tracing::info!("In-process server restart requested");
                        tokio::spawn(async move {
                            if let Err(e) = controller_clone.restart(None).await {
                                tracing::error!("In-process server restart failed: {}", e);
                            }
                        });
                    }
                }
            }
        });

        let running_status = ServerStatus::Running {
            port: config.port,
            base_url,
            lan_url,
            lan_ip,
            started_at: scanner
                .started_at
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        };

        *self.last_source.lock().await = Some((config.clone(), config_source.clone()));
        *self.inner.lock().await = Some(RunningInstance {
            config,
            config_source,
            scanner: Arc::clone(&scanner),
            shutdown_tx: Some(shutdown_tx),
            server_task,
            control_task,
        });

        if let Ok(mut st) = self.status.write() {
            *st = running_status.clone();
        }

        // Run initial scan + file watcher in background so HTTP server & UI come online immediately
        tokio::spawn(async move {
            scanner.start().await;
        });

        tracing::info!("Lanio server controller started on {}", local_addr);
        Ok(running_status)
    }

    pub async fn stop(&self) {
        let _op = self.op_lock.lock().await;
        self.stop_locked().await;
    }

    async fn stop_locked(&self) {
        let instance = { self.inner.lock().await.take() };
        if let Some(mut inst) = instance {
            inst.scanner.stop();
            if let Some(tx) = inst.shutdown_tx.take() {
                let _ = tx.send(());
            }
            let _ = inst.server_task.await;
            inst.control_task.abort();
            tracing::info!("Lanio server controller stopped");
        }
        if let Ok(mut st) = self.status.write() {
            *st = ServerStatus::Stopped;
        }
    }

    pub async fn restart(&self, override_config: Option<Config>) -> anyhow::Result<ServerStatus> {
        let _op = self.op_lock.lock().await;
        let saved = {
            let guard = self.inner.lock().await;
            if let Some(ref inst) = *guard {
                Some((inst.config.clone(), inst.config_source.clone()))
            } else {
                drop(guard);
                self.last_source.lock().await.clone()
            }
        };

        let (prev_cfg, source) = saved
            .ok_or_else(|| anyhow::anyhow!("Cannot restart: server has not been started yet"))?;

        self.stop_locked().await;

        let next_cfg = match override_config {
            Some(c) => c,
            None => source.load().unwrap_or(prev_cfg),
        };

        self.start_locked(next_cfg, source, None).await
    }
}
