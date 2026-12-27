use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, EVENT_SYSTEM_FOREGROUND,
    HHOOK, KBDLLHOOKSTRUCT, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_KEYDOWN, WM_KEYUP, WM_MOUSEWHEEL, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::config::save_config;
use crate::state::state;
use crate::taskbar::refresh_foreground_focus;
use crate::tray::WM_SYNC_STATE;
use crate::win_util::{is_shell_overlay_window, monotonic_ms};

const WIN_KEY_RELEASE_GRACE_MS: i64 = 400;
const SCROLL_DEBOUNCE_MS: i64 = 250;

pub struct HookManager {
    keyboard_hook: HHOOK,
    mouse_hook: HHOOK,
    win_event_hook: HWINEVENTHOOK,
}

impl Default for HookManager {
    fn default() -> Self {
        Self {
            keyboard_hook: std::ptr::null_mut(),
            mouse_hook: std::ptr::null_mut(),
            win_event_hook: std::ptr::null_mut(),
        }
    }
}

impl HookManager {
    pub fn sync(&mut self) {
        let st = state();
        let enabled = st.enabled.load(Ordering::Acquire);
        let toggle_enabled = st.toggle_shortcut_enabled.load(Ordering::Acquire);
        let scroll_enabled = st.scroll_activation_enabled.load(Ordering::Acquire);

        let need_keyboard = enabled || toggle_enabled;
        let need_mouse = enabled && scroll_enabled;
        let need_win_event = enabled;

        unsafe {
            if need_keyboard && self.keyboard_hook.is_null() {
                self.keyboard_hook = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(keyboard_hook_proc),
                    std::ptr::null_mut(),
                    0,
                );
            } else if !need_keyboard && !self.keyboard_hook.is_null() {
                UnhookWindowsHookEx(self.keyboard_hook);
                self.keyboard_hook = std::ptr::null_mut();
            }

            if need_mouse && self.mouse_hook.is_null() {
                self.mouse_hook =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), std::ptr::null_mut(), 0);
            } else if !need_mouse && !self.mouse_hook.is_null() {
                UnhookWindowsHookEx(self.mouse_hook);
                self.mouse_hook = std::ptr::null_mut();
            }

            if need_win_event && self.win_event_hook.is_null() {
                self.win_event_hook = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    std::ptr::null_mut(),
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
            } else if !need_win_event && !self.win_event_hook.is_null() {
                UnhookWinEvent(self.win_event_hook);
                self.win_event_hook = std::ptr::null_mut();
            }
        }
    }

    pub fn unhook_all(&mut self) {
        unsafe {
            if !self.keyboard_hook.is_null() {
                UnhookWindowsHookEx(self.keyboard_hook);
                self.keyboard_hook = std::ptr::null_mut();
            }
            if !self.mouse_hook.is_null() {
                UnhookWindowsHookEx(self.mouse_hook);
                self.mouse_hook = std::ptr::null_mut();
            }
            if !self.win_event_hook.is_null() {
                UnhookWinEvent(self.win_event_hook);
                self.win_event_hook = std::ptr::null_mut();
            }
        }
    }
}

impl Drop for HookManager {
    fn drop(&mut self) {
        self.unhook_all();
    }
}

#[inline]
fn is_key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn keyboard_hook_proc(
    ncode: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if ncode == 0 {
        let info = &*(lparam as *const KBDLLHOOKSTRUCT);
        let vk = info.vkCode as u16;
        let msg = wparam as u32;
        let st = state();

        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if vk == VK_LWIN || vk == VK_RWIN {
                    if st.enabled.load(Ordering::Acquire)
                        && !st.is_win_key_down.swap(true, Ordering::AcqRel)
                    {
                        st.request_taskbar_update();
                    }
                } else if st.toggle_shortcut_enabled.load(Ordering::Acquire)
                    && !st.capturing_shortcut.load(Ordering::Acquire)
                {
                    let sc = st.toggle_shortcut();
                    if vk == sc.vk {
                        let ctrl = is_key_down(VK_CONTROL);
                        let win = is_key_down(VK_LWIN) || is_key_down(VK_RWIN);
                        let shift = is_key_down(VK_SHIFT);
                        let alt = is_key_down(VK_MENU);
                        if ctrl == sc.ctrl && win == sc.win && shift == sc.shift && alt == sc.alt {
                            let new_enabled = !st.enabled.load(Ordering::Acquire);
                            st.enabled.store(new_enabled, Ordering::Release);
                            if new_enabled {
                                refresh_foreground_focus();
                            } else {
                                st.should_show_due_to_focus.store(true, Ordering::Release);
                            }
                            save_config(&st.snapshot_config());
                            st.request_taskbar_update();
                            let hwnd = st.main_hwnd();
                            if !hwnd.is_null() {
                                PostMessageW(hwnd, WM_SYNC_STATE, 0, 0);
                            }
                            return 1;
                        }
                    }
                }
            }
            WM_KEYUP | WM_SYSKEYUP
                if (vk == VK_LWIN || vk == VK_RWIN) && st.enabled.load(Ordering::Acquire) =>
            {
                let other_vk = if vk == VK_LWIN { VK_RWIN } else { VK_LWIN };
                let other_down = is_key_down(other_vk);
                st.is_win_key_down.store(other_down, Ordering::Release);
                st.stay_visible_until_ms
                    .store(monotonic_ms() + WIN_KEY_RELEASE_GRACE_MS, Ordering::Release);
                st.request_taskbar_update();
            }
            _ => {}
        }
    }
    CallNextHookEx(std::ptr::null_mut(), ncode, wparam, lparam)
}

unsafe extern "system" fn mouse_hook_proc(ncode: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if ncode == 0 && wparam as u32 == WM_MOUSEWHEEL {
        let info = &*(lparam as *const MSLLHOOKSTRUCT);
        let delta = (info.mouseData >> 16) as i16;
        if delta != 0 {
            let st = state();
            if st.enabled.load(Ordering::Acquire)
                && st.scroll_activation_enabled.load(Ordering::Acquire)
                && !st.should_show_due_to_focus.load(Ordering::Acquire)
                && st.is_cursor_at_bottom_edge(info.pt.x, info.pt.y)
            {
                let now = monotonic_ms();
                let last = st.last_scroll_trigger_ms.load(Ordering::Acquire);
                if now - last >= SCROLL_DEBOUNCE_MS {
                    st.last_scroll_trigger_ms.store(now, Ordering::Release);
                    st.should_show_due_to_focus.store(true, Ordering::Release);
                    st.win_key_press_requested.store(true, Ordering::Release);
                    st.request_taskbar_update();
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), ncode, wparam, lparam)
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _event_time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND {
        return;
    }
    let st = state();
    if !st.enabled.load(Ordering::Acquire) {
        return;
    }
    let show = is_shell_overlay_window(hwnd);
    let prev = st.should_show_due_to_focus.swap(show, Ordering::AcqRel);
    if prev != show || !show {
        st.request_taskbar_update();
    }
}
