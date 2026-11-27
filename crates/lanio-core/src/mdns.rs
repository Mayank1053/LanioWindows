use crate::network::detect_primary_lan_ip;
use mdns_sd::{ServiceDaemon, ServiceInfo};
use std::collections::HashMap;

pub const MDNS_HOSTNAME: &str = "lanio.local";

/// Keeps the mDNS service registration alive for the lifetime of the server.
pub struct MdnsHandle {
    daemon: ServiceDaemon,
    fullname: String,
}

impl MdnsHandle {
    /// Registers `_http._tcp.local.` pointing to `lanio.local.` on the given port.
    /// Returns `None` if no non-loopback LAN IP is available or mDNS cannot bind.
    pub fn start(port: u16) -> Option<Self> {
        let lan_ip = detect_primary_lan_ip()?;
        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!("mDNS daemon unavailable: {}", e);
                return None;
            }
        };

        let mut props = HashMap::new();
        props.insert("path".to_string(), "/".to_string());
        props.insert("version".to_string(), env!("CARGO_PKG_VERSION").to_string());

        let service_type = "_http._tcp.local.";
        let instance_name = format!("Lanio Media Server ({})", port);
        let host_name = format!("{}.", MDNS_HOSTNAME);

        let info = match ServiceInfo::new(
            service_type,
            &instance_name,
            &host_name,
            lan_ip.as_str(),
            port,
            props,
        ) {
            Ok(i) => i,
            Err(e) => {
                tracing::warn!("Failed to build mDNS service info: {}", e);
                let _ = daemon.shutdown();
                return None;
            }
        };

        let fullname = info.get_fullname().to_string();
        if let Err(e) = daemon.register(info) {
            tracing::warn!("Failed to register mDNS service: {}", e);
            let _ = daemon.shutdown();
            return None;
        }

        tracing::info!("mDNS active: http://{}:{} ({})", MDNS_HOSTNAME, port, lan_ip);
        Some(Self { daemon, fullname })
    }
}

impl Drop for MdnsHandle {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}
