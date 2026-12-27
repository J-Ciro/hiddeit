use std::cell::RefCell;
use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{COLORREF, FreeLibrary, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetTextExtentPoint32W,
    InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, HDC, HFONT, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, LoadCursorW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, CS_DROPSHADOW, CS_HREDRAW,
    CS_VREDRAW, HTCAPTION, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOZORDER, SW_SHOW,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_PAINT, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::Shortcut;
use crate::state::state;
use crate::win_util::{is_system_dark_mode, to_wide_null};

const DLG_CLASS: &str = "HIDDEIT_SHORTCUT_DLG";
const OUT_DEFAULT_PRECIS: u32 = 0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverTarget {
    None,
    Close,
    Cancel,
    Save,
}

#[derive(Clone, Copy)]
struct Palette {
    bg: COLORREF,
    border: COLORREF,
    well_bg: COLORREF,
    well_border: COLORREF,
    key_bg: COLORREF,
    key_border: COLORREF,
    key_lip: COLORREF,
    key_accent: COLORREF,
    key_fg: COLORREF,
    fg: COLORREF,
    muted: COLORREF,
    plus: COLORREF,
    save_bg: COLORREF,
    save_hover: COLORREF,
    save_fg: COLORREF,
    cancel_bg: COLORREF,
    cancel_hover: COLORREF,
    cancel_border: COLORREF,
}

impl Palette {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: rgb(20, 21, 26),
                border: rgb(52, 55, 66),
                well_bg: rgb(14, 15, 19),
                well_border: rgb(38, 40, 49),
                key_bg: rgb(34, 37, 46),
                key_border: rgb(62, 67, 82),
                key_lip: rgb(18, 20, 26),
                key_accent: rgb(56, 189, 248), // Hiddeit sky blue
                key_fg: rgb(244, 246, 250),
                fg: rgb(244, 245, 248),
                muted: rgb(134, 140, 156),
                plus: rgb(90, 96, 112),
                save_bg: rgb(56, 152, 236),
                save_hover: rgb(74, 168, 248),
                save_fg: rgb(255, 255, 255),
                cancel_bg: rgb(32, 34, 42),
                cancel_hover: rgb(44, 47, 58),
                cancel_border: rgb(58, 62, 74),
            }
        } else {
            Self {
                bg: rgb(248, 249, 252),
                border: rgb(212, 217, 226),
                well_bg: rgb(236, 239, 245),
                well_border: rgb(216, 222, 232),
                key_bg: rgb(255, 255, 255),
                key_border: rgb(200, 206, 218),
                key_lip: rgb(218, 223, 232),
                key_accent: rgb(14, 132, 214),
                key_fg: rgb(24, 24, 27),
                fg: rgb(24, 24, 27),
                muted: rgb(107, 114, 128),
                plus: rgb(156, 163, 175),
                save_bg: rgb(14, 132, 214),
                save_hover: rgb(28, 148, 232),
                save_fg: rgb(255, 255, 255),
                cancel_bg: rgb(235, 238, 244),
                cancel_hover: rgb(222, 227, 236),
                cancel_border: rgb(204, 210, 222),
            }
        }
    }
}

struct DlgState {
    pending: Shortcut,
    live_keys: Vec<String>,
    has_live_mods: bool,
    accepted: bool,
    palette: Palette,
    scale: f32,
    hover: HoverTarget,
    pressed: HoverTarget,
    font_title: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    font_key: HFONT,
    rect_close: RECT,
    rect_cancel: RECT,
    rect_save: RECT,
}

