use crate::replace::ReplaceOutcome;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{
    CopyEnhMetaFileW, DeleteEnhMetaFile, DeleteObject, HENHMETAFILE, HGDIOBJ,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    MapVirtualKeyW, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{CopyImage, IMAGE_BITMAP, IMAGE_FLAGS};

const CF_UNICODETEXT: u32 = 13;
const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_PALETTE: u32 = 9;
const CF_ENHMETAFILE: u32 = 14;
const MAX_CHARS: usize = 5000;

#[derive(Debug, Clone, PartialEq)]
pub struct Captured {
    pub text: String,
    /// True when Ctrl+C produced a fresh copy; false when we fell back to the existing clipboard.
    pub fresh: bool,
    /// True when the raw selection fit MAX_CHARS and was not truncated.
    pub exact: bool,
    /// Raw clipboard text before trimming, used for exact selection verification.
    pub raw: String,
}

enum SavedData {
    Global(Vec<u8>),
    Bitmap(HANDLE),
    EnhMeta(HENHMETAFILE),
}

struct SavedFormat {
    format: u32,
    data: SavedData,
}

/// Full clipboard contents, captured so a replacement flow can restore the user's clipboard.
pub struct ClipboardSnapshot {
    available: bool,
    formats: Vec<SavedFormat>,
}

impl ClipboardSnapshot {
    pub fn capture() -> Self {
        unsafe {
            if !open_clipboard() {
                return Self {
                    available: false,
                    formats: Vec::new(),
                };
            }
            let mut formats = Vec::new();
            let mut format = 0u32;
            loop {
                format = EnumClipboardFormats(format);
                if format == 0 {
                    break;
                }
                let Ok(handle) = GetClipboardData(format) else {
                    continue;
                };
                if handle.0.is_null() {
                    continue;
                }
                match format {
                    CF_BITMAP => {
                        if let Ok(copy) = CopyImage(handle, IMAGE_BITMAP, 0, 0, IMAGE_FLAGS(0)) {
                            if !copy.0.is_null() {
                                formats.push(SavedFormat {
                                    format,
                                    data: SavedData::Bitmap(copy),
                                });
                            }
                        }
                    }
                    CF_ENHMETAFILE => {
                        let copy = CopyEnhMetaFileW(HENHMETAFILE(handle.0), windows::core::PCWSTR::null());
                        if !copy.0.is_null() {
                            formats.push(SavedFormat {
                                format,
                                data: SavedData::EnhMeta(copy),
                            });
                        }
                    }
                    CF_METAFILEPICT | CF_PALETTE => {}
                    _ => {
                        let global = HGLOBAL(handle.0);
                        let size = GlobalSize(global);
                        if size == 0 {
                            continue;
                        }
                        let ptr = GlobalLock(global);
                        if ptr.is_null() {
                            continue;
                        }
                        let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
                        let _ = GlobalUnlock(global);
                        formats.push(SavedFormat {
                            format,
                            data: SavedData::Global(bytes),
                        });
                    }
                }
            }
            let _ = CloseClipboard();
            Self {
                available: true,
                formats,
            }
        }
    }

    /// Restore the snapshot when the clipboard sequence still matches `expected_seq`.
    /// The snapshot is consumed either way so owned GDI copies are released.
    pub fn restore_if_unchanged(mut self, expected_seq: u32) -> bool {
        unsafe {
            if !self.available || GetClipboardSequenceNumber() != expected_seq {
                return false;
            }
            if !open_clipboard() {
                return false;
            }
            if EmptyClipboard().is_err() {
                let _ = CloseClipboard();
                return false;
            }
            for saved in std::mem::take(&mut self.formats) {
                match saved.data {
                    SavedData::Global(bytes) => {
                        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) {
                            let ptr = GlobalLock(hmem);
                            if !ptr.is_null() {
                                std::ptr::copy_nonoverlapping(
                                    bytes.as_ptr(),
                                    ptr as *mut u8,
                                    bytes.len(),
                                );
                                let _ = GlobalUnlock(hmem);
                                if SetClipboardData(saved.format, HANDLE(hmem.0)).is_err() {
                                    let _ = GlobalFree(hmem);
                                }
                            } else {
                                let _ = GlobalFree(hmem);
                            }
                        }
                    }
                    SavedData::Bitmap(handle) => {
                        if SetClipboardData(saved.format, handle).is_err() {
                            let _ = DeleteObject(HGDIOBJ(handle.0));
                        }
                    }
                    SavedData::EnhMeta(handle) => {
                        if SetClipboardData(saved.format, HANDLE(handle.0)).is_err() {
                            let _ = DeleteEnhMetaFile(handle);
                        }
                    }
                }
            }
            let _ = CloseClipboard();
            true
        }
    }

}

impl Drop for ClipboardSnapshot {
    fn drop(&mut self) {
        unsafe {
            for saved in self.formats.drain(..) {
                match saved.data {
                    SavedData::Global(_) => {}
                    SavedData::Bitmap(handle) => {
                        let _ = DeleteObject(HGDIOBJ(handle.0));
                    }
                    SavedData::EnhMeta(handle) => {
                        let _ = DeleteEnhMetaFile(handle);
                    }
                }
            }
        }
    }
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

/// Replace the Windows clipboard text with `text`. Returns false when the clipboard could not be written.
pub fn write_text(text: &str) -> bool {
    unsafe {
        if !open_clipboard() {
            return false;
        }
        let mut written = false;
        if EmptyClipboard().is_ok() {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
                let ptr = GlobalLock(hmem);
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
                    let _ = GlobalUnlock(hmem);
                    if SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)).is_ok() {
                        written = true;
                    } else {
                        let _ = GlobalFree(hmem);
                    }
                } else {
                    let _ = GlobalFree(hmem);
                }
            }
        }
        let _ = CloseClipboard();
        written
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

