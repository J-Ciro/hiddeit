use std::sync::OnceLock;
use std::time::Instant;

use windows_sys::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowThreadProcessId, SW_SHOWNORMAL,
};

static START_INSTANT: OnceLock<Instant> = OnceLock::new();

pub fn monotonic_ms() -> i64 {
    let start = START_INSTANT.get_or_init(Instant::now);
    start.elapsed().as_millis() as i64
}

pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn primary_monitor_rect() -> RECT {
    unsafe {
        let monitor = MonitorFromPoint(
            windows_sys::Win32::Foundation::POINT { x: 0, y: 0 },
            MONITOR_DEFAULTTOPRIMARY,
        );
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            }
        }
    }
}

pub fn window_class_name(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

pub fn window_process_name(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(process);
        if ok == 0 || size == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        full.rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}

/// Returns true if the given window class always represents the taskbar or a Windows shell overlay.
pub fn is_always_shell_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "TopLevelWindowForOverflowXamlIsland"
            | "XamlExplorerHostIslandWindow"
            | "ControlCenterWindow"
            | "Shell_InputSwitchTopLevelWindow"
            | "NotifyIconOverflowWindow"
            | "TaskListThumbnailWnd"
            | "MultitaskingViewFrame"
            | "ForegroundStaging"
    )
}

/// Returns true if the class is a generic XAML/UWP host that needs process-name verification.
pub fn is_conditional_shell_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Windows.UI.Core.CoreWindow"
            | "Windows.UI.Composition.DesktopWindowContentBridge"
            | "Xaml_WindowedPopupClass"
            | "PopupHost"
    )
}

/// Returns true if the lowercase executable name belongs to Windows 10/11 shell UI.
pub fn is_shell_process(exe_name_lower: &str) -> bool {
    matches!(
        exe_name_lower,
        "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "searchapp.exe"
            | "shellexperiencehost.exe"
            | "widgets.exe"
            | "explorer.exe"
    )
}

/// Determines whether focusing `hwnd` should keep the taskbar visible.
pub fn is_shell_overlay_window(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let class = window_class_name(hwnd);
    if is_always_shell_class(&class) {
        return true;
    }
    if is_conditional_shell_class(&class) {
        let exe = window_process_name(hwnd);
        return is_shell_process(&exe);
    }
    false
}

/// Reads Windows 10/11 system dark mode preference from the registry.
/// Prefers `SystemUsesLightTheme` (matches taskbar & systray), falling back to `AppsUseLightTheme`.
pub fn is_system_dark_mode() -> bool {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
        REG_DWORD,
    };

    let subkey = to_wide_null("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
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

        let read_dword = |name: &str| -> Option<u32> {
            let wide = to_wide_null(name);
            let mut key_type: u32 = 0;
            let mut value: u32 = 0;
            let mut size: u32 = std::mem::size_of::<u32>() as u32;
            let res = RegQueryValueExW(
                hkey,
                wide.as_ptr(),
                std::ptr::null(),
                &mut key_type,
                (&mut value as *mut u32).cast::<u8>(),
                &mut size,
            );
            if res == ERROR_SUCCESS && key_type == REG_DWORD {
                Some(value)
            } else {
                None
            }
        };

        let val = read_dword("SystemUsesLightTheme").or_else(|| read_dword("AppsUseLightTheme"));
        RegCloseKey(hkey);
        val == Some(0)
    }
}

