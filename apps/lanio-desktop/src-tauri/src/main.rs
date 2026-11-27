#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop_prefs;
mod windows_host;

use desktop_prefs::{
    is_windows_startup_enabled, load_desktop_prefs, save_desktop_prefs,
    set_windows_startup_enabled, DesktopPrefs,
};
use lanio::config::{AppConfigStore, Config, ConfigSource};
use lanio::controller::{ServerController, ServerStatus};
use lanio::mdns::MDNS_HOSTNAME;
use lanio::network::{default_lan_base_url, detect_primary_lan_ip};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use windows_host::{
    allow_port_in_firewall, apply_sleep_prevention, check_firewall_rule, generate_qr_svg,
    open_url_in_browser,
};

struct AppState {
    controller: ServerController,
    config_path: PathBuf,
    prefs: Arc<RwLock<DesktopPrefs>>,
    sleep_guard_active: Arc<AtomicBool>,
}

#[derive(Serialize)]
struct ConfigView {
    media_path: String,
    media_path_exists: bool,
    extra_media_paths: Vec<String>,
    port: u16,
    base_url: String,
    public_url: String,
    poster_url: String,
    scan_cron: String,
    unmatched_catalog: bool,
    has_tmdb_api_key: bool,
    password_set: bool,
    config_path: String,
}

#[derive(Serialize)]
struct DashboardState {
    server_status: ServerStatus,
    config: ConfigView,
    config_exists: bool,
    desktop_prefs: DesktopPrefs,
    lan_ip: Option<String>,
    phone_url: String,
    mdns_url: Option<String>,
    local_url: String,
    manifest_url: String,
    phone_qr_svg: String,
    stremio_qr_svg: String,
    active_streams: usize,
    sleep_guard_active: bool,
    firewall_allowed: bool,
    windows_startup: bool,
}

#[derive(Deserialize)]
struct SaveServerConfigPayload {
    media_path: String,
    extra_media_paths: Option<Vec<String>>,
    port: u16,
    base_url: Option<String>,
    public_url: Option<String>,
    tmdb_api_key: Option<String>,
    password: Option<String>,
    clear_password: Option<bool>,
    poster_url: Option<String>,
    scan_cron: Option<String>,
    unmatched_catalog: Option<bool>,
    start_now: Option<bool>,
}

#[derive(Deserialize)]
struct UpdatePrefsPayload {
    auto_start_server: bool,
    minimize_to_tray: bool,
    prevent_sleep_while_streaming: bool,
    windows_startup: bool,
}

fn load_effective_config(state: &AppState) -> Config {
    if state.config_path.exists() {
        AppConfigStore::load_json(&state.config_path).unwrap_or_default()
    } else {
        Config::default()
    }
}

fn build_dashboard_state(state: &AppState) -> DashboardState {
    let status = state.controller.status();
    let cfg = load_effective_config(state);
    let config_exists = state.config_path.exists();
    let prefs = state
        .prefs
        .read()
        .map(|p| p.clone())
        .unwrap_or_default();

    let lan_ip = detect_primary_lan_ip();
    let port = match &status {
        ServerStatus::Running { port, .. } => *port,
        _ => cfg.port,
    };

    let phone_url = cfg
        .public_url
        .clone()
        .or_else(|| cfg.base_url.clone())
        .unwrap_or_else(|| default_lan_base_url(port));
    let phone_url_clean = phone_url.trim_end_matches('/').to_string();
    let local_url = format!("http://127.0.0.1:{}", port);

    let manifest_url = match cfg.auth_token {
        Some(ref tok) => format!("{}/{}/manifest.json", phone_url_clean, tok),
        None => format!("{}/manifest.json", phone_url_clean),
    };

    let phone_qr_svg = generate_qr_svg(&phone_url_clean).unwrap_or_default();
    let stremio_qr_svg = generate_qr_svg(&manifest_url).unwrap_or_default();
    let mdns_url = lan_ip
        .as_ref()
        .map(|_| format!("http://{}:{}", MDNS_HOSTNAME, port));

    DashboardState {
        server_status: status,
        config: ConfigView {
            media_path: cfg.media_path.to_string_lossy().to_string(),
            media_path_exists: cfg.media_path.exists(),
            extra_media_paths: cfg
                .extra_media_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect(),
            port: cfg.port,
            base_url: cfg
                .base_url
                .clone()
                .unwrap_or_else(|| default_lan_base_url(cfg.port)),
            public_url: cfg.public_url.clone().unwrap_or_default(),
            poster_url: cfg.poster_url.clone().unwrap_or_default(),
            scan_cron: cfg.scan_cron.clone().unwrap_or_default(),
            unmatched_catalog: cfg.unmatched_catalog,
            has_tmdb_api_key: !cfg.tmdb_api_key.trim().is_empty(),
            password_set: cfg.auth_token.is_some(),
            config_path: state.config_path.to_string_lossy().to_string(),
        },
        config_exists,
        desktop_prefs: prefs,
        lan_ip,
        phone_url: phone_url_clean,
        mdns_url,
        local_url,
        manifest_url,
        phone_qr_svg,
        stremio_qr_svg,
        active_streams: state.controller.active_stream_count(),
        sleep_guard_active: state.sleep_guard_active.load(Ordering::Relaxed),
        firewall_allowed: check_firewall_rule(port),
        windows_startup: is_windows_startup_enabled(),
    }
}