thread_local! {
    static DLG: RefCell<Option<DlgState>> = const { RefCell::new(None) };
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn sc(px: i32, scale: f32) -> i32 {
    (px as f32 * scale).round() as i32
}

fn pt_in_rect(rc: &RECT, x: i32, y: i32) -> bool {
    x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
}

fn shortcut_keys(shortcut: Shortcut) -> Vec<String> {
    shortcut
        .display()
        .split('+')
        .map(str::to_string)
        .collect()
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

fn active_modifier_keys() -> Vec<String> {
    let mut keys = Vec::with_capacity(4);
    if key_down(VK_CONTROL) {
        keys.push("Ctrl".to_string());
    }
    if key_down(VK_LWIN) || key_down(VK_RWIN) {
        keys.push("Win".to_string());
    }
    if key_down(VK_SHIFT) {
        keys.push("Shift".to_string());
    }
    if key_down(VK_MENU) {
        keys.push("Alt".to_string());
    }
    keys
}

unsafe fn set_dwm_rounded_corners(hwnd: HWND, dark: bool) {
    let dwm_name = to_wide_null("dwmapi.dll");
    let dwm = LoadLibraryW(dwm_name.as_ptr());
    if dwm.is_null() {
        return;
    }
    if let Some(proc) = GetProcAddress(dwm, c"DwmSetWindowAttribute".as_ptr() as *const u8) {
        type FnDwmSetWindowAttribute =
            unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32;
        let f: FnDwmSetWindowAttribute = std::mem::transmute(proc);

        const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_ROUND: i32 = 2;

        let dark_flag: i32 = i32::from(dark);
        f(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_flag as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let round: i32 = DWMWCP_ROUND;
        f(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
    FreeLibrary(dwm);
}

/// Opens a sleek, frameless, double-buffered modal shortcut picker inspired by Raycast.
/// Each key is rendered as an individual tactile keycap chip with an accent lip.
pub fn show_shortcut_dialog(owner: HWND, current: Shortcut) -> Option<Shortcut> {
    let dark = is_system_dark_mode();
    let palette = Palette::for_mode(dark);

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let class_name = to_wide_null(DLG_CLASS);

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(dlg_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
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
                -sc(height, scale),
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

        let dlg_w = sc(400, scale);
        let dlg_h = sc(218, scale);
        let pad = sc(22, scale);
        let btn_w = sc(84, scale);
        let btn_h = sc(32, scale);
        let btn_y = dlg_h - pad - btn_h;
        let gap = sc(8, scale);

        let rect_save = RECT {
            left: dlg_w - pad - btn_w,
            top: btn_y,
            right: dlg_w - pad,
            bottom: btn_y + btn_h,
        };
        let rect_cancel = RECT {
            left: rect_save.left - gap - btn_w,
            top: btn_y,
            right: rect_save.left - gap,
            bottom: btn_y + btn_h,
        };
        let close_sz = sc(28, scale);
        let rect_close = RECT {
            left: dlg_w - sc(16, scale) - close_sz,
            top: sc(16, scale),
            right: dlg_w - sc(16, scale),
            bottom: sc(16, scale) + close_sz,
        };

        DLG.with(|cell| {
            *cell.borrow_mut() = Some(DlgState {
                pending: current,
                live_keys: shortcut_keys(current),
                has_live_mods: false,
                accepted: false,
                palette,
                scale,
                hover: HoverTarget::None,
                pressed: HoverTarget::None,
                font_title: make_font(15, FW_SEMIBOLD),
                font_body: make_font(13, FW_MEDIUM),
                font_small: make_font(11, FW_NORMAL),
                font_key: make_font(14, FW_SEMIBOLD),
                rect_close,
                rect_cancel,
                rect_save,
            });
        });

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = ((screen_w - dlg_w) / 2).max(0);
        let y = ((screen_h - dlg_h) / 2).max(0);

        let title = to_wide_null("Hiddeit Shortcut");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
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

        set_dwm_rounded_corners(hwnd, dark);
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
                        refresh_modifier_preview(hwnd);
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

unsafe fn refresh_modifier_preview(hwnd: HWND) {
    let mods = active_modifier_keys();
    DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().as_mut() {
            if mods.is_empty() {
                d.has_live_mods = false;
                d.live_keys = shortcut_keys(d.pending);
            } else {
                d.has_live_mods = true;
                d.live_keys = mods;
            }
        }
    });
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

unsafe fn handle_key_down(hwnd: HWND, vk: u16) -> bool {
    if is_modifier_vk(vk) {
        refresh_modifier_preview(hwnd);
        return true;
    }

    let ctrl = key_down(VK_CONTROL);
    let win = key_down(VK_LWIN) || key_down(VK_RWIN);
    let shift = key_down(VK_SHIFT);
    let alt = key_down(VK_MENU);

    if vk == VK_ESCAPE && !ctrl && !win && !shift && !alt {
        DLG.with(|cell| {
            if let Some(d) = cell.borrow_mut().as_mut() {
                d.accepted = false;
            }
        });
        DestroyWindow(hwnd);
        return true;
    }

    let sc_new = Shortcut {
        ctrl,
        win,
        shift,
        alt,
        vk,
    };

    DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().as_mut() {
            d.pending = sc_new;
            d.has_live_mods = false;
            d.live_keys = shortcut_keys(sc_new);
        }
    });
    InvalidateRect(hwnd, std::ptr::null(), 0);
    true
}

unsafe fn cleanup_dlg_resources() {
    DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().take() {
            for f in [d.font_title, d.font_body, d.font_small, d.font_key] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
    });
}

unsafe fn draw_round_box(
    hdc: HDC,
    rc: &RECT,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
    border_width: i32,
) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, border_width, border);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, pen);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    DeleteObject(brush);
    DeleteObject(pen);
}

