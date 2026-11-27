use std::net::{IpAddr, Ipv4Addr, UdpSocket};

/// Returns true if an IPv4 address is a private RFC 1918 LAN address
/// (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`).
pub fn is_rfc1918_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

/// Returns true if an IPv4 address is suitable for LAN access by phones/TVs
/// (private RFC 1918, non-loopback, non-unspecified, non-link-local).
pub fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() && !ip.is_multicast() && is_rfc1918_ipv4(ip)
}

fn interface_score(name: &str, ip: Ipv4Addr) -> i32 {
    let lower = name.to_ascii_lowercase();

    // Strongly deprioritize virtual/tunnel/VPN adapters
    let is_virtual = [
        "vethernet",
        "wsl",
        "hyper-v",
        "docker",
        "vmware",
        "virtualbox",
        "vbox",
        "tailscale",
        "zerotier",
        "wireguard",
        "openvpn",
        "tun",
        "tap",
        "bluetooth",
        "loopback",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    if is_virtual {
        return -100;
    }

    let mut score = 0;
    if lower.contains("wi-fi") || lower.contains("wifi") || lower.contains("wlan") {
        score += 40;
    } else if lower.contains("ethernet") || lower.starts_with("en") || lower.starts_with("eth") {
        score += 20;
    }

    // Prefer typical home/office 192.168.x.x subnets over 172.16-31 (often WSL/Docker)
    let [a, _, _, d] = ip.octets();
    if a == 192 && d != 1 {
        score += 25;
    } else if a == 192 {
        score += 15;
    } else if a == 10 {
        score += 12;
    } else {
        score += 5;
    }

    score
}

/// Detects the machine's primary LAN IPv4 address by inspecting local network
/// adapters and ranking physical Wi-Fi/Ethernet RFC 1918 interfaces first.
pub fn detect_primary_lan_ip() -> Option<String> {
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        let mut candidates: Vec<(i32, Ipv4Addr)> = ifaces
            .into_iter()
            .filter_map(|iface| match iface.addr.ip() {
                IpAddr::V4(v4) if is_usable_lan_ipv4(v4) => {
                    Some((interface_score(&iface.name, v4), v4))
                }
                _ => None,
            })
            .collect();

        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, best)) = candidates.into_iter().find(|(score, _)| *score > -50) {
            return Some(best.to_string());
        }
    }

    // Fallback UDP probe for environments without interface enumeration
    for target in ["192.168.1.1:80", "10.0.0.1:80"] {
        if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
            if socket.connect(target).is_ok() {
                if let Ok(addr) = socket.local_addr() {
                    if let IpAddr::V4(v4) = addr.ip() {
                        if is_usable_lan_ipv4(v4) {
                            return Some(v4.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

/// Builds the default LAN base URL for a given port, falling back to `localhost`
/// if no active LAN IPv4 route can be detected.
pub fn default_lan_base_url(port: u16) -> String {
    match detect_primary_lan_ip() {
        Some(ip) => format!("http://{}:{}", ip, port),
        None => format!("http://localhost:{}", port),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_loopback_link_local_and_public_ipv4() {
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(0, 0, 0, 0)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(169, 254, 10, 20)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(224, 0, 0, 1)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!is_usable_lan_ipv4(Ipv4Addr::new(142, 250, 190, 46)));
    }

    #[test]
    fn accepts_private_lan_ipv4() {
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(192, 168, 29, 245)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(10, 0, 0, 15)));
        assert!(is_usable_lan_ipv4(Ipv4Addr::new(172, 16, 5, 9)));
    }

    #[test]
    fn prefers_wifi_over_wsl_virtual_adapters() {
        let wifi = interface_score("WiFi", Ipv4Addr::new(192, 168, 29, 245));
        let wsl = interface_score(
            "vEthernet (WSL (Hyper-V firewall))",
            Ipv4Addr::new(172, 18, 96, 1),
        );
        let eth_gw = interface_score("Ethernet", Ipv4Addr::new(192, 168, 50, 1));
        assert!(wifi > eth_gw);
        assert!(wifi > wsl);
    }

    #[test]
    fn default_lan_base_url_formats_http_origin() {
        let url = default_lan_base_url(8078);
        assert!(url.starts_with("http://"));
        assert!(url.ends_with(":8078"));
    }
}
