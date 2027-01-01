//! Start with the operating system: XDG autostart entry on Linux, HKCU Run key on Windows.

#[derive(Debug, Clone)]
pub struct AutoStartResult {
    pub ok: bool,
    pub message: String,
}

#[cfg(target_os = "linux")]
pub fn set_enabled(enabled: bool) -> AutoStartResult {
    let dir = directories::BaseDirs::new()
        .map(|d| d.config_dir().join("autostart"))
        .unwrap_or_else(|| std::path::PathBuf::from("~/.config/autostart"));
    let path = dir.join("lunamail.desktop");
    if !enabled {
        let _ = std::fs::remove_file(&path);
        return AutoStartResult {
            ok: true,
            message: "LunaMail will not start with the system.".into(),
        };
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "lunamail".into());
    let _ = std::fs::create_dir_all(&dir);
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=LunaMail\nComment=Lightweight Gmail client\nExec=\"{exe}\" --hidden\nIcon=lunamail\nTerminal=false\nX-GNOME-Autostart-enabled=true\nStartupNotify=false\n"
    );
    match std::fs::write(&path, content) {
        Ok(_) => AutoStartResult {
            ok: true,
            message: "LunaMail will start with the system.".into(),
        },
        Err(e) => AutoStartResult {
            ok: false,
            message: format!("Could not write the autostart file: {e}"),
        },
    }
}

#[cfg(target_os = "windows")]
pub fn set_enabled(enabled: bool) -> AutoStartResult {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let path = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "lunamail.exe".into());
    let res = if enabled {
        hkcu.open_subkey_with_flags(path, winreg::enums::KEY_SET_VALUE)
            .and_then(|key| key.set_value("LunaMail", &format!("\"{exe}\" --hidden")))
    } else {
        hkcu.open_subkey_with_flags(path, winreg::enums::KEY_SET_VALUE)
            .and_then(|key| key.delete_value("LunaMail"))
    };
    match res {
        Ok(_) => AutoStartResult {
            ok: true,
            message: if enabled {
                "LunaMail will start with Windows.".into()
            } else {
                "LunaMail will not start with Windows.".into()
            },
        },
        Err(e) if !enabled && e.kind() == std::io::ErrorKind::NotFound => AutoStartResult {
            ok: true,
            message: "LunaMail will not start with Windows.".into(),
        },
        Err(e) => AutoStartResult {
            ok: false,
            message: format!("Could not update the startup setting: {e}"),
        },
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn set_enabled(_enabled: bool) -> AutoStartResult {
    AutoStartResult {
        ok: false,
        message: "Autostart is not supported on this system.".into(),
    }
}
