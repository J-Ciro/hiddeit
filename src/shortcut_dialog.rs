use std::cell::RefCell;
use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, SetBkColor, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, FW_NORMAL, FW_SEMIBOLD,
    HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, LoadCursorW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowTextW, ShowWindow, TranslateMessage, BS_DEFPUSHBUTTON,
    BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY, WM_KEYDOWN, WM_SETFONT,
    WM_SYSKEYDOWN, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_DLGMODALFRAME, WS_EX_TOPMOST,
    WS_SYSMENU, WS_VISIBLE,
};

use crate::config::Shortcut;
use crate::state::state;
use crate::win_util::{apply_menu_theme, is_system_dark_mode, to_wide_null};

const DLG_CLASS: &str = "HIDDEIT_SHORTCUT_DLG";
const SS_CENTER: u32 = 0x0001;
const ID_DISPLAY: isize = 2001;
const ID_ACCEPT: usize = 2002;
const ID_CANCEL: usize = 2003;

struct DlgState {
    pending: Shortcut,
    accepted: bool,
    dark: bool,
    display_hwnd: HWND,
    bg_brush: HBRUSH,
    bg_color: COLORREF,
    fg_color: COLORREF,
    muted_color: COLORREF,
    font_regular: HFONT,
    font_bold: HFONT,
    hint_hwnd: HWND,
}

thread_local! {
    static DLG: RefCell<Option<DlgState>> = const { RefCell::new(None) };
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn is_modifier_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
    )
}

#[inline]
fn key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

/// Opens a compact modal dialog that captures a keyboard combination live.
/// Returns `Some(shortcut)` if the user clicks **Accept**, or `None` if cancelled.
pub fn show_shortcut_dialog(owner: HWND, current: Shortcut) -> Option<Shortcut> {
    let dark = is_system_dark_mode();
    let (bg_color, fg_color, muted_color) = if dark {
        (rgb(32, 32, 36), rgb(244, 245, 248), rgb(161, 161, 170))
    } else {
        (rgb(245, 245, 247), rgb(24, 24, 27), rgb(113, 113, 122))
    };

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let class_name = to_wide_null(DLG_CLASS);
        let bg_brush = CreateSolidBrush(bg_color);

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dlg_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: bg_brush,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let face = to_wide_null("Segoe UI");
        let font_regular = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            face.as_ptr(),
        );
        let font_bold = CreateFontW(
            -19,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            face.as_ptr(),
        );

        DLG.with(|cell| {
            *cell.borrow_mut() = Some(DlgState {
                pending: current,
                accepted: false,
                dark,
                display_hwnd: std::ptr::null_mut(),
                bg_brush,
                bg_color,
                fg_color,
                muted_color,
                font_regular,
                font_bold,
                hint_hwnd: std::ptr::null_mut(),
            });
        });

        let dlg_w = 340;
        let dlg_h = 175;
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = ((screen_w - dlg_w) / 2).max(0);
        let y = ((screen_h - dlg_h) / 2).max(0);

        let title = to_wide_null("Set Toggle Shortcut");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_CAPTION | WS_SYSMENU,
            x,
            y,
            dlg_w,
            dlg_h,
            owner,
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );

        if hwnd.is_null() {
            cleanup_dlg_resources();
            return None;
        }

        apply_menu_theme(hwnd);
        state().capturing_shortcut.store(true, Ordering::Release);

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            // Capture keystrokes directly so child buttons don't swallow the combination.
            if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                let vk = msg.wParam as u16;
                if handle_key_capture(hwnd, vk) {
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        state().capturing_shortcut.store(false, Ordering::Release);

        let result = DLG.with(|cell| {
            cell.borrow()
                .as_ref()
                .filter(|d| d.accepted)
                .map(|d| d.pending)
        });
        cleanup_dlg_resources();
        result
    }
}

