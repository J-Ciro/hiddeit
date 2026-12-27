use std::fs;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DELETE, VK_END, VK_ESCAPE, VK_F1, VK_F10, VK_F11, VK_F12, VK_F2, VK_F3, VK_F4, VK_F5,
    VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_INSERT, VK_PAUSE, VK_SPACE, VK_TAB,
};

use crate::state::APP_NAME;
use crate::win_util::{current_exe_quoted, to_wide_null};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const CONFIG_FILE_NAME: &str = "config.ini";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub win: bool,
    pub shift: bool,
    pub alt: bool,
    pub vk: u16,
}

impl Default for Shortcut {
    fn default() -> Self {
        Self {
            ctrl: true,
            win: true,
            shift: false,
            alt: false,
            vk: VK_F11,
        }
    }
}

impl Shortcut {
    const BIT_CTRL: u32 = 1 << 16;
    const BIT_WIN: u32 = 1 << 17;
    const BIT_SHIFT: u32 = 1 << 18;
    const BIT_ALT: u32 = 1 << 19;

    pub fn pack(self) -> u32 {
        let mut v = self.vk as u32;
        if self.ctrl {
            v |= Self::BIT_CTRL;
        }
        if self.win {
            v |= Self::BIT_WIN;
        }
        if self.shift {
            v |= Self::BIT_SHIFT;
        }
        if self.alt {
            v |= Self::BIT_ALT;
        }
        v
    }

    pub fn unpack(bits: u32) -> Self {
        Self {
            ctrl: (bits & Self::BIT_CTRL) != 0,
            win: (bits & Self::BIT_WIN) != 0,
            shift: (bits & Self::BIT_SHIFT) != 0,
            alt: (bits & Self::BIT_ALT) != 0,
            vk: (bits & 0xffff) as u16,
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut win = false;
        let mut shift = false;
        let mut alt = false;
        let mut vk: Option<u16> = None;

        for raw in input.split('+') {
            let token = raw.trim().to_ascii_lowercase();
            if token.is_empty() {
                continue;
            }
            match token.as_str() {
                "ctrl" | "control" => ctrl = true,
                "win" | "super" | "meta" => win = true,
                "shift" => shift = true,
                "alt" => alt = true,
                other => {
                    if vk.is_some() {
                        return None;
                    }
                    vk = Some(parse_vk(other)?);
                }
            }
        }

        Some(Self {
            ctrl,
            win,
            shift,
            alt,
            vk: vk?,
        })
    }

    pub fn display(self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        parts.push(vk_display_name(self.vk));
        parts.join("+")
    }
}

fn parse_vk(token: &str) -> Option<u16> {
    match token {
        "f1" => Some(VK_F1),
        "f2" => Some(VK_F2),
        "f3" => Some(VK_F3),
        "f4" => Some(VK_F4),
        "f5" => Some(VK_F5),
        "f6" => Some(VK_F6),
        "f7" => Some(VK_F7),
        "f8" => Some(VK_F8),
        "f9" => Some(VK_F9),
        "f10" => Some(VK_F10),
        "f11" => Some(VK_F11),
        "f12" => Some(VK_F12),
        "space" => Some(VK_SPACE),
        "esc" | "escape" => Some(VK_ESCAPE),
        "tab" => Some(VK_TAB),
        "ins" | "insert" => Some(VK_INSERT),
        "del" | "delete" => Some(VK_DELETE),
        "home" => Some(VK_HOME),
        "end" => Some(VK_END),
        "pause" => Some(VK_PAUSE),
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_alphanumeric() {
                Some(b.to_ascii_uppercase() as u16)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn vk_display_name(vk: u16) -> String {
    match vk {
        VK_F1 => "F1".into(),
        VK_F2 => "F2".into(),
        VK_F3 => "F3".into(),
        VK_F4 => "F4".into(),
        VK_F5 => "F5".into(),
        VK_F6 => "F6".into(),
        VK_F7 => "F7".into(),
        VK_F8 => "F8".into(),
        VK_F9 => "F9".into(),
        VK_F10 => "F10".into(),
        VK_F11 => "F11".into(),
        VK_F12 => "F12".into(),
        VK_SPACE => "Space".into(),
        VK_ESCAPE => "Esc".into(),
        VK_TAB => "Tab".into(),
        VK_INSERT => "Insert".into(),
        VK_DELETE => "Delete".into(),
        VK_HOME => "Home".into(),
        VK_END => "End".into(),
        VK_PAUSE => "Pause".into(),
        b if (b'A' as u16..=b'Z' as u16).contains(&b) || (b'0' as u16..=b'9' as u16).contains(&b) => {
            ((b as u8) as char).to_string()
        }
        _ => format!("0x{vk:X}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub toggle_shortcut_enabled: bool,
    pub toggle_shortcut: Shortcut,
    pub scroll_activation_enabled: bool,
    pub autohide_when_disabled: bool,
    pub auto_launch_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            toggle_shortcut_enabled: false,
            toggle_shortcut: Shortcut::default(),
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
        let key = key.trim();
        let value = value.trim();
        if key == "toggle_shortcut" {
            if let Some(sc) = Shortcut::parse(value) {
                cfg.toggle_shortcut = sc;
            }
            continue;
        }
        let Some(parsed) = parse_bool(value) else {
            continue;
        };
        match key {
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
         toggle_shortcut={}\n\
         scroll_activation_enabled={}\n\
         autohide_when_disabled={}\n\
         auto_launch_enabled={}\n",
        cfg.enabled,
        cfg.toggle_shortcut_enabled,
        cfg.toggle_shortcut.display(),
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
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        ) != ERROR_SUCCESS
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
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        ) != ERROR_SUCCESS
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
            toggle_shortcut: Shortcut::parse("Ctrl+Alt+H").unwrap(),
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
toggle_shortcut=Win+Shift+T
scroll_activation_enabled=0
invalid_bool=maybe
";
        let parsed = parse_config(text, Config::default());
        assert!(!parsed.enabled);
        assert!(!parsed.scroll_activation_enabled);
        assert_eq!(parsed.toggle_shortcut.display(), "Win+Shift+T");
        assert!(parsed.autohide_when_disabled);
        assert!(!parsed.toggle_shortcut_enabled);
    }

    #[test]
    fn shortcut_pack_roundtrip() {
        let sc = Shortcut::parse("ctrl + win + f9").unwrap();
        assert_eq!(sc.display(), "Ctrl+Win+F9");
        assert_eq!(Shortcut::unpack(sc.pack()), sc);
        assert!(Shortcut::parse("Ctrl+Win").is_none());
        assert!(Shortcut::parse("Ctrl+UnknownKey").is_none());
    }
}
