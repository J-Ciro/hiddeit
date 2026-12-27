use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use windows_sys::Win32::Foundation::{HWND, RECT};

use crate::config::{Config, Shortcut};
use crate::win_util::monotonic_ms;

pub const APP_NAME: &str = "Hiddeit";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_URL: &str = "https://github.com/J-Ciro/hiddeit/releases";

pub struct AppState {
    pub enabled: AtomicBool,
    pub toggle_shortcut_enabled: AtomicBool,
    pub toggle_shortcut_bits: AtomicU32,
    pub scroll_activation_enabled: AtomicBool,
    pub autohide_when_disabled: AtomicBool,
    pub auto_launch_enabled: AtomicBool,

    pub main_hwnd: AtomicUsize,
    pub capturing_shortcut: AtomicBool,
    pub finalising: AtomicBool,
    pub should_show_due_to_focus: AtomicBool,
    pub is_win_key_down: AtomicBool,
    pub stay_visible_until_ms: AtomicI64,
    pub win_key_press_requested: AtomicBool,
    pub last_scroll_trigger_ms: AtomicI64,
    pub stop_polling: AtomicBool,

    // Lock-free monitor bounds for WH_MOUSE_LL hot path.
    pub monitor_left: AtomicI32,
    pub monitor_right: AtomicI32,
    pub monitor_bottom: AtomicI32,

    wake: (Mutex<u64>, Condvar),
}

static STATE: OnceLock<AppState> = OnceLock::new();

pub fn state() -> &'static AppState {
    STATE.get_or_init(|| AppState {
        enabled: AtomicBool::new(true),
        toggle_shortcut_enabled: AtomicBool::new(false),
        toggle_shortcut_bits: AtomicU32::new(Shortcut::default().pack()),
        scroll_activation_enabled: AtomicBool::new(true),
        autohide_when_disabled: AtomicBool::new(true),
        auto_launch_enabled: AtomicBool::new(false),

        main_hwnd: AtomicUsize::new(0),
        capturing_shortcut: AtomicBool::new(false),
        finalising: AtomicBool::new(false),
        should_show_due_to_focus: AtomicBool::new(false),
        is_win_key_down: AtomicBool::new(false),
        stay_visible_until_ms: AtomicI64::new(0),
        win_key_press_requested: AtomicBool::new(false),
        last_scroll_trigger_ms: AtomicI64::new(0),
        stop_polling: AtomicBool::new(false),

        monitor_left: AtomicI32::new(0),
        monitor_right: AtomicI32::new(0),
        monitor_bottom: AtomicI32::new(0),

        wake: (Mutex::new(0), Condvar::new()),
    })
}

impl AppState {
    pub fn apply_config(&self, cfg: &Config) {
        self.enabled.store(cfg.enabled, Ordering::Release);
        self.toggle_shortcut_enabled
            .store(cfg.toggle_shortcut_enabled, Ordering::Release);
        self.toggle_shortcut_bits
            .store(cfg.toggle_shortcut.pack(), Ordering::Release);
        self.scroll_activation_enabled
            .store(cfg.scroll_activation_enabled, Ordering::Release);
        self.autohide_when_disabled
            .store(cfg.autohide_when_disabled, Ordering::Release);
        self.auto_launch_enabled
            .store(cfg.auto_launch_enabled, Ordering::Release);
    }

    pub fn snapshot_config(&self) -> Config {
        Config {
            enabled: self.enabled.load(Ordering::Acquire),
            toggle_shortcut_enabled: self.toggle_shortcut_enabled.load(Ordering::Acquire),
            toggle_shortcut: Shortcut::unpack(self.toggle_shortcut_bits.load(Ordering::Acquire)),
            scroll_activation_enabled: self.scroll_activation_enabled.load(Ordering::Acquire),
            autohide_when_disabled: self.autohide_when_disabled.load(Ordering::Acquire),
            auto_launch_enabled: self.auto_launch_enabled.load(Ordering::Acquire),
        }
    }

    pub fn toggle_shortcut(&self) -> Shortcut {
        Shortcut::unpack(self.toggle_shortcut_bits.load(Ordering::Acquire))
    }

    pub fn set_main_hwnd(&self, hwnd: HWND) {
        self.main_hwnd.store(hwnd as usize, Ordering::Release);
    }

    pub fn main_hwnd(&self) -> HWND {
        self.main_hwnd.load(Ordering::Acquire) as HWND
    }

    pub fn set_monitor_rect(&self, rect: RECT) {
        self.monitor_left.store(rect.left, Ordering::Release);
        self.monitor_right.store(rect.right, Ordering::Release);
        self.monitor_bottom.store(rect.bottom, Ordering::Release);
    }

    pub fn is_cursor_at_bottom_edge(&self, x: i32, y: i32) -> bool {
        let left = self.monitor_left.load(Ordering::Acquire);
        let right = self.monitor_right.load(Ordering::Acquire);
        let bottom = self.monitor_bottom.load(Ordering::Acquire);
        bottom > 0 && y >= bottom - 1 && x >= left && x < right
    }

    pub fn should_show_taskbar(&self) -> bool {
        if !self.enabled.load(Ordering::Acquire) || self.finalising.load(Ordering::Acquire) {
            return true;
        }
        self.should_show_due_to_focus.load(Ordering::Acquire)
            || self.is_win_key_down.load(Ordering::Acquire)
            || monotonic_ms() < self.stay_visible_until_ms.load(Ordering::Acquire)
    }

    pub fn request_taskbar_update(&self) {
        self.stop_polling.store(true, Ordering::Release);
        let (lock, cvar) = &self.wake;
        if let Ok(mut gen) = lock.lock() {
            *gen = gen.wrapping_add(1);
            cvar.notify_one();
        }
    }

    /// Waits until `request_taskbar_update()` is called with a newer generation than `seen_gen`.
    pub fn wait_for_update(&self, seen_gen: &mut u64) {
        let (lock, cvar) = &self.wake;
        if let Ok(mut gen) = lock.lock() {
            while *gen == *seen_gen {
                gen = match cvar.wait(gen) {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
            }
            *seen_gen = *gen;
        }
    }
}
