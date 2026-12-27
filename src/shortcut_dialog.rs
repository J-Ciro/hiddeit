use std::cell::RefCell;
use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
    FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, LoadCursorW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOZORDER, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_KEYDOWN, WM_KEYUP,
    WM_SETFONT, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_DLGMODALFRAME,
    WS_EX_TOPMOST, WS_SYSMENU, WS_VISIBLE,
};

use crate::config::Shortcut;
use crate::state::state;
use crate::win_util::{apply_menu_theme, is_system_dark_mode, to_wide_null};

const DLG_CLASS: &str = "HIDDEIT_SHORTCUT_DLG";
const ID_ACCEPT: usize = 2002;
const ID_CANCEL: usize = 2003;
const BS_OWNERDRAW: u32 = 0x0000_000B;
const ODS_SELECTED: u32 = 0x0001;
const ODS_FOCUS: u32 = 0x0010;
const OUT_DEFAULT_PRECIS: u32 = 0;

#[repr(C)]
struct DrawItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    hdc: HDC,
    rc_item: RECT,
    item_data: usize,
}

#[derive(Clone, Copy)]
struct Theme {
    bg: COLORREF,
    card_bg: COLORREF,
    card_border: COLORREF,
    fg: COLORREF,
    muted: COLORREF,
    accent: COLORREF,
    accent_pressed: COLORREF,
    accent_fg: COLORREF,
    btn_bg: COLORREF,
    btn_pressed: COLORREF,
    btn_border: COLORREF,
}

impl Theme {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: rgb(28, 29, 34),
                card_bg: rgb(40, 42, 50),
                card_border: rgb(62, 66, 78),
                fg: rgb(244, 245, 248),
                muted: rgb(154, 160, 174),
                accent: rgb(56, 152, 236),
                accent_pressed: rgb(40, 124, 200),
                accent_fg: rgb(255, 255, 255),
                btn_bg: rgb(46, 48, 56),
                btn_pressed: rgb(60, 63, 74),
                btn_border: rgb(74, 78, 92),
            }
        } else {
            Self {
                bg: rgb(246, 247, 250),
                card_bg: rgb(255, 255, 255),
                card_border: rgb(218, 222, 230),
                fg: rgb(24, 24, 27),
                muted: rgb(100, 108, 120),
                accent: rgb(15, 118, 212),
                accent_pressed: rgb(12, 96, 176),
                accent_fg: rgb(255, 255, 255),
                btn_bg: rgb(235, 237, 242),
                btn_pressed: rgb(220, 224, 232),
                btn_border: rgb(202, 208, 218),
            }
        }
    }
}

struct DlgState {
    pending: Shortcut,
    preview_text: String,
    accepted: bool,
    theme: Theme,
    bg_brush: HBRUSH,
    card_hwnd: HWND,
    hint_hwnd: HWND,
    font_regular: HFONT,
    font_bold: HFONT,
    font_small: HFONT,
    scale: f32,
}

