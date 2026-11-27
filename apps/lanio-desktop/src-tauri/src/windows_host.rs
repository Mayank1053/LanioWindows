use qrcode::render::svg;
use qrcode::QrCode;

pub fn generate_qr_svg(content: &str) -> Result<String, String> {
    let code = QrCode::new(content.as_bytes()).map_err(|e| e.to_string())?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(180, 180)
        .dark_color(svg::Color("#08090d"))
        .light_color(svg::Color("#f2f1ed"))
        .quiet_zone(true)
        .build())
}

pub fn apply_sleep_prevention(prevent_sleep: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
        };
        if prevent_sleep {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        } else {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = prevent_sleep;
    }
}

pub fn firewall_rule_name(port: u16) -> String {
    format!("Lanio Media Server (TCP-{})", port)
}

pub fn check_firewall_rule(port: u16) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let name = firewall_rule_name(port);
        let out = std::process::Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "show",
                "rule",
                &format!("name={}", name),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        matches!(out, Ok(o) if o.status.success())
    }
    #[cfg(not(windows))]
    {
        let _ = port;
        false
    }
}

pub fn build_firewall_ps_command(port: u16) -> String {
    let name = firewall_rule_name(port);
    format!(
        "$p = Start-Process -FilePath 'netsh.exe' -ArgumentList 'advfirewall','firewall','add','rule','name=\"{0}\"','dir=in','action=allow','protocol=TCP','localport={1}','profile=any' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode",
        name, port
    )
}

pub fn allow_port_in_firewall(port: u16) -> Result<(), String> {
    #[cfg(windows)]
    {
        if check_firewall_rule(port) {
            return Ok(());
        }
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let ps_cmd = build_firewall_ps_command(port);
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Failed to invoke Windows Firewall elevation: {}", e))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            return Err(if detail.is_empty() {
                "UAC prompt was cancelled or denied".to_string()
            } else {
                detail
            });
        }
        if !check_firewall_rule(port) {
            return Err("Firewall rule was not added (netsh did not create the rule)".to_string());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = port;
        Err("Windows Firewall is only supported on Windows".to_string())
    }
}

pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err("Browser launch helper is configured for Windows".to_string())
    }
}
