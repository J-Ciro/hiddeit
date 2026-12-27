use std::cell::RefCell;
use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, GetCursorPos, GetSystemMetrics, LoadCursorW, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow,
    TrackPopupMenuEx, CS_NOCLOSE, HSHELL_WINDOWACTIVATED, IDC_ARROW, IDI_APPLICATION, IMAGE_ICON,
    LR_DEFAULTSIZE, LR_SHARED, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    SM_CXSMICON, SM_CYSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_ENDSESSION, WM_NULL, WM_SETTINGCHANGE, WNDCLASSEXW,
};

use crate::config::{save_config, set_auto_launch};
use crate::hooks::HookManager;
use crate::shortcut_dialog::show_shortcut_dialog;
use crate::state::{state, APP_NAME, APP_VERSION};
use crate::taskbar::{refresh_foreground_focus, refresh_monitor_bounds};
use crate::updater::{check_for_updates_async, check_for_updates_silent};
use crate::win_util::to_wide_null;

const WINDOW_CLASS: &str = "HIDDEIT_WINDOW";
const WM_TRAY_ICON: u32 = WM_APP + 1;
pub const WM_SYNC_STATE: u32 = WM_APP + 2;
const NINF_KEY: u32 = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const HSHELL_RUDEAPPACTIVATED: u32 = HSHELL_WINDOWACTIVATED | 0x8000;

const CMD_ENABLED: usize = 1001;
const CMD_TOGGLE_SHORTCUT: usize = 1002;
const CMD_SET_SHORTCUT: usize = 1003;
const CMD_SCROLL_REVEAL: usize = 1004;
const CMD_AUTOHIDE_DISABLED: usize = 1005;
const CMD_AUTO_LAUNCH: usize = 1006;
const CMD_CHECK_UPDATES: usize = 1007;
const CMD_QUIT: usize = 1008;

thread_local! {
    static HOOKS: RefCell<HookManager> = RefCell::new(HookManager::default());
    static SHELLHOOK_MSG: RefCell<u32> = const { RefCell::new(0) };
    static TASKBAR_CREATED_MSG: RefCell<u32> = const { RefCell::new(0) };
    static TRAY_DATA: RefCell<Option<NOTIFYICONDATAW>> = const { RefCell::new(None) };
}

pub fn sync_hooks() {
    HOOKS.with(|h| h.borrow_mut().sync());
}

pub fn cleanup_hooks() {
    HOOKS.with(|h| h.borrow_mut().unhook_all());
}

pub fn create_hidden_window() -> Option<HWND> {
    let class_name = to_wide_null(WINDOW_CLASS);
    let title = to_wide_null(APP_NAME);
    let shellhook_name = to_wide_null("SHELLHOOK");
    let taskbar_created_name = to_wide_null("TaskbarCreated");

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        SHELLHOOK_MSG.with(|m| *m.borrow_mut() = RegisterWindowMessageW(shellhook_name.as_ptr()));
        TASKBAR_CREATED_MSG
            .with(|m| *m.borrow_mut() = RegisterWindowMessageW(taskbar_created_name.as_ptr()));

        let app_icon = load_embedded_tray_icon(false);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_NOCLOSE,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: app_icon,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: app_icon,
        };

        if RegisterClassExW(&wc) == 0 {
            return None;
        }

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return None;
        }

        register_shell_hook_window(hwnd);
        state().set_main_hwnd(hwnd);
        check_for_updates_silent(hwnd);
        Some(hwnd)
    }
}

unsafe fn register_shell_hook_window(hwnd: HWND) {
    let lib_name = to_wide_null("user32.dll");
    let lib = LoadLibraryW(lib_name.as_ptr());
    if lib.is_null() {
        return;
    }
    type FnRegisterShellHookWindow = unsafe extern "system" fn(HWND) -> i32;
    let proc = GetProcAddress(lib, c"RegisterShellHookWindow".as_ptr() as *const u8);
    if let Some(p) = proc {
        let f: FnRegisterShellHookWindow = std::mem::transmute(p);
        f(hwnd);
    }
}

const APP_ICON_ICO: &[u8] = include_bytes!("../assets/tray-icon.ico");
const APP_ICON_PAUSED_ICO: &[u8] = include_bytes!("../assets/tray-icon-paused.ico");

pub(crate) unsafe fn load_app_icon(size: i32) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    load_icon_from_bytes(APP_ICON_ICO, size, size)
}

unsafe fn load_embedded_tray_icon(
    paused: bool,
) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    let ico_bytes = if paused {
        APP_ICON_PAUSED_ICO
    } else {
        APP_ICON_ICO
    };
    let target_w = GetSystemMetrics(SM_CXSMICON).max(16);
    let target_h = GetSystemMetrics(SM_CYSMICON).max(16);
    load_icon_from_bytes(ico_bytes, target_w, target_h)
}