thread_local! {
    static DLG: RefCell<Option<DlgState>> = const { RefCell::new(None) };
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn s(px: i32, scale: f32) -> i32 {
    (px as f32 * scale).round() as i32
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

fn active_modifiers_preview() -> Option<String> {
    let mut parts = Vec::with_capacity(4);
    if key_down(VK_CONTROL) {
        parts.push("Ctrl");
    }
    if key_down(VK_LWIN) || key_down(VK_RWIN) {
        parts.push("Win");
    }
    if key_down(VK_SHIFT) {
        parts.push("Shift");
    }
    if key_down(VK_MENU) {
        parts.push("Alt");
    }
    if parts.is_empty() {
        None
    } else {
        parts.push("...");
        Some(parts.join(" + "))
    }
}

/// Opens a modern, theme-aware modal dialog that captures a keyboard combination live.
/// Returns `Some(shortcut)` if the user clicks **Accept**, or `None` if cancelled.
pub fn show_shortcut_dialog(owner: HWND, current: Shortcut) -> Option<Shortcut> {
    let dark = is_system_dark_mode();
    let theme = Theme::for_mode(dark);

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let class_name = to_wide_null(DLG_CLASS);
        let bg_brush = CreateSolidBrush(theme.bg);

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

        let scale = if !owner.is_null() {
            let dpi = GetDpiForWindow(owner);
            if dpi > 0 {
                dpi as f32 / 96.0
            } else {
                1.0
            }
        } else {
            1.0
        };

        let make_font = |height: i32, weight: u32| -> HFONT {
            let face = to_wide_null("Segoe UI");
            CreateFontW(
                -s(height, scale),
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                face.as_ptr(),
            )
        };

        let font_regular = make_font(13, FW_NORMAL);
        let font_small = make_font(11, FW_NORMAL);
        let font_bold = make_font(18, FW_SEMIBOLD);

        DLG.with(|cell| {
            *cell.borrow_mut() = Some(DlgState {
                pending: current,
                preview_text: current.display().replace('+', " + "),
                accepted: false,
                theme,
                bg_brush,
                card_hwnd: std::ptr::null_mut(),
                hint_hwnd: std::ptr::null_mut(),
                font_regular,
                font_bold,
                font_small,
                scale,
            });
        });

        let dlg_w = s(360, scale);
        let dlg_h = s(212, scale);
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

        // Apply Windows 11 dark/light title bar & rounded corners.
        apply_menu_theme(hwnd);
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, dlg_w, dlg_h, SWP_NOZORDER);

        state().capturing_shortcut.store(true, Ordering::Release);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            match msg.message {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let vk = msg.wParam as u16;
                    if handle_key_down(hwnd, vk) {
                        continue;
                    }
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    let vk = msg.wParam as u16;
                    if is_modifier_vk(vk) {
                        update_modifier_preview();
                        continue;
                    }
                }
                _ => {}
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

unsafe fn update_modifier_preview() {
    let preview = active_modifiers_preview();
    // Copy card_hwnd and drop RefCell borrow BEFORE calling InvalidateRect.
    let card_hwnd = DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().as_mut() {
            d.preview_text = preview.unwrap_or_else(|| d.pending.display().replace('+', " + "));
            d.card_hwnd
        } else {
            std::ptr::null_mut()
        }
    });
    if !card_hwnd.is_null() {
        InvalidateRect(card_hwnd, std::ptr::null(), 1);
    }
}

unsafe fn handle_key_down(hwnd: HWND, vk: u16) -> bool {
    if is_modifier_vk(vk) {
        update_modifier_preview();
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

    // Update state and DROP the RefCell borrow BEFORE calling InvalidateRect!
    let card_hwnd = DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().as_mut() {
            d.pending = sc;
            d.preview_text = sc.display().replace('+', " + ");
            d.card_hwnd
        } else {
            std::ptr::null_mut()
        }
    });

    if !card_hwnd.is_null() {
        InvalidateRect(card_hwnd, std::ptr::null(), 1);
    }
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
            if !d.font_small.is_null() {
                DeleteObject(d.font_small);
            }
        }
    });
}

