use std::fs;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

use crate::state::APP_NAME;
use crate::win_util::{current_exe_quoted, to_wide_null};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const CONFIG_FILE_NAME: &str = "config.ini";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub toggle_shortcut_enabled: bool,
    pub scroll_activation_enabled: bool,
    pub autohide_when_disabled: bool,
    pub auto_launch_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            toggle_shortcut_enabled: false,
            scroll_activation_enabled: true,
            autohide_when_disabled: true,
            auto_launch_enabled: false,
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join(APP_NAME).join(CONFIG_FILE_NAME))
}

pub fn load_config(system_autohide: bool) -> Config {
    let mut cfg = Config {
        autohide_when_disabled: system_autohide,
        ..Config::default()
    };

    if let Some(path) = config_path() {
        if let Ok(contents) = fs::read_to_string(path) {
            cfg = parse_config(&contents, cfg);
        }
    }

    // Sync actual registry state so the menu checkmark never lies.
    cfg.auto_launch_enabled = is_auto_launch_registered();
    cfg
}

pub fn save_config(cfg: &Config) {
    let Some(path) = config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, serialize_config(cfg));
}

pub fn parse_config(text: &str, mut cfg: Config) -> Config {
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Some(parsed) = parse_bool(value.trim()) else {
            continue;
        };
        match key.trim() {
            "enabled" => cfg.enabled = parsed,
            "toggle_shortcut_enabled" => cfg.toggle_shortcut_enabled = parsed,
            "scroll_activation_enabled" => cfg.scroll_activation_enabled = parsed,
            "autohide_when_disabled" => cfg.autohide_when_disabled = parsed,
            "auto_launch_enabled" => cfg.auto_launch_enabled = parsed,
            _ => {}
        }
    }
    cfg
}

pub fn serialize_config(cfg: &Config) -> String {
    format!(
        "# Hiddeit configuration\n\
         enabled={}\n\
         toggle_shortcut_enabled={}\n\
         scroll_activation_enabled={}\n\
         autohide_when_disabled={}\n\
         auto_launch_enabled={}\n",
        cfg.enabled,
        cfg.toggle_shortcut_enabled,
        cfg.scroll_activation_enabled,
        cfg.autohide_when_disabled,
        cfg.auto_launch_enabled,
    )
}

fn parse_bool(s: &str) -> Option<bool> {
    if s.eq_ignore_ascii_case("true") || s == "1" {
        Some(true)
    } else if s.eq_ignore_ascii_case("false") || s == "0" {
        Some(false)
    } else {
        None
    }
}

pub fn is_auto_launch_registered() -> bool {
    let Some(expected) = current_exe_quoted() else {
        return false;
    };
    let subkey = to_wide_null(RUN_SUBKEY);
    let value_name = to_wide_null(APP_NAME);
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut key_type: u32 = 0;
        let mut byte_len: u32 = 0;
        let res = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null(),
            &mut key_type,
            std::ptr::null_mut(),
            &mut byte_len,
        );
        if res != ERROR_SUCCESS || key_type != REG_SZ || byte_len == 0 {
            RegCloseKey(hkey);
            return false;
        }
        let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
        let res = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null(),
            &mut key_type,
            buf.as_mut_ptr() as *mut u8,
            &mut byte_len,
        );
        RegCloseKey(hkey);
        if res != ERROR_SUCCESS {
            return false;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let actual = String::from_utf16_lossy(&buf[..end]);
        actual == expected
    }
}

pub fn set_auto_launch(enabled: bool) -> bool {
    let subkey = to_wide_null(RUN_SUBKEY);
    let value_name = to_wide_null(APP_NAME);
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let ok = if enabled {
            if let Some(exe_quoted) = current_exe_quoted() {
                let data = to_wide_null(&exe_quoted);
                let byte_len = (data.len() * std::mem::size_of::<u16>()) as u32;
                RegSetValueExW(
                    hkey,
                    value_name.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr() as *const u8,
                    byte_len,
                ) == ERROR_SUCCESS
            } else {
                false
            }
        } else {
            let res = RegDeleteValueW(hkey, value_name.as_ptr());
            res == ERROR_SUCCESS || res == ERROR_FILE_NOT_FOUND
        };
        RegCloseKey(hkey);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_config() {
        let original = Config {
            enabled: false,
            toggle_shortcut_enabled: true,
            scroll_activation_enabled: false,
            autohide_when_disabled: true,
            auto_launch_enabled: true,
        };
        let text = serialize_config(&original);
        let parsed = parse_config(&text, Config::default());
        assert_eq!(parsed, original);
    }

    #[test]
    fn ignores_comments_and_unknown_keys() {
        let text = "\
# comment
; another comment
unknown_key=true
enabled=false
scroll_activation_enabled=0
invalid_bool=maybe
";
        let parsed = parse_config(text, Config::default());
        assert!(!parsed.enabled);
        assert!(!parsed.scroll_activation_enabled);
        assert!(parsed.autohide_when_disabled);
        assert!(!parsed.toggle_shortcut_enabled);
    }
}