unsafe fn handle_key_capture(hwnd: HWND, vk: u16) -> bool {
    if is_modifier_vk(vk) {
        return true;
    }

    let ctrl = key_down(VK_CONTROL);
    let win = key_down(VK_LWIN) || key_down(VK_RWIN);
    let shift = key_down(VK_SHIFT);
    let alt = key_down(VK_MENU);

    // Escape without modifiers cancels cleanly.
    if vk == VK_ESCAPE && !ctrl && !win && !shift && !alt {
        DLG.with(|cell| {
            if let Some(d) = cell.borrow_mut().as_mut() {
                d.accepted = false;
            }
        });
        DestroyWindow(hwnd);
        return true;
    }

    let sc = Shortcut {
        ctrl,
        win,
        shift,
        alt,
        vk,
    };
    let text = to_wide_null(&sc.display());
    DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().as_mut() {
            d.pending = sc;
            if !d.display_hwnd.is_null() {
                SetWindowTextW(d.display_hwnd, text.as_ptr());
            }
        }
    });
    true
}

unsafe fn cleanup_dlg_resources() {
    DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().take() {
            if !d.bg_brush.is_null() {
                DeleteObject(d.bg_brush);
            }
            if !d.font_regular.is_null() {
                DeleteObject(d.font_regular);
            }
            if !d.font_bold.is_null() {
                DeleteObject(d.font_bold);
            }
        }
    });
}

unsafe extern "system" fn dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let static_cls = to_wide_null("STATIC");
            let btn_cls = to_wide_null("BUTTON");

            let (current_text, font_reg, font_bold) = DLG.with(|cell| {
                let b = cell.borrow();
                let d = b.as_ref().unwrap();
                (d.pending.display(), d.font_regular, d.font_bold)
            });

            let hint_txt = to_wide_null("Press the new key combination:");
            let hint = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                hint_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | SS_CENTER,
                16,
                16,
                292,
                22,
                hwnd,
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            );
            SendMessageW(hint, WM_SETFONT, font_reg as usize, 1);

            let display_txt = to_wide_null(&current_text);
            let display = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                display_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | SS_CENTER,
                16,
                46,
                292,
                34,
                hwnd,
                ID_DISPLAY as HWND,
                hinstance,
                std::ptr::null(),
            );
            SendMessageW(display, WM_SETFONT, font_bold as usize, 1);

            let ok_txt = to_wide_null("Accept");
            let ok_btn = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                ok_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | BS_DEFPUSHBUTTON as u32,
                120,
                96,
                92,
                30,
                hwnd,
                ID_ACCEPT as HWND,
                hinstance,
                std::ptr::null(),
            );
            SendMessageW(ok_btn, WM_SETFONT, font_reg as usize, 1);

            let cancel_txt = to_wide_null("Cancel");
            let cancel_btn = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                cancel_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON as u32,
                220,
                96,
                92,
                30,
                hwnd,
                ID_CANCEL as HWND,
                hinstance,
                std::ptr::null(),
            );
            SendMessageW(cancel_btn, WM_SETFONT, font_reg as usize, 1);

            DLG.with(|cell| {
                if let Some(d) = cell.borrow_mut().as_mut() {
                    d.display_hwnd = display;
                    d.hint_hwnd = hint;
                    let _ = d.dark;
                }
            });
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            let ctrl = lparam as HWND;
            DLG.with(|cell| {
                if let Some(d) = cell.borrow().as_ref() {
                    SetBkMode(hdc, TRANSPARENT as i32);
                    SetBkColor(hdc, d.bg_color);
                    let color = if ctrl == d.hint_hwnd {
                        d.muted_color
                    } else {
                        d.fg_color
                    };
                    SetTextColor(hdc, color);
                    return d.bg_brush as isize;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            })
        }
        WM_COMMAND => {
            let id = wparam & 0xffff;
            if id == ID_ACCEPT {
                DLG.with(|cell| {
                    if let Some(d) = cell.borrow_mut().as_mut() {
                        d.accepted = true;
                    }
                });
                DestroyWindow(hwnd);
                0
            } else if id == ID_CANCEL {
                DLG.with(|cell| {
                    if let Some(d) = cell.borrow_mut().as_mut() {
                        d.accepted = false;
                    }
                });
                DestroyWindow(hwnd);
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CLOSE => {
            DLG.with(|cell| {
                if let Some(d) = cell.borrow_mut().as_mut() {
                    d.accepted = false;
                }
            });
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
