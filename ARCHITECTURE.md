# LanioWindows — Architecture Blueprint

`LanioWindows` is a dedicated Windows desktop + system-tray media server application built around Lanio's Rust streaming core, while keeping the original `lanio` repository untouched.

---

## 1. High-Level Architecture

```text
+-------------------------------------------------------------------+
|  Windows Laptop (LanioWindows.exe — Tauri v2 + WebView2)          |
|                                                                   |
|  +---------------------------+   +-----------------------------+  |
|  | Windows Host Layer        |   | lanio-core (in-process)     |  |
|  | - System Tray & Autostart |   | - Axum HTTP Server (0.0.0.0) |  |
|  | - Setup Wizard & Pickers  |<->| - MediaScanner & Watcher    |  |
|  | - LAN IP & QR Pairing     |   | - TMDB Client & Index       |  |
|  | - Firewall & Sleep Guard  |   | - Range Video Streamer      |  |
|  | - %APPDATA%\Lanio config  |   | - Mobile-Responsive Console |  |
|  +---------------------------+   +--------------+--------------+  |
+-------------------------------------------------|-----------------+
                                                  | HTTP over Wi-Fi LAN
                       +--------------------------+--------------------------+
                       v                                                     v
        +-----------------------------+                       +-----------------------------+
        | Phone Browser (Safari/Chrome)|                       | Stremio (TV / Phone / PC)   |
        | http://<lan-ip>:<port>/     |                       | /manifest.json & /video     |
        | - Mobile Remote & Library   |                       | - Direct-play LAN streams   |
        | - File & Match Management   |                       +-----------------------------+
        +-----------------------------+
```

### Why Tauri v2 + `lanio-core` In-Process?
- **Same language (`Rust`)**: `lanio-core` compiles directly into the Windows app binary—no sidecar `.exe` management, no orphaned background processes, and instant in-memory state sharing (scan progress, logs, active streams, config).
- **Tiny footprint**: Uses Windows' built-in Edge **WebView2** runtime instead of bundling Chromium.
- **One server, two views**: The same Axum server powers Stremio streaming and the mobile-responsive web console for your phone's browser.

---

## 2. Workspace Structure

```text
LanioWindows/
├── Cargo.toml                  # Cargo workspace root
├── Cargo.lock                  # Locked Rust dependencies
├── ARCHITECTURE.md             # This document
├── crates/
│   └── lanio-core/             # Copied & evolved from lanio
│       ├── Cargo.toml
│       ├── askama.toml
│       ├── src/
│       └── tests/
└── apps/
    └── lanio-desktop/          # (Next step) Tauri v2 Windows app
        ├── src-tauri/          # Tray, IPC commands, supervisor, Windows APIs
        └── ui/                 # Desktop setup wizard, QR pairing & host shell
```

---

## 3. Core Refactoring Needed in `lanio-core`

In standalone `lanio`, a few assumptions are tied to CLI/Docker usage and must be abstracted before embedding into a Windows desktop app:

1. **Non-exiting Lifecycle (`ServerController`)**
   - Currently `server_shutdown_handler` calls `std::process::exit(0)` and `server_restart_handler` spawns `cmd /C ... && lanio.exe`.
   - **Refactor**: Pass a shutdown signal (`tokio::sync::watch` / `oneshot`) and a restart trigger channel into `lanio_core::start_server(...)`. Stopping or restarting the server from either the Windows tray or the phone web console cleanly shuts down only the Axum listener + scanner task without closing the Windows app.
2. **Pluggable Config Store (`ConfigStore`)**
   - Currently `Config::from_env()` reads process env vars and `api.rs` reads/writes `.env` in `std::env::current_dir()`.
   - **Refactor**: Store Windows app settings in `%APPDATA%\Lanio\config.json` (with an optional one-click **"Import existing `.env`"** during setup). Keep `Config` serializable and reloadable cleanly on server restart.
3. **Multi-Folder Libraries (`media_paths: Vec<PathBuf>`)**
   - Support multiple folders (e.g., `D:\Movies`, `E:\TV Shows`, external USB drives) instead of a single `MEDIA_PATH`, and mark disconnected external drives as offline without wiping cached metadata.
4. **Active Stream Telemetry**
   - Track active `/video` connections in `StreamerState` so:
     - The Windows host can prevent laptop sleep while someone is watching.
     - Both the Windows app and phone console can show active streams.

---

## 4. Windows-Native Capabilities (`apps/lanio-desktop`)

| Feature | Implementation Approach |
| :--- | :--- |
| **System Tray Resident App** | Minimize-to-tray on window close; tray menu with Open Window, Start/Stop Server, Rescan Library, Copy Phone URL, Launch at Startup, Quit. |
| **First-Run Server Wizard** | Native Windows folder picker(s), server port, optional password, TMDB API key, and instant LAN URL setup. |
| **Smart LAN IP Detection** | Enumerate network adapters, prefer physical Wi-Fi/Ethernet IPv4 (`192.168.x.x` / `10.x.x.x`), and ignore virtual adapters (vEthernet/WSL/Hyper-V/Docker). |
| **Phone & Stremio QR Codes** | Generate QR codes locally in the desktop dashboard for `http://<lan-ip>:<port>/` (phone browser console) and Stremio manifest install. |
| **mDNS Discovery (`lanio.local`)** | Advertise `_http._tcp.local` so phones can bookmark `http://lanio.local:<port>` even if router DHCP changes the laptop's IP. |
| **Windows Firewall Helper** | Detect if inbound TCP on `<port>` is allowed on Private networks and offer a one-click elevated rule creation (`netsh advfirewall`). |
| **Prevent Sleep While Streaming** | Call Windows `SetThreadExecutionState(ES_CONTINUOUS \| ES_SYSTEM_REQUIRED)` whenever active stream count > 0 (user-toggleable). |
| **Windows Packaging** | Build `.msi` (WiX) or setup `.exe` (NSIS) via Tauri bundler, plus single-instance lock so launching again focuses the existing tray app. |

---

## 5. Phased Implementation Plan

1. **Milestone A — `lanio-core` Embeddability**
   - Extract `ServerController` (clean start/stop/restart) and `AppConfig` JSON persistence (`%APPDATA%\Lanio\config.json`).
   - Add smart LAN IP helper + active stream counter.
2. **Milestone B — Tauri v2 Desktop & Tray Shell (`apps/lanio-desktop`)**
   - Scaffold Tauri v2 app, single-instance plugin, tray icon/menu, native folder picker, and first-run onboarding wizard.
   - Add QR pairing modal/card for Phone Browser Console & Stremio, plus Windows Firewall & Sleep-Guard helpers.
3. **Milestone C — Phone Media-Management Upgrades**
   - Multi-folder library support, Windows Recycle Bin safe delete, file move/batch-rename, and phone-to-laptop media upload.