unsafe fn draw_label(
    hdc: HDC,
    text: &str,
    rc: &RECT,
    font: HFONT,
    color: COLORREF,
    flags: u32,
) {
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, color);
    let old_f = SelectObject(hdc, font);
    let mut wide = to_wide_null(text);
    let mut copy = *rc;
    DrawTextW(hdc, wide.as_mut_ptr(), (wide.len() - 1) as i32, &mut copy, flags);
    SelectObject(hdc, old_f);
}

unsafe fn paint_dialog(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    GetClientRect(hwnd, &mut client);
    let w = (client.right - client.left).max(1);
    let h = (client.bottom - client.top).max(1);

    // Double buffer onto memory DC for zero flicker.
    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp);

    DLG.with(|cell| {
        let borrow = cell.borrow();
        let Some(d) = borrow.as_ref() else {
            return;
        };
        let p = d.palette;
        let s = d.scale;

        // 1. Background + crisp rounded outer border
        let bg_brush = CreateSolidBrush(p.bg);
        FillRect(mem_dc, &client, bg_brush);
        DeleteObject(bg_brush);
        draw_round_box(mem_dc, &client, sc(16, s), p.bg, p.border, 1);

        let pad = sc(22, s);

        // 2. Header title & subtitle
        let title_rc = RECT {
            left: pad,
            top: sc(18, s),
            right: d.rect_close.left - sc(8, s),
            bottom: sc(42, s),
        };
        draw_label(
            mem_dc,
            "Toggle Shortcut",
            &title_rc,
            d.font_title,
            p.fg,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let sub_rc = RECT {
            left: pad,
            top: sc(40, s),
            right: w - pad,
            bottom: sc(58, s),
        };
        let sub_text = if d.has_live_mods {
            "Now press a key..."
        } else {
            "Press any key combination"
        };
        draw_label(
            mem_dc,
            sub_text,
            &sub_rc,
            d.font_small,
            p.muted,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // Close button (minimal ×)
        if d.hover == HoverTarget::Close {
            draw_round_box(mem_dc, &d.rect_close, sc(8, s), p.cancel_hover, p.cancel_hover, 1);
        }
        draw_label(
            mem_dc,
            "\u{00D7}",
            &d.rect_close,
            d.font_title,
            if d.hover == HoverTarget::Close {
                p.fg
            } else {
                p.muted
            },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // 3. Keycap well container (Raycast-inspired recessed dark tray)
        let well_rc = RECT {
            left: pad,
            top: sc(74, s),
            right: w - pad,
            bottom: sc(146, s),
        };
        draw_round_box(mem_dc, &well_rc, sc(12, s), p.well_bg, p.well_border, 1);

        // Measure each keycap width so the whole row is perfectly centered.
        let old_key_font = SelectObject(mem_dc, d.font_key);
        let key_h = sc(40, s);
        let key_pad_x = sc(16, s);
        let min_key_w = sc(42, s);
        let plus_w = sc(18, s);

        let mut widths = Vec::with_capacity(d.live_keys.len());
        let mut total_w = 0;
        for (i, label) in d.live_keys.iter().enumerate() {
            let wide = to_wide_null(label);
            let mut sz = windows_sys::Win32::Foundation::SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(mem_dc, wide.as_ptr(), (wide.len() - 1) as i32, &mut sz);
            let kw = (sz.cx + key_pad_x * 2).max(min_key_w);
            widths.push(kw);
            total_w += kw;
            if i + 1 < d.live_keys.len() {
                total_w += plus_w;
            }
        }
        SelectObject(mem_dc, old_key_font);

        let mut cur_x = well_rc.left + ((well_rc.right - well_rc.left) - total_w) / 2;
        let key_y = well_rc.top + ((well_rc.bottom - well_rc.top) - key_h) / 2 - sc(1, s);

        for (i, label) in d.live_keys.iter().enumerate() {
            let kw = widths[i];

            // Tactile bottom lip (subtle 3D keycap depth)
            let lip_rc = RECT {
                left: cur_x,
                top: key_y + sc(3, s),
                right: cur_x + kw,
                bottom: key_y + key_h + sc(3, s),
            };
            draw_round_box(mem_dc, &lip_rc, sc(9, s), p.key_lip, p.key_border, 1);

            // Main keycap face
            let key_rc = RECT {
                left: cur_x,
                top: key_y,
                right: cur_x + kw,
                bottom: key_y + key_h,
            };
            draw_round_box(mem_dc, &key_rc, sc(9, s), p.key_bg, p.key_border, 1);

            // Signature accent underline bar (subtle Raycast-style colored bar)
            let bar_w = (kw - sc(18, s)).max(sc(12, s));
            let bar_h = sc(2, s).max(2);
            let bar_x = cur_x + (kw - bar_w) / 2;
            let bar_rc = RECT {
                left: bar_x,
                top: key_rc.bottom - sc(6, s),
                right: bar_x + bar_w,
                bottom: key_rc.bottom - sc(6, s) + bar_h,
            };
            draw_round_box(mem_dc, &bar_rc, bar_h, p.key_accent, p.key_accent, 0);

            // Keycap text (shifted 2px up for visual balance above the accent bar)
            let txt_rc = RECT {
                left: key_rc.left,
                top: key_rc.top,
                right: key_rc.right,
                bottom: key_rc.bottom - sc(4, s),
            };
            draw_label(
                mem_dc,
                label,
                &txt_rc,
                d.font_key,
                p.key_fg,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            cur_x += kw;
            if i + 1 < d.live_keys.len() {
                let plus_rc = RECT {
                    left: cur_x,
                    top: key_y,
                    right: cur_x + plus_w,
                    bottom: key_y + key_h,
                };
                draw_label(
                    mem_dc,
                    "+",
                    &plus_rc,
                    d.font_small,
                    p.plus,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                cur_x += plus_w;
            }
        }

        // 4. Footer hint + pill buttons
        let hint_rc = RECT {
            left: pad,
            top: d.rect_cancel.top,
            right: d.rect_cancel.left - sc(8, s),
            bottom: d.rect_cancel.bottom,
        };
        draw_label(
            mem_dc,
            "Esc to cancel",
            &hint_rc,
            d.font_small,
            p.muted,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let cancel_fill = if d.hover == HoverTarget::Cancel {
            p.cancel_hover
        } else {
            p.cancel_bg
        };
        draw_round_box(
            mem_dc,
            &d.rect_cancel,
            sc(8, s),
            cancel_fill,
            p.cancel_border,
            1,
        );
        draw_label(
            mem_dc,
            "Cancel",
            &d.rect_cancel,
            d.font_body,
            p.fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let save_fill = if d.hover == HoverTarget::Save {
            p.save_hover
        } else {
            p.save_bg
        };
        draw_round_box(mem_dc, &d.rect_save, sc(8, s), save_fill, save_fill, 1);
        draw_label(
            mem_dc,
            "Save",
            &d.rect_save,
            d.font_body,
            p.save_fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

fn hit_test(x: i32, y: i32) -> HoverTarget {
    DLG.with(|cell| {
        let b = cell.borrow();
        let Some(d) = b.as_ref() else {
            return HoverTarget::None;
        };
        if pt_in_rect(&d.rect_close, x, y) {
            HoverTarget::Close
        } else if pt_in_rect(&d.rect_save, x, y) {
            HoverTarget::Save
        } else if pt_in_rect(&d.rect_cancel, x, y) {
            HoverTarget::Cancel
        } else {
            HoverTarget::None
        }
    })
}

fn mouse_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_dialog(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(lparam);
            let target = hit_test(x, y);
            let changed = DLG.with(|cell| {
                if let Some(d) = cell.borrow_mut().as_mut() {
                    if d.hover != target {
                        d.hover = target;
                        return true;
                    }
                }
                false
            });
            if changed {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lparam);
            let target = hit_test(x, y);
            if target == HoverTarget::None {
                // Allow dragging the frameless window from any empty area.
                ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            } else {
                DLG.with(|cell| {
                    if let Some(d) = cell.borrow_mut().as_mut() {
                        d.pressed = target;
                    }
                });
            }
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(lparam);
            let target = hit_test(x, y);
            let pressed = DLG.with(|cell| {
                if let Some(d) = cell.borrow_mut().as_mut() {
                    let prev = d.pressed;
                    d.pressed = HoverTarget::None;
                    prev
                } else {
                    HoverTarget::None
                }
            });
            if pressed == target {
                match target {
                    HoverTarget::Save => {
                        DLG.with(|cell| {
                            if let Some(d) = cell.borrow_mut().as_mut() {
                                d.accepted = true;
                            }
                        });
                        DestroyWindow(hwnd);
                    }
                    HoverTarget::Cancel | HoverTarget::Close => {
                        DLG.with(|cell| {
                            if let Some(d) = cell.borrow_mut().as_mut() {
                                d.accepted = false;
                            }
                        });
                        DestroyWindow(hwnd);
                    }
                    HoverTarget::None => {}
                }
            }
            0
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
