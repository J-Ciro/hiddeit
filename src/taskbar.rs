use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_LWIN,
};
use windows_sys::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetForegroundWindow, IsWindowVisible, ShowWindow, SW_HIDE,
    SW_SHOWNOACTIVATE,
};

use crate::state::state;
use crate::win_util::{is_shell_overlay_window, monotonic_ms, primary_monitor_rect, to_wide_null};

pub fn find_taskbars() -> Vec<HWND> {
    let mut hwnds = Vec::with_capacity(4);
    let primary_class = to_wide_null("Shell_TrayWnd");
    let secondary_class = to_wide_null("Shell_SecondaryTrayWnd");
    unsafe {
        let primary = FindWindowW(primary_class.as_ptr(), std::ptr::null());
        if !primary.is_null() {
            hwnds.push(primary);
        }
        let mut after: HWND = std::ptr::null_mut();
        loop {
            let secondary = FindWindowExW(
                std::ptr::null_mut(),
                after,
                secondary_class.as_ptr(),
                std::ptr::null(),
            );
            if secondary.is_null() {
                break;
            }
            hwnds.push(secondary);
            after = secondary;
        }
    }
    hwnds
}

pub fn get_system_autohide() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: std::ptr::null_mut(),
        uCallbackMessage: 0,
        uEdge: 0,
        rc: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        lParam: 0,
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    (state & ABS_AUTOHIDE as usize) != 0
}

fn set_autohide(primary_taskbar: HWND, autohide: bool) {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: primary_taskbar,
        uCallbackMessage: 0,
        uEdge: 0,
        rc: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        lParam: if autohide { ABS_AUTOHIDE as isize } else { 0 },
    };
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
}

fn send_win_key_tap() {
    let down = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_LWIN,
                wScan: 0,
                dwFlags: 0,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let up = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_LWIN,
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [down, up];
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

pub fn refresh_foreground_focus() {
    let fg = unsafe { GetForegroundWindow() };
    let show = is_shell_overlay_window(fg);
    state()
        .should_show_due_to_focus
        .store(show, Ordering::Release);
}

pub fn refresh_monitor_bounds() {
    let rect = primary_monitor_rect();
    state().set_monitor_rect(rect);
}

pub fn spawn_worker() -> JoinHandle<()> {
    thread::Builder::new()
        .name("taskbar-worker".to_string())
        .spawn(worker_loop)
        .expect("failed to spawn taskbar worker thread")
}

fn worker_loop() {
    let st = state();
    let mut seen_gen: u64 = 0;

    loop {
        st.wait_for_update(&mut seen_gen);
        let is_final = st.finalising.load(Ordering::Acquire);

        let taskbars = find_taskbars();
        refresh_monitor_bounds();

        if st.win_key_press_requested.swap(false, Ordering::AcqRel) && !is_final {
            send_win_key_tap();
        }

        if let Some(&primary) = taskbars.first() {
            let enabled = st.enabled.load(Ordering::Acquire);
            let autohide_when_disabled = st.autohide_when_disabled.load(Ordering::Acquire);
            let want_autohide = (enabled && !is_final) || autohide_when_disabled;
            set_autohide(primary, want_autohide);
        }

        st.stop_polling.store(false, Ordering::Release);
        let mut attempts: u32 = 0;

        while attempts < 60 && !st.stop_polling.load(Ordering::Acquire) {
            attempts += 1;
            let should_show = st.should_show_taskbar();
            let cmd = if should_show {
                SW_SHOWNOACTIVATE
            } else {
                SW_HIDE
            };

            let mut failed = false;
            for &hwnd in &taskbars {
                unsafe {
                    ShowWindow(hwnd, cmd);
                    let actually_visible = IsWindowVisible(hwnd) != 0;
                    if actually_visible != should_show {
                        failed = true;
                    }
                }
            }

            if is_final {
                break;
            }

            let in_grace_period =
                monotonic_ms() < st.stay_visible_until_ms.load(Ordering::Acquire);

            if in_grace_period {
                attempts = 0;
                thread::sleep(Duration::from_millis(60));
            } else if failed {
                thread::sleep(Duration::from_millis(15));
            } else if should_show {
                break;
            } else {
                // Confirm Windows 11 Explorer doesn't immediately pop the taskbar back up.
                thread::sleep(Duration::from_millis(50));
                attempts = attempts.saturating_add(10);
            }
        }

        if is_final {
            break;
        }
    }
}