unsafe fn draw_shortcut_card(dis: &DrawItemStruct) {
    let (text, theme, font, scale) = DLG.with(|cell| {
        let b = cell.borrow();
        let d = b.as_ref().unwrap();
        (d.preview_text.clone(), d.theme, d.font_bold, d.scale)
    });

    let bg_brush = CreateSolidBrush(theme.bg);
    FillRect(dis.hdc, &dis.rc_item, bg_brush);
    DeleteObject(bg_brush);

    let card_brush = CreateSolidBrush(theme.card_bg);
    let border_pen = CreatePen(PS_SOLID, 1, theme.card_border);
    let old_brush = SelectObject(dis.hdc, card_brush);
    let old_pen = SelectObject(dis.hdc, border_pen);
    let rad = s(10, scale);
    RoundRect(
        dis.hdc,
        dis.rc_item.left,
        dis.rc_item.top,
        dis.rc_item.right,
        dis.rc_item.bottom,
        rad,
        rad,
    );
    SelectObject(dis.hdc, old_brush);
    SelectObject(dis.hdc, old_pen);
    DeleteObject(card_brush);
    DeleteObject(border_pen);

    SetBkMode(dis.hdc, TRANSPARENT as i32);
    SetTextColor(dis.hdc, theme.fg);
    let old_font = SelectObject(dis.hdc, font);
    let mut wide = to_wide_null(&text);
    let mut rc = dis.rc_item;
    DrawTextW(
        dis.hdc,
        wide.as_mut_ptr(),
        (wide.len() - 1) as i32,
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(dis.hdc, old_font);
}

unsafe fn draw_flat_button(dis: &DrawItemStruct, label: &str, primary: bool) {
    let (theme, font, scale) = DLG.with(|cell| {
        let b = cell.borrow();
        let d = b.as_ref().unwrap();
        (d.theme, d.font_regular, d.scale)
    });

    let pressed = (dis.item_state & ODS_SELECTED) != 0;
    let focused = (dis.item_state & ODS_FOCUS) != 0;

    let outer = CreateSolidBrush(theme.bg);
    FillRect(dis.hdc, &dis.rc_item, outer);
    DeleteObject(outer);

    let (fill, border, text_color) = if primary {
        (
            if pressed {
                theme.accent_pressed
            } else {
                theme.accent
            },
            if focused { theme.fg } else { theme.accent },
            theme.accent_fg,
        )
    } else {
        (
            if pressed {
                theme.btn_pressed
            } else {
                theme.btn_bg
            },
            if focused {
                theme.accent
            } else {
                theme.btn_border
            },
            theme.fg,
        )
    };

    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let old_brush = SelectObject(dis.hdc, brush);
    let old_pen = SelectObject(dis.hdc, pen);
    let rad = s(8, scale);
    RoundRect(
        dis.hdc,
        dis.rc_item.left,
        dis.rc_item.top,
        dis.rc_item.right,
        dis.rc_item.bottom,
        rad,
        rad,
    );
    SelectObject(dis.hdc, old_brush);
    SelectObject(dis.hdc, old_pen);
    DeleteObject(brush);
    DeleteObject(pen);

    SetBkMode(dis.hdc, TRANSPARENT as i32);
    SetTextColor(dis.hdc, text_color);
    let old_font = SelectObject(dis.hdc, font);
    let mut wide = to_wide_null(label);
    let mut rc = dis.rc_item;
    DrawTextW(
        dis.hdc,
        wide.as_mut_ptr(),
        (wide.len() - 1) as i32,
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(dis.hdc, old_font);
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

            let (font_reg, font_small, scale) = DLG.with(|cell| {
                let b = cell.borrow();
                let d = b.as_ref().unwrap();
                (d.font_regular, d.font_small, d.scale)
            });

            let pad_x = s(20, scale);
            let inner_w = s(304, scale);

            let hint_txt = to_wide_null("Press any key combination (Esc to cancel)");
            let hint = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                hint_txt.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                pad_x,
                s(18, scale),
                inner_w,
                s(20, scale),
                hwnd,
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            );
            SendMessageW(hint, WM_SETFONT, font_small as usize, 1);

            // Owner-drawn rounded badge showing the live shortcut combination.
            let card = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                pad_x,
                s(46, scale),
                inner_w,
                s(58, scale),
                hwnd,
                2001 as HWND,
                hinstance,
                std::ptr::null(),
            );

            let btn_w = s(96, scale);
            let btn_h = s(34, scale);
            let btn_y = s(122, scale);
            let gap = s(10, scale);
            let cancel_x = pad_x + inner_w - btn_w;
            let accept_x = cancel_x - gap - btn_w;

            let _ok_btn = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                accept_x,
                btn_y,
                btn_w,
                btn_h,
                hwnd,
                ID_ACCEPT as HWND,
                hinstance,
                std::ptr::null(),
            );

            let _cancel_btn = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                cancel_x,
                btn_y,
                btn_w,
                btn_h,
                hwnd,
                ID_CANCEL as HWND,
                hinstance,
                std::ptr::null(),
            );
            let _ = font_reg;

            DLG.with(|cell| {
                if let Some(d) = cell.borrow_mut().as_mut() {
                    d.card_hwnd = card;
                    d.hint_hwnd = hint;
                }
            });
            0
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DrawItemStruct);
            match dis.ctl_id as usize {
                2001 => draw_shortcut_card(dis),
                ID_ACCEPT => draw_flat_button(dis, "Accept", true),
                ID_CANCEL => draw_flat_button(dis, "Cancel", false),
                _ => {}
            }
            1
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            DLG.with(|cell| {
                if let Some(d) = cell.borrow().as_ref() {
                    SetBkMode(hdc, TRANSPARENT as i32);
                    SetBkColor(hdc, d.theme.bg);
                    SetTextColor(hdc, d.theme.muted);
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