unsafe fn load_icon_from_bytes(
    ico_bytes: &[u8],
    target_w: i32,
    target_h: i32,
) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {

    if ico_bytes.len() >= 6 {
        let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
        let mut best: Option<(usize, usize, i32)> = None;

        for i in 0..count {
            let entry = 6 + i * 16;
            if entry + 16 > ico_bytes.len() {
                break;
            }
            let raw_w = ico_bytes[entry];
            let w = if raw_w == 0 { 256 } else { raw_w as i32 };
            let size = u32::from_le_bytes([
                ico_bytes[entry + 8],
                ico_bytes[entry + 9],
                ico_bytes[entry + 10],
                ico_bytes[entry + 11],
            ]) as usize;
            let offset = u32::from_le_bytes([
                ico_bytes[entry + 12],
                ico_bytes[entry + 13],
                ico_bytes[entry + 14],
                ico_bytes[entry + 15],
            ]) as usize;

            if offset.saturating_add(size) > ico_bytes.len() {
                continue;
            }
            // Prefer exact match, otherwise smallest icon >= target size, otherwise largest available.
            let score = if w >= target_w {
                w - target_w
            } else {
                1000 + (target_w - w)
            };
            if best.is_none_or(|(_, _, best_score)| score < best_score) {
                best = Some((offset, size, score));
            }
        }

        if let Some((offset, size, _)) = best {
            let slice = &ico_bytes[offset..offset + size];
            let icon = CreateIconFromResourceEx(
                slice.as_ptr(),
                slice.len() as u32,
                1,
                0x0003_0000,
                target_w,
                target_h,
                0,
            );
            if !icon.is_null() {
                return icon;
            }
        }
    }

    LoadImageW(
        std::ptr::null_mut(),
        IDI_APPLICATION,
        IMAGE_ICON,
        0,
        0,
        LR_DEFAULTSIZE | LR_SHARED,
    )
}

fn fill_tray_tip(nid: &mut NOTIFYICONDATAW, paused: bool) {
    let tip_text = if paused {
        format!("{APP_NAME} (Paused)")
    } else {
        APP_NAME.to_string()
    };
    nid.szTip.fill(0);
    let tip = to_wide_null(&tip_text);
    let copy_len = tip.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
}

unsafe fn add_tray_icon(hwnd: HWND) {
    let paused = !state().enabled.load(Ordering::Acquire);
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = WM_TRAY_ICON;
    nid.hIcon = load_embedded_tray_icon(paused);
    fill_tray_tip(&mut nid, paused);
    nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;

    Shell_NotifyIconW(NIM_ADD, &nid);
    Shell_NotifyIconW(NIM_SETVERSION, &nid);
    TRAY_DATA.with(|d| *d.borrow_mut() = Some(nid));
}

pub fn update_tray_icon() {
    let paused = !state().enabled.load(Ordering::Acquire);
    TRAY_DATA.with(|d| {
        if let Some(nid) = d.borrow_mut().as_mut() {
            unsafe {
                nid.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
                nid.hIcon = load_embedded_tray_icon(paused);
                fill_tray_tip(nid, paused);
                Shell_NotifyIconW(NIM_MODIFY, nid);
            }
        }
    });
}

