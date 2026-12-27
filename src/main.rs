#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod hooks;
mod shortcut_dialog;
mod state;
mod taskbar;
mod tray;
mod update_dialog;
mod updater;
mod win_util;

use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, TranslateMessage, MSG,
};

use crate::config::load_config;
use crate::state::state;
use crate::taskbar::{
    get_system_autohide, refresh_foreground_focus, refresh_monitor_bounds, spawn_worker,
};
use crate::tray::{cleanup_hooks, create_hidden_window, remove_tray_icon, sync_hooks};
use crate::win_util::to_wide_null;

struct InstanceGuard(HANDLE);

impl InstanceGuard {
    fn acquire() -> Option<Self> {
        let name = to_wide_null("Local\\Hiddeit_SingleInstance");
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
            if handle.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn main() {
    let _instance = match InstanceGuard::acquire() {
        Some(guard) => guard,
        None => return,
    };

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    win_util::enable_system_menu_theme();

    let system_autohide = get_system_autohide();
    let cfg = load_config(system_autohide);
    let st = state();
    st.apply_config(&cfg);

    refresh_monitor_bounds();
    refresh_foreground_focus();

    let worker = spawn_worker();
    st.request_taskbar_update();

    if create_hidden_window().is_none() {
        shutdown(worker);
        return;
    }

    sync_hooks();

    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    shutdown(worker);
}

fn shutdown(worker: std::thread::JoinHandle<()>) {
    cleanup_hooks();
    remove_tray_icon();

    let st = state();
    st.finalising.store(true, Ordering::Release);
    st.should_show_due_to_focus.store(true, Ordering::Release);
    st.request_taskbar_update();

    let _ = worker.join();
}