fn send_chord(vk: u16) {
    let inputs = [
        key_input(0xA2, false), // Left Ctrl down
        key_input(vk, false),   // key down
        key_input(vk, true),    // key up
        key_input(0xA2, true),  // Left Ctrl up
    ];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_copy() {
    send_chord(0x43);
}

fn send_paste() -> bool {
    let inputs = [
        key_input(0xA2, false),
        key_input(0x56, false),
        key_input(0x56, true),
        key_input(0xA2, true),
    ];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

fn clean(text: String) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(MAX_CHARS).collect())
}

fn clean_capture(raw: String) -> Option<(String, bool, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let exact = raw.chars().count() <= MAX_CHARS;
    let count = trimmed.chars().count();
    let cleaned = if count > MAX_CHARS {
        trimmed.chars().take(MAX_CHARS).collect()
    } else {
        trimmed.to_string()
    };
    Some((cleaned, exact, raw))
}

/// Send Ctrl+C and wait for a fresh clipboard change. Returns raw text and its sequence.
fn fresh_copy() -> Option<(String, u32)> {
    let seq_before = unsafe { GetClipboardSequenceNumber() };
    for _ in 0..2 {
        release_modifiers();
        send_copy();
        let deadline = Instant::now() + Duration::from_millis(220);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            let seq = unsafe { GetClipboardSequenceNumber() };
            if seq != seq_before {
                thread::sleep(Duration::from_millis(30));
                let seq_after = unsafe { GetClipboardSequenceNumber() };
                let text = read_text().unwrap_or_default();
                if text.is_empty() {
                    return None;
                }
                return Some((text, seq_after));
            }
        }
    }
    None
}

/// Send Ctrl+C to the foreground app and wait for the clipboard to change.
/// Preserves the previous clipboard (all formats) when the copy produced new text.
/// Falls back to the existing clipboard text when nothing new was copied.
pub fn capture_selection() -> Option<Captured> {
    let snapshot = ClipboardSnapshot::capture();
    let seq_before = unsafe { GetClipboardSequenceNumber() };
    let mut fresh_text: Option<(String, u32)> = None;

    for _ in 0..2 {
        release_modifiers();
        send_copy();
        let deadline = Instant::now() + Duration::from_millis(220);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            let seq = unsafe { GetClipboardSequenceNumber() };
            if seq != seq_before {
                thread::sleep(Duration::from_millis(30));
                let seq_after = unsafe { GetClipboardSequenceNumber() };
                if let Some(text) = read_text() {
                    if !text.trim().is_empty() {
                        fresh_text = Some((text, seq_after));
                        break;
                    }
                }
            }
        }
        if fresh_text.is_some() {
            break;
        }
    }

    if let Some((raw, seq_after)) = fresh_text {
        snapshot.restore_if_unchanged(seq_after);
        let (text, exact, raw) = clean_capture(raw)?;
        return Some(Captured {
            text,
            fresh: true,
            exact,
            raw,
        });
    }

    let current_seq = unsafe { GetClipboardSequenceNumber() };
    snapshot.restore_if_unchanged(current_seq);
    read_text().and_then(clean).map(|text| Captured {
        text,
        fresh: false,
        exact: false,
        raw: String::new(),
    })
}

/// Verify the target still holds `source` as its selection, replace it with `translated`
/// through the clipboard and Ctrl+V, then restore the prior clipboard if it is unchanged.
pub fn replace_selected_text(source: &str, translated: &str) -> ReplaceOutcome {
    let snapshot = ClipboardSnapshot::capture();
    let Some((copied, seq_after_copy)) = fresh_copy() else {
        let current_seq = unsafe { GetClipboardSequenceNumber() };
        snapshot.restore_if_unchanged(current_seq);
        return ReplaceOutcome::SelectionChanged;
    };
    if copied != source {
        snapshot.restore_if_unchanged(seq_after_copy);
        return ReplaceOutcome::SelectionChanged;
    }

    release_modifiers();
    if !write_text(translated) {
        let current_seq = unsafe { GetClipboardSequenceNumber() };
        snapshot.restore_if_unchanged(current_seq);
        return ReplaceOutcome::PasteFailed;
    }
    let seq_after_write = unsafe { GetClipboardSequenceNumber() };
    release_modifiers();
    if !send_paste() {
        snapshot.restore_if_unchanged(seq_after_write);
        return ReplaceOutcome::PasteFailed;
    }
    thread::sleep(Duration::from_millis(220));
    snapshot.restore_if_unchanged(seq_after_write);
    ReplaceOutcome::Replaced
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_requires_within_limit_and_preserves_raw() {
        let (text, exact, raw) = clean_capture("Hello, world".to_string()).unwrap();
        assert_eq!(text, "Hello, world");
        assert_eq!(raw, "Hello, world");
        assert!(exact);

        let (text, exact, raw) = clean_capture(" Hello \n".to_string()).unwrap();
        assert_eq!(text, "Hello");
        assert_eq!(raw, " Hello \n");
        assert!(exact);

        let long = "a".repeat(MAX_CHARS + 1);
        let (text, exact, _) = clean_capture(long).unwrap();
        assert_eq!(text.chars().count(), MAX_CHARS);
        assert!(!exact);
    }
}
