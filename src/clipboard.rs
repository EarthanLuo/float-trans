use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, MapVirtualKeyW, MAPVK_VK_TO_VSC,
};

const CF_UNICODETEXT: u32 = 13;
const MAX_CHARS: usize = 5000;

#[derive(Debug, Clone, PartialEq)]
pub struct Captured {
    pub text: String,
    /// True when Ctrl+C produced a fresh copy; false when we fell back to the existing clipboard.
    pub fresh: bool,
}

unsafe fn open_clipboard() -> bool {
    for _ in 0..12 {
        if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
            return true;
        }
        thread::sleep(Duration::from_millis(15));
    }
    false
}

/// Read CF_UNICODETEXT from the Windows clipboard, if any.
pub fn read_text() -> Option<String> {
    unsafe {
        if !open_clipboard() {
            return None;
        }
        let result = (|| -> Option<String> {
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
                return None;
            }
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let global = HGLOBAL(handle.0);
            let ptr = GlobalLock(global);
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            let wide = ptr as *const u16;
            while *wide.add(len) != 0 && len < 1024 * 1024 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(wide, len));
            let _ = GlobalUnlock(global);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Replace the Windows clipboard text with `text`.
pub fn write_text(text: &str) {
    unsafe {
        if !open_clipboard() {
            return;
        }
        if EmptyClipboard().is_ok() {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
                let ptr = GlobalLock(hmem);
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
                    let _ = GlobalUnlock(hmem);
                    if SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)).is_err() {
                        let _ = GlobalFree(hmem);
                    }
                } else {
                    let _ = GlobalFree(hmem);
                }
            }
        }
        let _ = CloseClipboard();
    }
}

fn key_input(vk: u16, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16 };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn release_modifiers() {
    const KEYS: [u16; 8] = [
        0xA2, // LControl
        0xA3, // RControl
        0xA4, // LMenu
        0xA5, // RMenu
        0xA0, // LShift
        0xA1, // RShift
        0x5B, // LWin
        0x5C, // RWin
    ];
    let inputs: Vec<INPUT> = KEYS.iter().map(|&vk| key_input(vk, true)).collect();
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(30));
}

fn send_copy() {
    let inputs = [
        key_input(0xA2, false), // Left Ctrl down
        key_input(0x43, false), // C down
        key_input(0x43, true),  // C up
        key_input(0xA2, true),  // Left Ctrl up
    ];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn clean(text: String) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(MAX_CHARS).collect())
}

/// Send Ctrl+C to the foreground app and wait for the clipboard to change.
/// Preserves the previous text clipboard when the copy produced new text.
/// Falls back to the existing clipboard text when nothing new was copied.
pub fn capture_selection() -> Option<Captured> {
    let previous = read_text();
    let seq_before = unsafe { GetClipboardSequenceNumber() };
    let mut fresh_text: Option<String> = None;

    for attempt in 0..2 {
        release_modifiers();
        send_copy();
        let wait_ms = if attempt == 0 { 220 } else { 220 };
        let deadline = Instant::now() + Duration::from_millis(wait_ms);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            let seq = unsafe { GetClipboardSequenceNumber() };
            if seq != seq_before {
                thread::sleep(Duration::from_millis(30));
                if let Some(text) = read_text().and_then(clean) {
                    fresh_text = Some(text);
                    break;
                }
            }
        }
        if fresh_text.is_some() {
            break;
        }
    }

    if let Some(text) = fresh_text {
        if let Some(prev) = previous.filter(|p| !p.is_empty()) {
            write_text(&prev);
        }
        return Some(Captured { text, fresh: true });
    }

    read_text().and_then(clean).map(|text| Captured { text, fresh: false })
}
