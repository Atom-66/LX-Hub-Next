//! XDG Autostart support for "Start LX-Hub-Next at login".
//!
//! On Linux this writes/removes `~/.config/autostart/lxhub.desktop`.
//! The entry launches the current executable with `--hidden`, so the window
//! stays in the system tray until the user opens it. Every function takes the
//! config home directory explicitly, so the logic is pure and unit-testable
//! without ever touching the real user configuration.

use std::fs;
use std::path::{Path, PathBuf};

/// Desktop-entry file name used by the current app.
const DESKTOP_FILE: &str = "lxhub.desktop";
/// Older autostart file name removed/migrated on enable/disable.
const LEGACY_DESKTOP_FILE: &str = "pl.atomicmc.lxhub.desktop";

/// Whether XDG autostart is supported on this platform.
pub fn supported() -> bool {
    cfg!(target_os = "linux")
}

/// Resolves the XDG config home (`$XDG_CONFIG_HOME`, else `$HOME/.config`).
pub fn config_home() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
        let path = PathBuf::from(value);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
}

/// Absolute path of the autostart desktop entry for the given config home.
pub fn desktop_file_path(config_home: &Path) -> PathBuf {
    config_home.join("autostart").join(DESKTOP_FILE)
}

fn legacy_desktop_file_path(config_home: &Path) -> PathBuf {
    config_home.join("autostart").join(LEGACY_DESKTOP_FILE)
}

/// Whether the desktop entry currently exists on disk (current or legacy).
pub fn is_enabled(config_home: &Path) -> bool {
    desktop_file_path(config_home).is_file() || legacy_desktop_file_path(config_home).is_file()
}

/// Writes the desktop entry, enabling start at login, and removes the legacy
/// `pl.atomicmc.lxhub.desktop` entry left by older versions.
pub fn enable(config_home: &Path, exec: &str) -> Result<(), String> {
    let path = desktop_file_path(config_home);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    }
    fs::write(&path, desktop_entry(exec))
        .map_err(|err| format!("Failed to write {}: {err}", path.display()))?;
    let legacy = legacy_desktop_file_path(config_home);
    match fs::remove_file(&legacy) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("Failed to remove {}: {err}", legacy.display())),
    }
    Ok(())
}

/// Removes the desktop entry, disabling start at login (idempotent).
pub fn disable(config_home: &Path) -> Result<(), String> {
    for path in [
        desktop_file_path(config_home),
        legacy_desktop_file_path(config_home),
    ] {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("Failed to remove {}: {err}", path.display())),
        }
    }
    Ok(())
}

/// Builds the `Exec=` command line: the current executable with `--hidden`.
pub fn exec_line() -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("Cannot determine executable path: {err}"))?;
    let exe = exe.to_string_lossy();
    let exe = if exe.contains(char::is_whitespace) {
        format!("\"{exe}\"")
    } else {
        exe.into_owned()
    };
    Ok(format!("{exe} --hidden"))
}

/// Renders the `.desktop` autostart entry body.
fn desktop_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name={name}\n\
Comment=Start {name} minimized to the system tray\n\
Exec={exec}\n\
Icon={icon}\n\
Terminal=false\n\
Categories=Utility;\n\
X-GNOME-Autostart-enabled=true\n",
        name = lxhub_core::APP_NAME,
        icon = lxhub_core::APP_ICON,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_home(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("lxhub-autostart-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn disabled_when_no_entry_exists() {
        let home = temp_home("missing");
        assert!(!is_enabled(&home));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn enable_creates_desktop_entry() {
        let home = temp_home("enable");
        enable(&home, "/usr/bin/lxhub-gui --hidden").unwrap();
        assert!(is_enabled(&home));
        let path = desktop_file_path(&home);
        assert!(path.ends_with("lxhub.desktop"));
        let body = fs::read_to_string(&path).unwrap();
        assert!(body.contains("[Desktop Entry]"));
        assert!(body.contains("Type=Application"));
        assert!(body.contains("Exec=/usr/bin/lxhub-gui --hidden"));
        assert!(body.contains(&format!("Name={}", lxhub_core::APP_NAME)));
        assert!(body.contains("X-GNOME-Autostart-enabled=true"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn enable_migrates_legacy_autostart_entry() {
        let home = temp_home("legacy");
        let legacy = home.join("autostart").join("pl.atomicmc.lxhub.desktop");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, "[Desktop Entry]\n").unwrap();
        assert!(is_enabled(&home));

        enable(&home, "/usr/bin/lxhub-gui --hidden").unwrap();
        assert!(is_enabled(&home));
        assert!(!legacy.exists());
        assert!(desktop_file_path(&home).is_file());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn disable_removes_entry_and_is_idempotent() {
        let home = temp_home("disable");
        enable(&home, "/usr/bin/lxhub-gui --hidden").unwrap();
        assert!(is_enabled(&home));
        disable(&home).unwrap();
        assert!(!is_enabled(&home));
        // Removing again is a harmless no-op.
        disable(&home).unwrap();
        assert!(!is_enabled(&home));
        let _ = fs::remove_dir_all(&home);
    }
}
