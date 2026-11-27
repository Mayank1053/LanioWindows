# LanioWindows

A native **Windows desktop & system-tray media server** built on [Lanio](crates/lanio-core/README.md) (Rust + Axum + Tauri v2) that indexes your local movies and TV shows via TMDB, streams them directly over your LAN to **Stremio**, and gives you a **mobile-responsive web console** to manage your library and files from your phone's browser.

---

## Features

### Windows Desktop Host (`apps/lanio-desktop`)
* **System Tray & Autostart**: Runs cleanly in the Windows tray, minimizes on close, and optionally launches with Windows.
* **Setup Wizard & Multi-Folder Libraries**: Native Windows folder pickers for primary and extra media folders (e.g. separate drives or external USB drives), plus one-click `.env` (and `.lanio-tmdb-cache.json`) import.
* **Smart LAN Detection & QR Pairing**: Automatically detects your physical Wi-Fi/Ethernet IPv4 address (skipping WSL/Hyper-V/VPN virtual adapters) and generates offline SVG QR codes for both the **Phone Remote Console** and **Stremio Add-on** install.
* **mDNS Discovery (`lanio.local`)**: Advertises `_http._tcp.local.` so phones on the same Wi-Fi can reach `http://lanio.local:<port>`.
* **Windows Firewall Helper**: One-click UAC-elevated rule creation (`netsh advfirewall`) for your configured port.
* **Sleep Guard**: Automatically calls `SetThreadExecutionState` while streams are active so your laptop stays awake during playback.
* **Embedded Screening Console**: Open the full media library, TMDB rematching, file explorer, and live logs directly inside the desktop app.

### Phone Browser Remote & Core Server (`crates/lanio-core`)
* **Mobile-Responsive Web Console**: Thumb-friendly bottom navigation, stacked mobile file cards, bottom-sheet modals, and HTTP-LAN-safe SHA-512 auth & clipboard fallbacks (`http://<lan-ip>:<port>/`).
* **Phone-to-Laptop Media Management**:
  * Streamed multi-file uploads with live progress bar (`POST /api/files/upload`)
  * Create folders, move items across folders/drives, and batch-rename with find & replace
  * Safe delete to the **Windows Recycle Bin** (with active-stream conflict protection)
  * Manual TMDB rematching, `[tt...]` filename tagging, and sidecar poster uploads
* **Resilient TMDB Client**: Persistent disk cache (`%APPDATA%\Lanio\tmdb-cache.json`), fast HTTP timeouts, and automatic Cloudflare DNS-over-HTTPS (`1.1.1.1`) fallback if ISP DNS blocks `api.themoviedb.org`.

---

## Workspace Layout

```text
LanioWindows/
├── Cargo.toml                  # Cargo workspace root
├── Cargo.lock                  # Locked dependencies
├── ARCHITECTURE.md             # Architecture & design overview
├── crates/
│   └── lanio-core/             # Core Rust server, scanner, streamer & web console
└── apps/
    └── lanio-desktop/          # Tauri v2 Windows desktop & system-tray shell
        ├── src-tauri/          # Tray, IPC commands, firewall, sleep guard
        └── ui/                 # Desktop host UI & QR pairing deck
```

---

## Prerequisites (Windows)

* [Rust toolchain](https://rustup.rs/) (stable MSVC target)
* Microsoft Edge WebView2 Runtime (pre-installed on Windows 11 and modern Windows 10)

---

## Quick Start

```powershell
# Run the Windows desktop app in development
cargo run -p lanio-desktop

# Build an optimized release executable (target\release\lanio-desktop.exe)
cargo build -p lanio-desktop --release

# Run the full test suite
cargo test --workspace
```

Runtime settings and cache files are stored per-user under `%APPDATA%\Lanio\`:
* `config.json` — media paths, port, TMDB API key, LAN URL, optional console password
* `desktop.json` — tray, auto-start, and sleep-guard preferences
* `tmdb-cache.json` — persistent 30-day TMDB metadata cache

---

## License

MIT — see [LICENSE](LICENSE).
