use std::cell::RefCell;

use windows_sys::Win32::Foundation::{COLORREF, FreeLibrary, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
    InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, HDC, HFONT, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, LoadCursorW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, CS_DROPSHADOW, CS_HREDRAW,
    CS_VREDRAW, HTCAPTION, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOZORDER, SW_SHOW,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCLBUTTONDOWN, WM_PAINT, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};

use crate::win_util::{is_system_dark_mode, to_wide_null};

const DLG_CLASS: &str = "HIDDEIT_UPDATE_DLG";
const OUT_DEFAULT_PRECIS: u32 = 0;

#[derive(Clone, Copy)]
pub enum UpdateKind {
    UpToDate,
    Available,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverTarget {
    None,
    Close,
    Secondary,
    Primary,
}

#[derive(Clone, Copy)]
struct Palette {
    bg: COLORREF,
    border: COLORREF,
    fg: COLORREF,
    muted: COLORREF,
    badge_bg: COLORREF,
    badge_border: COLORREF,
    badge_fg: COLORREF,
    primary_bg: COLORREF,
    primary_hover: COLORREF,
    primary_fg: COLORREF,
    secondary_bg: COLORREF,
    secondary_hover: COLORREF,
    secondary_border: COLORREF,
}

impl Palette {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: rgb(22, 22, 25),
                border: rgb(52, 53, 60),
                fg: rgb(244, 245, 247),
                muted: rgb(142, 145, 154),
                badge_bg: rgb(36, 37, 42),
                badge_border: rgb(62, 64, 72),
                badge_fg: rgb(236, 238, 242),
                primary_bg: rgb(244, 245, 247),
                primary_hover: rgb(255, 255, 255),
                primary_fg: rgb(18, 19, 22),
                secondary_bg: rgb(33, 34, 39),
                secondary_hover: rgb(46, 48, 54),
                secondary_border: rgb(60, 62, 70),
            }
        } else {
            Self {
                bg: rgb(250, 250, 252),
                border: rgb(214, 216, 224),
                fg: rgb(24, 24, 27),
                muted: rgb(108, 112, 122),
                badge_bg: rgb(236, 237, 242),
                badge_border: rgb(206, 209, 218),
                badge_fg: rgb(28, 30, 36),
                primary_bg: rgb(24, 24, 27),
                primary_hover: rgb(42, 44, 52),
                primary_fg: rgb(255, 255, 255),
                secondary_bg: rgb(236, 237, 241),
                secondary_hover: rgb(224, 226, 232),
                secondary_border: rgb(206, 209, 218),
            }
        }
    }
}

struct DlgState {
    kind: UpdateKind,
    title: String,
    message: String,
    primary_label: String,
    secondary_label: Option<String>,
    accepted: bool,
    palette: Palette,
    scale: f32,
    hover: HoverTarget,
    pressed: HoverTarget,
    font_title: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    rect_close: RECT,
    rect_primary: RECT,
    rect_secondary: RECT,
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

/// Shows a sleek monochrome update dialog matching the shortcut picker aesthetic.
/// Returns `true` if the user clicked the primary action button (`Download` / `OK`).
pub fn show_update_dialog(
    owner: HWND,
    kind: UpdateKind,
    title: &str,
    message: &str,
    primary_label: &str,
    secondary_label: Option<&str>,
) -> bool {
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

        let dlg_w = sc(356, scale);
        let dlg_h = sc(160, scale);
        let pad = sc(22, scale);
        let btn_w = sc(88, scale);
        let btn_h = sc(32, scale);
        let btn_y = dlg_h - pad - btn_h;
        let gap = sc(8, scale);

        let rect_primary = RECT {
            left: dlg_w - pad - btn_w,
            top: btn_y,
            right: dlg_w - pad,
            bottom: btn_y + btn_h,
        };
        let rect_secondary = if secondary_label.is_some() {
            RECT {
                left: rect_primary.left - gap - btn_w,
                top: btn_y,
                right: rect_primary.left - gap,
                bottom: btn_y + btn_h,
            }
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            }
        };
        let close_sz = sc(28, scale);
        let rect_close = RECT {
            left: dlg_w - sc(14, scale) - close_sz,
            top: sc(14, scale),
            right: dlg_w - sc(14, scale),
            bottom: sc(14, scale) + close_sz,
        };

        DLG.with(|cell| {
            *cell.borrow_mut() = Some(DlgState {
                kind,
                title: title.to_string(),
                message: message.to_string(),
                primary_label: primary_label.to_string(),
                secondary_label: secondary_label.map(str::to_string),
                accepted: false,
                palette,
                scale,
                hover: HoverTarget::None,
                pressed: HoverTarget::None,
                font_title: make_font(15, FW_SEMIBOLD),
                font_body: make_font(13, FW_MEDIUM),
                font_small: make_font(12, FW_NORMAL),
                rect_close,
                rect_primary,
                rect_secondary,
            });
        });

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = ((screen_w - dlg_w) / 2).max(0);
        let y = ((screen_h - dlg_h) / 2).max(0);