/// Calls Windows 10 (1903+) / Windows 11 uxtheme APIs so native Win32 popup menus
/// deterministically follow the system Light / Dark mode.
pub fn apply_menu_theme(hwnd: HWND) {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    const APP_MODE_FORCE_DARK: i32 = 2;
    const APP_MODE_FORCE_LIGHT: i32 = 3;
    const ORD_REFRESH_IMMERSIVE_COLOR_POLICY_STATE: usize = 104;
    const ORD_ALLOW_DARK_MODE_FOR_WINDOW: usize = 133;
    const ORD_SET_PREFERRED_APP_MODE: usize = 135;
    const ORD_FLUSH_MENU_THEMES: usize = 136;

    let dark = is_system_dark_mode();
    let mode = if dark {
        APP_MODE_FORCE_DARK
    } else {
        APP_MODE_FORCE_LIGHT
    };

    let dll_name = to_wide_null("uxtheme.dll");
    unsafe {
        let lib = LoadLibraryW(dll_name.as_ptr());
        if !lib.is_null() {
            if let Some(proc) = GetProcAddress(lib, ORD_SET_PREFERRED_APP_MODE as *const u8) {
                type FnSetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
                let f: FnSetPreferredAppMode = std::mem::transmute(proc);
                f(mode);
            }
            if !hwnd.is_null() {
                if let Some(proc) = GetProcAddress(lib, ORD_ALLOW_DARK_MODE_FOR_WINDOW as *const u8)
                {
                    type FnAllowDarkModeForWindow = unsafe extern "system" fn(HWND, i32) -> i32;
                    let f: FnAllowDarkModeForWindow = std::mem::transmute(proc);
                    f(hwnd, i32::from(dark));
                }
            }
            if let Some(proc) =
                GetProcAddress(lib, ORD_REFRESH_IMMERSIVE_COLOR_POLICY_STATE as *const u8)
            {
                type FnRefresh = unsafe extern "system" fn();
                let f: FnRefresh = std::mem::transmute(proc);
                f();
            }
            if let Some(proc) = GetProcAddress(lib, ORD_FLUSH_MENU_THEMES as *const u8) {
                type FnFlush = unsafe extern "system" fn();
                let f: FnFlush = std::mem::transmute(proc);
                f();
            }
            FreeLibrary(lib);
        }

        if !hwnd.is_null() {
            let dwm_name = to_wide_null("dwmapi.dll");
            let dwm = LoadLibraryW(dwm_name.as_ptr());
            if !dwm.is_null() {
                if let Some(proc) =
                    GetProcAddress(dwm, c"DwmSetWindowAttribute".as_ptr() as *const u8)
                {
                    type FnDwmSetWindowAttribute =
                        unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32;
                    let f: FnDwmSetWindowAttribute = std::mem::transmute(proc);
                    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
                    let dark_flag: i32 = i32::from(dark);
                    f(
                        hwnd,
                        DWMWA_USE_IMMERSIVE_DARK_MODE,
                        (&dark_flag as *const i32).cast(),
                        std::mem::size_of::<i32>() as u32,
                    );
                }
                FreeLibrary(dwm);
            }
        }
    }
}

pub fn enable_system_menu_theme() {
    apply_menu_theme(std::ptr::null_mut());
}

pub fn flush_menu_theme(hwnd: HWND) {
    apply_menu_theme(hwnd);
}

pub fn current_exe_quoted() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let path_str = exe.to_string_lossy().replace('/', "\\");
    Some(format!("\"{path_str}\""))
}

pub fn open_url(url: &str) {
    let op = to_wide_null("open");
    let target = to_wide_null(url);
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_class_matching() {
        assert!(is_always_shell_class("Shell_TrayWnd"));
        assert!(is_always_shell_class("Shell_SecondaryTrayWnd"));
        assert!(is_always_shell_class("TopLevelWindowForOverflowXamlIsland"));
        assert!(is_always_shell_class("XamlExplorerHostIslandWindow"));
        assert!(is_always_shell_class("ControlCenterWindow"));
        assert!(!is_always_shell_class("Chrome_WidgetWin_1"));
        assert!(!is_always_shell_class("Notepad"));
    }

    #[test]
    fn conditional_shell_matching() {
        assert!(is_conditional_shell_class("Windows.UI.Core.CoreWindow"));
        assert!(is_conditional_shell_class("PopupHost"));
        assert!(!is_conditional_shell_class("Shell_TrayWnd"));

        assert!(is_shell_process("startmenuexperiencehost.exe"));
        assert!(is_shell_process("searchhost.exe"));
        assert!(is_shell_process("shellexperiencehost.exe"));
        assert!(!is_shell_process("calculatorapp.exe"));
    }
}