#[tauri::command]
fn get_dashboard_state(state: State<'_, AppState>) -> DashboardState {
    build_dashboard_state(&state)
}

#[tauri::command]
async fn save_and_apply_config(
    payload: SaveServerConfigPayload,
    state: State<'_, AppState>,
) -> Result<DashboardState, String> {
    let media_trimmed = payload.media_path.trim();
    if media_trimmed.is_empty() {
        return Err("Please choose a media folder path.".to_string());
    }
    if payload.port == 0 {
        return Err("Port must be between 1 and 65535.".to_string());
    }

    let mut cfg = load_effective_config(&state);
    cfg.media_path = PathBuf::from(media_trimmed);
    if let Some(extras) = payload.extra_media_paths {
        cfg.extra_media_paths = extras
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect();
    }
    cfg.port = payload.port;
    cfg.base_url = payload
        .base_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.public_url = payload
        .public_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.poster_url = payload
        .poster_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.scan_cron = payload
        .scan_cron
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(unmatched) = payload.unmatched_catalog {
        cfg.unmatched_catalog = unmatched;
    }
    if let Some(ref key) = payload.tmdb_api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            cfg.tmdb_api_key = trimmed.to_string();
        }
    }
    if payload.clear_password.unwrap_or(false) {
        cfg.password = None;
    } else if let Some(ref pw) = payload.password {
        let trimmed = pw.trim();
        if !trimmed.is_empty() {
            cfg.password = Some(trimmed.to_string());
        }
    }

    cfg.parsed_scan_cron().map_err(|e| e.to_string())?;
    let cfg = cfg.normalized();

    AppConfigStore::save_json(&state.config_path, &cfg).map_err(|e| e.to_string())?;

    if let Ok(mut prefs) = state.prefs.write() {
        prefs.wizard_completed = true;
        let _ = save_desktop_prefs(&prefs);
    }

    let should_run = payload.start_now.unwrap_or(true)
        || matches!(state.controller.status(), ServerStatus::Running { .. });

    if should_run {
        state
            .controller
            .start(cfg, ConfigSource::JsonFile(state.config_path.clone()), None)
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(build_dashboard_state(&state))
}

#[tauri::command]
fn import_dotenv_file(path: String) -> Result<serde_json::Value, String> {
    let dotenv_path = std::path::Path::new(&path);
    let cfg = AppConfigStore::import_dotenv(dotenv_path).map_err(|e| e.to_string())?;
    let sibling_cache = dotenv_path.with_file_name(".lanio-tmdb-cache.json");
    if sibling_cache.is_file() {
        let dest_cache = AppConfigStore::default_config_dir().join("tmdb-cache.json");
        if let Some(parent) = dest_cache.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::copy(&sibling_cache, &dest_cache);
    }
    Ok(serde_json::json!({
        "media_path": cfg.media_path.to_string_lossy(),
        "extra_media_paths": cfg.extra_media_paths.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
        "port": cfg.port,
        "base_url": cfg.base_url.unwrap_or_default(),
        "public_url": cfg.public_url.unwrap_or_default(),
        "poster_url": cfg.poster_url.unwrap_or_default(),
        "scan_cron": cfg.scan_cron.unwrap_or_default(),
        "unmatched_catalog": cfg.unmatched_catalog,
        "tmdb_api_key": cfg.tmdb_api_key,
        "has_password": cfg.password.is_some(),
    }))
}