        let wide_title = to_wide_null(title);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            wide_title.as_ptr(),
            WS_POPUP,
            x,
            y,
            dlg_w,
            dlg_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );

        if hwnd.is_null() {
            cleanup_dlg();
            return false;
        }

        set_dwm_rounded_corners(hwnd, dark);
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, dlg_w, dlg_h, SWP_NOZORDER);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN {
                let vk = msg.wParam as u16;
                if vk == VK_ESCAPE {
                    DestroyWindow(hwnd);
                    continue;
                }
                if vk == VK_RETURN {
                    DLG.with(|cell| {
                        if let Some(d) = cell.borrow_mut().as_mut() {
                            d.accepted = true;
                        }
                    });
                    DestroyWindow(hwnd);
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let accepted = DLG.with(|cell| cell.borrow().as_ref().is_some_and(|d| d.accepted));
        cleanup_dlg();
        accepted
    }
}

unsafe fn cleanup_dlg() {
    DLG.with(|cell| {
        if let Some(d) = cell.borrow_mut().take() {
            for f in [d.font_title, d.font_body, d.font_small] {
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
        let pad = sc(22, s);

        let bg_brush = CreateSolidBrush(p.bg);
        FillRect(mem_dc, &client, bg_brush);
        DeleteObject(bg_brush);
        draw_round_box(mem_dc, &client, sc(16, s), p.bg, p.border, 1);

        // Minimal circular status badge (no legacy Windows XP/95 icon!)
        let badge_sz = sc(40, s);
        let badge_x = pad;
        let badge_y = sc(28, s);
        let badge_rc = RECT {
            left: badge_x,
            top: badge_y,
            right: badge_x + badge_sz,
            bottom: badge_y + badge_sz,
        };
        let bb = CreateSolidBrush(p.badge_bg);
        let bp = CreatePen(PS_SOLID, 1, p.badge_border);
        let old_b = SelectObject(mem_dc, bb);
        let old_p = SelectObject(mem_dc, bp);
        Ellipse(mem_dc, badge_rc.left, badge_rc.top, badge_rc.right, badge_rc.bottom);
        SelectObject(mem_dc, old_b);
        SelectObject(mem_dc, old_p);
        DeleteObject(bb);
        DeleteObject(bp);

        let glyph = match d.kind {
            UpdateKind::UpToDate => "\u{2713}", // ✓
            UpdateKind::Available => "\u{2193}", // ↓
            UpdateKind::Error => "!",
        };
        draw_label(
            mem_dc,
            glyph,
            &badge_rc,
            d.font_title,
            p.badge_fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // Close ×
        if d.hover == HoverTarget::Close {
            draw_round_box(
                mem_dc,
                &d.rect_close,
                sc(8, s),
                p.secondary_hover,
                p.secondary_hover,
                1,
            );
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

        // Title & body message
        let text_left = badge_rc.right + sc(16, s);
        let title_rc = RECT {
            left: text_left,
            top: sc(24, s),
            right: d.rect_close.left - sc(6, s),
            bottom: sc(48, s),
        };
        draw_label(
            mem_dc,
            &d.title,
            &title_rc,
            d.font_title,
            p.fg,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let msg_rc = RECT {
            left: text_left,
            top: sc(48, s),
            right: w - pad,
            bottom: sc(74, s),
        };
        draw_label(
            mem_dc,
            &d.message,
            &msg_rc,
            d.font_small,
            p.muted,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // Secondary button (if present)
        if let Some(sec_lbl) = d.secondary_label.as_deref() {
            let fill = if d.hover == HoverTarget::Secondary {
                p.secondary_hover
            } else {
                p.secondary_bg
            };
            draw_round_box(
                mem_dc,
                &d.rect_secondary,
                sc(8, s),
                fill,
                p.secondary_border,
                1,
            );
            draw_label(
                mem_dc,
                sec_lbl,
                &d.rect_secondary,
                d.font_body,
                p.fg,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // Primary monochrome pill button
        let prim_fill = if d.hover == HoverTarget::Primary {
            p.primary_hover
        } else {
            p.primary_bg
        };
        draw_round_box(mem_dc, &d.rect_primary, sc(8, s), prim_fill, prim_fill, 1);
        draw_label(
            mem_dc,
            &d.primary_label,
            &d.rect_primary,
            d.font_body,
            p.primary_fg,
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
        } else if pt_in_rect(&d.rect_primary, x, y) {
            HoverTarget::Primary
        } else if d.secondary_label.is_some() && pt_in_rect(&d.rect_secondary, x, y) {
            HoverTarget::Secondary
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
                    HoverTarget::Primary => {
                        DLG.with(|cell| {
                            if let Some(d) = cell.borrow_mut().as_mut() {
                                d.accepted = true;
                            }
                        });
                        DestroyWindow(hwnd);
                    }
                    HoverTarget::Secondary | HoverTarget::Close => {
                        DestroyWindow(hwnd);
                    }
                    HoverTarget::None => {}
                }
            }
            0
        }
        WM_CLOSE => {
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
