use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_FLAG_SECURE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO,
};

use crate::state::{APP_NAME, APP_VERSION, RELEASES_URL};
use crate::win_util::{open_url, to_wide_null};

const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/J-Ciro/hiddeit/releases/latest";

static CHECK_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

pub fn check_for_updates_async(hwnd: HWND) {
    spawn_update_check(hwnd, false);
}

/// Checks silently on startup: only notifies the user if a newer release is found.
pub fn check_for_updates_silent(hwnd: HWND) {
    spawn_update_check(hwnd, true);
}

fn spawn_update_check(hwnd: HWND, silent: bool) {
    if CHECK_IN_PROGRESS.swap(true, Ordering::AcqRel) {
        return;
    }
    let hwnd_addr = hwnd as usize;
    let _ = thread::Builder::new()
        .name("update-checker".to_string())
        .spawn(move || {
            let result = fetch_latest_tag();
            CHECK_IN_PROGRESS.store(false, Ordering::Release);
            let owner = hwnd_addr as HWND;
            show_update_result(owner, result, silent);
        });
}

fn show_update_result(owner: HWND, result: Option<String>, silent: bool) {
    let title = to_wide_null(APP_NAME);
    match result {
        Some(tag) => {
            if is_newer_version(&tag, APP_VERSION) {
                let text = format!(
                    "{APP_NAME} {tag} is available (current: v{APP_VERSION}).\n\nOpen the releases page?"
                );
                let wide_text = to_wide_null(&text);
                let answer = unsafe {
                    MessageBoxW(
                        owner,
                        wide_text.as_ptr(),
                        title.as_ptr(),
                        MB_YESNO | MB_ICONINFORMATION,
                    )
                };
                if answer == IDYES {
                    open_url(RELEASES_URL);
                }
            } else if !silent {
                let text = format!("{APP_NAME} v{APP_VERSION} is up to date.");
                let wide_text = to_wide_null(&text);
                unsafe {
                    MessageBoxW(
                        owner,
                        wide_text.as_ptr(),
                        title.as_ptr(),
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
            }
        }
        None if !silent => {
            let wide_text = to_wide_null("Could not check for updates. Please try again later.");
            unsafe {
                MessageBoxW(
                    owner,
                    wide_text.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        None => {}
    }
}

fn fetch_latest_tag() -> Option<String> {
    let user_agent = to_wide_null(&format!("{APP_NAME}/{APP_VERSION}"));
    let host = to_wide_null(API_HOST);
    let verb = to_wide_null("GET");
    let path = to_wide_null(API_PATH);

    unsafe {
        let session = WinHttpOpen(
            user_agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return None;
        }

        let conn = WinHttpConnect(session, host.as_ptr(), 443, 0);
        if conn.is_null() {
            WinHttpCloseHandle(session);
            return None;
        }

        let req = WinHttpOpenRequest(
            conn,
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            WinHttpCloseHandle(conn);
            WinHttpCloseHandle(session);
            return None;
        }

        let sent = WinHttpSendRequest(req, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0);
        let received = if sent != 0 {
            WinHttpReceiveResponse(req, std::ptr::null_mut())
        } else {
            0
        };

        let mut body = Vec::with_capacity(4096);
        if received != 0 {
            let mut buf = [0u8; 2048];
            loop {
                let mut read: u32 = 0;
                if WinHttpReadData(req, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read) == 0
                    || read == 0
                {
                    break;
                }
                body.extend_from_slice(&buf[..read as usize]);
                // Cap response read so we never waste memory on unexpected payloads.
                if body.len() >= 128 * 1024 {
                    break;
                }
            }
        }

        WinHttpCloseHandle(req);
        WinHttpCloseHandle(conn);
        WinHttpCloseHandle(session);

        let text = String::from_utf8_lossy(&body);
        extract_tag_name(&text).map(str::to_string)
    }
}

pub fn extract_tag_name(json: &str) -> Option<&str> {
    let key = "\"tag_name\"";
    let idx = json.find(key)?;
    let after_key = &json[idx + key.len()..];
    let after_colon = after_key.trim_start().strip_prefix(':')?;
    let after_quote = after_colon.trim_start().strip_prefix('"')?;
    let end = after_quote.find('"')?;
    let tag = after_quote[..end].trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag)
    }
}

pub fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_tag_name() {
        let sample = r#"{"url":"https://api.github.com/...", "tag_name": "v1.2.3", "draft":false}"#;
        assert_eq!(extract_tag_name(sample), Some("v1.2.3"));
        assert_eq!(extract_tag_name(r#"{"name":"no tag"}"#), None);
    }

    #[test]
    fn compares_semver_versions() {
        assert!(is_newer_version("v1.0.1", "1.0.0"));
        assert!(is_newer_version("v1.1.0", "1.0.9"));
        assert!(is_newer_version("2.0.0", "v1.9.9"));
        assert!(!is_newer_version("v1.0.0", "1.0.0"));
        assert!(!is_newer_version("v0.9.5", "1.0.0"));
    }
}