pub fn remove_tray_icon() {
    TRAY_DATA.with(|d| {
        if let Some(nid) = d.borrow_mut().take() {
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
    });
}

unsafe fn show_tray_menu(hwnd: HWND) {
    crate::win_util::apply_menu_theme(hwnd);

    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let st = state();
    let check_flag = |b: bool| -> u32 {
        if b {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        }
    };

    let header = to_wide_null(&format!("{APP_NAME} v{APP_VERSION}"));
    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, header.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    let enabled_lbl = to_wide_null("Enabled");
    AppendMenuW(
        menu,
        MF_STRING | check_flag(st.enabled.load(Ordering::Acquire)),
        CMD_ENABLED,
        enabled_lbl.as_ptr(),
    );

    let shortcut_lbl = to_wide_null(&format!("Toggle keybind\t{}", st.toggle_shortcut().display()));
    AppendMenuW(
        menu,
        MF_STRING | check_flag(st.toggle_shortcut_enabled.load(Ordering::Acquire)),
        CMD_TOGGLE_SHORTCUT,
        shortcut_lbl.as_ptr(),
    );

    let set_shortcut_lbl = to_wide_null("Set keybind...");
    AppendMenuW(menu, MF_STRING, CMD_SET_SHORTCUT, set_shortcut_lbl.as_ptr());

    let scroll_lbl = to_wide_null("Scroll bottom edge to reveal");
    AppendMenuW(
        menu,
        MF_STRING | check_flag(st.scroll_activation_enabled.load(Ordering::Acquire)),
        CMD_SCROLL_REVEAL,
        scroll_lbl.as_ptr(),
    );

    let autohide_lbl = to_wide_null("Auto-hide when disabled");
    AppendMenuW(
        menu,
        MF_STRING | check_flag(st.autohide_when_disabled.load(Ordering::Acquire)),
        CMD_AUTOHIDE_DISABLED,
        autohide_lbl.as_ptr(),
    );

    let autolaunch_lbl = to_wide_null("Start at log-in (non-admin)");
    AppendMenuW(
        menu,
        MF_STRING | check_flag(st.auto_launch_enabled.load(Ordering::Acquire)),
        CMD_AUTO_LAUNCH,
        autolaunch_lbl.as_ptr(),
    );

    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    let check_updates_lbl = to_wide_null("Check for updates...");
    AppendMenuW(menu, MF_STRING, CMD_CHECK_UPDATES, check_updates_lbl.as_ptr());

    let quit_lbl = to_wide_null("Quit");
    AppendMenuW(menu, MF_STRING, CMD_QUIT, quit_lbl.as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // Required by Win32 so the popup menu dismisses properly when clicking outside.
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenuEx(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        pt.x,
        pt.y,
        hwnd,
        std::ptr::null(),
    ) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    handle_menu_command(hwnd, cmd);
}

fn handle_menu_command(hwnd: HWND, cmd: usize) {
    let st = state();
    let mut changed = false;

    match cmd {
        CMD_ENABLED => {
            let next = !st.enabled.load(Ordering::Acquire);
            st.enabled.store(next, Ordering::Release);
            if next {
                refresh_foreground_focus();
            } else {
                st.should_show_due_to_focus.store(true, Ordering::Release);
            }
            sync_hooks();
            update_tray_icon();
            st.request_taskbar_update();
            changed = true;
        }
        CMD_TOGGLE_SHORTCUT => {
            let next = !st.toggle_shortcut_enabled.load(Ordering::Acquire);
            st.toggle_shortcut_enabled.store(next, Ordering::Release);
            sync_hooks();
            changed = true;
        }
        CMD_SET_SHORTCUT => {
            let current = st.toggle_shortcut();
            cleanup_hooks();
            let chosen = show_shortcut_dialog(hwnd, current);
            if let Some(new_shortcut) = chosen {
                st.toggle_shortcut_bits
                    .store(new_shortcut.pack(), Ordering::Release);
                st.toggle_shortcut_enabled.store(true, Ordering::Release);
                changed = true;
            }
            sync_hooks();
        }
        CMD_SCROLL_REVEAL => {
            let next = !st.scroll_activation_enabled.load(Ordering::Acquire);
            st.scroll_activation_enabled.store(next, Ordering::Release);
            sync_hooks();
            changed = true;
        }
        CMD_AUTOHIDE_DISABLED => {
            let next = !st.autohide_when_disabled.load(Ordering::Acquire);
            st.autohide_when_disabled.store(next, Ordering::Release);
            st.request_taskbar_update();
            changed = true;
        }
        CMD_AUTO_LAUNCH => {
            let target = !st.auto_launch_enabled.load(Ordering::Acquire);
            let actual = if set_auto_launch(target) {
                target
            } else {
                st.auto_launch_enabled.load(Ordering::Acquire)
            };
            st.auto_launch_enabled.store(actual, Ordering::Release);
            changed = true;
        }
        CMD_CHECK_UPDATES => {
            check_for_updates_async(hwnd);
        }
        CMD_QUIT => {
            unsafe { PostQuitMessage(0) };
        }
        _ => {}
    }

    if changed {
        save_config(&st.snapshot_config());
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            crate::win_util::apply_menu_theme(hwnd);
            add_tray_icon(hwnd);
            0
        }
        WM_TRAY_ICON => {
            let event = (lparam as u32) & 0xffff;
            if matches!(event, NIN_SELECT | NIN_KEYSELECT | WM_CONTEXTMENU) {
                show_tray_menu(hwnd);
            }
            0
        }
        WM_SYNC_STATE => {
            sync_hooks();
            update_tray_icon();
            0
        }
        WM_DISPLAYCHANGE => {
            refresh_monitor_bounds();
            state().request_taskbar_update();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETTINGCHANGE => {
            crate::win_util::flush_menu_theme(hwnd);
            refresh_monitor_bounds();
            state().request_taskbar_update();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ENDSESSION => {
            if wparam != 0 {
                state().finalising.store(true, Ordering::Release);
                state().should_show_due_to_focus.store(true, Ordering::Release);
                state().request_taskbar_update();
            }
            0
        }
        WM_DESTROY => {
            remove_tray_icon();
            PostQuitMessage(0);
            0
        }
        _ => {
            let shellhook = SHELLHOOK_MSG.with(|m| *m.borrow());
            let taskbar_created = TASKBAR_CREATED_MSG.with(|m| *m.borrow());

            if shellhook != 0 && msg == shellhook {
                let code = wparam as u32;
                if matches!(code, HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED)
                    && state().enabled.load(Ordering::Acquire)
                {
                    refresh_foreground_focus();
                    state().request_taskbar_update();
                }
                0
            } else if taskbar_created != 0 && msg == taskbar_created {
                // Explorer restarted: restore tray icon and re-sync taskbar state.
                add_tray_icon(hwnd);
                refresh_monitor_bounds();
                refresh_foreground_focus();
                state().request_taskbar_update();
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }
}