#[tauri::command]
async fn start_server(state: State<'_, AppState>) -> Result<DashboardState, String> {
    state
        .controller
        .start_from_source(ConfigSource::JsonFile(state.config_path.clone()), None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(build_dashboard_state(&state))
}

#[tauri::command]
async fn stop_server(state: State<'_, AppState>) -> Result<DashboardState, String> {
    state.controller.stop().await;
    Ok(build_dashboard_state(&state))
}

#[tauri::command]
async fn restart_server(state: State<'_, AppState>) -> Result<DashboardState, String> {
    state
        .controller
        .restart(None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(build_dashboard_state(&state))
}

#[tauri::command]
async fn trigger_rescan(state: State<'_, AppState>) -> Result<(), String> {
    state
        .controller
        .trigger_rescan()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn update_desktop_prefs(
    payload: UpdatePrefsPayload,
    state: State<'_, AppState>,
) -> Result<DashboardState, String> {
    set_windows_startup_enabled(payload.windows_startup)?;

    if let Ok(mut prefs) = state.prefs.write() {
        prefs.auto_start_server = payload.auto_start_server;
        prefs.minimize_to_tray = payload.minimize_to_tray;
        prefs.prevent_sleep_while_streaming = payload.prevent_sleep_while_streaming;
        save_desktop_prefs(&prefs).map_err(|e| e.to_string())?;
    }

    Ok(build_dashboard_state(&state))
}

#[tauri::command]
async fn allow_firewall_port(port: u16, state: State<'_, AppState>) -> Result<DashboardState, String> {
    tauri::async_runtime::spawn_blocking(move || allow_port_in_firewall(port))
        .await
        .map_err(|e| e.to_string())??;
    Ok(build_dashboard_state(&state))
}

#[tauri::command]
fn open_in_browser(url: String) -> Result<(), String> {
    open_url_in_browser(&url)
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open", "Open Lanio", true, None::<&str>)?;
    let start_item = MenuItem::with_id(app, "start", "Start / Restart Server", true, None::<&str>)?;
    let stop_item = MenuItem::with_id(app, "stop", "Stop Server", true, None::<&str>)?;
    let rescan_item = MenuItem::with_id(app, "rescan", "Rescan Library", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Lanio", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &start_item,
            &stop_item,
            &rescan_item,
            &sep,
            &quit_item,
        ],
    )?;

    let icon = app.default_window_icon().cloned();
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Lanio Media Server")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id.as_ref();
            let state = app.state::<AppState>();
            match id {
                "open" => show_main_window(app),
                "start" => {
                    let controller = state.controller.clone();
                    let cfg_path = state.config_path.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = controller
                            .start_from_source(ConfigSource::JsonFile(cfg_path), None)
                            .await;
                    });
                }
                "stop" => {
                    let controller = state.controller.clone();
                    tauri::async_runtime::spawn(async move {
                        controller.stop().await;
                    });
                }
                "rescan" => {
                    let controller = state.controller.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = controller.trigger_rescan().await;
                    });
                }
                "quit" => {
                    let controller = state.controller.clone();
                    let app_handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        controller.stop().await;
                        apply_sleep_prevention(false);
                        app_handle.exit(0);
                    });
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(ico) = icon {
        builder = builder.icon(ico);
    }

    builder.build(app)?;
    Ok(())
}

fn main() {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "lanio=info,lanio_desktop=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer().without_time())
        .with(lanio::telemetry::MemoryLogLayer)
        .init();

    let config_path = AppConfigStore::default_config_path();
    let prefs = Arc::new(RwLock::new(load_desktop_prefs()));
    let sleep_guard_active = Arc::new(AtomicBool::new(false));
    let controller = ServerController::new();
    let start_minimized = std::env::args().any(|a| a == "--minimized");

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            controller: controller.clone(),
            config_path: config_path.clone(),
            prefs: Arc::clone(&prefs),
            sleep_guard_active: Arc::clone(&sleep_guard_active),
        })
        .setup(move |app| {
            setup_tray(app)?;

            if start_minimized {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            // Auto-start server if setup was already completed
            let should_auto_start = {
                let p = prefs.read().map(|g| g.clone()).unwrap_or_default();
                p.wizard_completed && p.auto_start_server && config_path.exists()
            };

            if should_auto_start {
                let ctrl = controller.clone();
                let cfg_p = config_path.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = ctrl
                        .start_from_source(ConfigSource::JsonFile(cfg_p), None)
                        .await
                    {
                        tracing::error!("Auto-start failed: {}", e);
                    }
                });
            }

            // Sleep guard background monitor
            let sleep_ctrl = controller.clone();
            let sleep_prefs = Arc::clone(&prefs);
            let sleep_flag = Arc::clone(&sleep_guard_active);
            tauri::async_runtime::spawn(async move {
                let mut prev = false;
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    let enabled = sleep_prefs
                        .read()
                        .map(|p| p.prevent_sleep_while_streaming)
                        .unwrap_or(true);
                    let streaming = enabled && sleep_ctrl.is_streaming_recently(60);
                    sleep_flag.store(streaming, Ordering::Relaxed);
                    if streaming != prev {
                        apply_sleep_prevention(streaming);
                        prev = streaming;
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let minimize = window
                    .app_handle()
                    .state::<AppState>()
                    .prefs
                    .read()
                    .map(|p| p.minimize_to_tray)
                    .unwrap_or(true);
                if minimize {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard_state,
            save_and_apply_config,
            import_dotenv_file,
            start_server,
            stop_server,
            restart_server,
            trigger_rescan,
            update_desktop_prefs,
            allow_firewall_port,
            open_in_browser,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lanio Windows desktop app");
}
