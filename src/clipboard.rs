use crate::replace::ReplaceOutcome;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{CopyEnhMetaFileW, DeleteEnhMetaFile, DeleteObject, HENHMETAFILE, HGDIOBJ};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{CopyImage, IMAGE_BITMAP, IMAGE_FLAGS};

const CF_UNICODETEXT: u32 = 13; const CF_BITMAP: u32 = 2; const CF_METAFILEPICT: u32 = 3; const CF_PALETTE: u32 = 9; const CF_ENHMETAFILE: u32 = 14; const MAX_CHARS: usize = 5000;

#[derive(Debug, Clone, PartialEq)]
pub struct Captured { pub text: String, pub fresh: bool, pub exact: bool, pub raw: String }

enum SavedData { Global(Vec<u8>), Bitmap(HANDLE), EnhMeta(HENHMETAFILE) }
struct SavedFormat { format: u32, data: SavedData }
pub struct ClipboardSnapshot { available: bool, formats: Vec<SavedFormat> }

fn open_clipboard() -> bool {
    for _ in 0..12 {
        if unsafe { OpenClipboard(HWND::default()) }.is_ok() { return true; }
        thread::sleep(Duration::from_millis(15));
    }
    false
}
impl ClipboardSnapshot {
    pub fn capture() -> Self {
        unsafe {
            if !open_clipboard() { return Self { available: false, formats: Vec::new() }; }
            let mut formats = Vec::new();
            let mut format = 0u32;
            loop {
                format = EnumClipboardFormats(format);
                if format == 0 { break; }
                let Ok(handle) = GetClipboardData(format) else { continue };
                if handle.0.is_null() { continue; }
                match format {
                    CF_BITMAP => if let Ok(copy) = CopyImage(handle, IMAGE_BITMAP, 0, 0, IMAGE_FLAGS(0)) {
                        if !copy.0.is_null() { formats.push(SavedFormat { format, data: SavedData::Bitmap(copy) }); }
                    },
                    CF_ENHMETAFILE => {
                        let copy = CopyEnhMetaFileW(HENHMETAFILE(handle.0), windows::core::PCWSTR::null());
                        if !copy.0.is_null() { formats.push(SavedFormat { format, data: SavedData::EnhMeta(copy) }); }
                    }
                    CF_METAFILEPICT | CF_PALETTE => {}
                    _ => {
                        let global = HGLOBAL(handle.0);
                        let size = GlobalSize(global);
                        let ptr = if size == 0 { std::ptr::null_mut() } else { GlobalLock(global) };
                        if ptr.is_null() { continue; }
                        let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
                        let _ = GlobalUnlock(global);
                        formats.push(SavedFormat { format, data: SavedData::Global(bytes) });
                    }
                }
            }
            let _ = CloseClipboard();
            Self { available: true, formats }
        }
    }
    pub fn restore_if_unchanged(mut self, expected_seq: u32) -> bool {
        unsafe {
            if !self.available || GetClipboardSequenceNumber() != expected_seq || !open_clipboard() { return false; }
            if EmptyClipboard().is_err() { let _ = CloseClipboard(); return false; }
            for saved in std::mem::take(&mut self.formats) {
                match saved.data {
                    SavedData::Global(bytes) => {
                        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) {
                            let ptr = GlobalLock(hmem);
                            if !ptr.is_null() {
                                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
                                let _ = GlobalUnlock(hmem);
                                if SetClipboardData(saved.format, HANDLE(hmem.0)).is_err() { let _ = GlobalFree(hmem); }
                            } else { let _ = GlobalFree(hmem); }
                        }
                    }
                    SavedData::Bitmap(handle) => if SetClipboardData(saved.format, handle).is_err() { let _ = DeleteObject(HGDIOBJ(handle.0)); },
                    SavedData::EnhMeta(handle) => if SetClipboardData(saved.format, HANDLE(handle.0)).is_err() { let _ = DeleteEnhMetaFile(handle); },
                }
            }
            let _ = CloseClipboard();
            true
        }
    }
}
impl Drop for ClipboardSnapshot {
    fn drop(&mut self) {
        for saved in self.formats.drain(..) {
            unsafe {
                match saved.data {
                    SavedData::Global(_) => {}
                    SavedData::Bitmap(h) => { let _ = DeleteObject(HGDIOBJ(h.0)); }
                    SavedData::EnhMeta(h) => { let _ = DeleteEnhMetaFile(h); }
                }
            }
        }
    }
}
pub fn read_text() -> Option<String> {
    unsafe {
        if !open_clipboard() { return None; }
        let result = (|| {
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() { return None; }
            let global = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
            let ptr = GlobalLock(global);
            if ptr.is_null() { return None; }
            let wide = ptr as *const u16;
            let mut len = 0usize;
            while *wide.add(len) != 0 && len < 1024 * 1024 { len += 1; }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(wide, len));
            let _ = GlobalUnlock(global);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}
pub fn write_text(text: &str) -> bool {
    unsafe {
        if !open_clipboard() { return false; }
        let mut written = false;
        if EmptyClipboard().is_ok() {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
                let ptr = GlobalLock(hmem);
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
                    let _ = GlobalUnlock(hmem);
                    if SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)).is_ok() { written = true; } else { let _ = GlobalFree(hmem); }
                } else { let _ = GlobalFree(hmem); }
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
        Anonymous: INPUT_0 { ki: KEYBDINPUT {
            wVk: VIRTUAL_KEY(vk), wScan: scan,
            dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
            time: 0, dwExtraInfo: 0,
        } },
    }
}
fn send_inputs(inputs: &[INPUT]) -> u32 { unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) } }
fn release_modifiers() {
    let inputs: Vec<INPUT> = [0xA2u16, 0xA3, 0xA4, 0xA5, 0xA0, 0xA1, 0x5B, 0x5C].iter().map(|&vk| key_input(vk, true)).collect();
    send_inputs(&inputs);
    thread::sleep(Duration::from_millis(30));
}
fn send_chord(vk: u16) {
    send_inputs(&[key_input(0xA2, false), key_input(vk, false), key_input(vk, true), key_input(0xA2, true)]);
}
fn send_copy() { send_chord(0x43); }
fn send_paste() -> bool {
    let inputs = [key_input(0xA2, false), key_input(0x56, false), key_input(0x56, true), key_input(0xA2, true)];
    send_inputs(&inputs) == inputs.len() as u32
}
fn clean(text: String) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() { return None; }
    Some(if trimmed.len() <= MAX_CHARS { trimmed.to_string() } else { trimmed.chars().take(MAX_CHARS).collect() })
}
fn clean_capture(raw: String) -> Option<(String, bool, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return None; }
    let exact = raw.chars().count() <= MAX_CHARS;
    let cleaned = if trimmed.chars().count() > MAX_CHARS { trimmed.chars().take(MAX_CHARS).collect() } else { trimmed.to_string() };
    Some((cleaned, exact, raw))
}
fn copy_wait(seq_before: u32) -> Option<(String, u32)> {
    for _ in 0..2 {
        release_modifiers();
        send_copy();
        let deadline = Instant::now() + Duration::from_millis(220);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            if unsafe { GetClipboardSequenceNumber() } != seq_before {
                thread::sleep(Duration::from_millis(30));
                let seq_after = unsafe { GetClipboardSequenceNumber() };
                if let Some(text) = read_text() {
                    if !text.trim().is_empty() { return Some((text, seq_after)); }
                }
            }
        }
    }
    None
}
pub fn capture_selection() -> Option<Captured> {
    let snapshot = ClipboardSnapshot::capture();
    let seq_before = unsafe { GetClipboardSequenceNumber() };
    if let Some((raw, seq_after)) = copy_wait(seq_before) {
        snapshot.restore_if_unchanged(seq_after);
        let (text, exact, raw) = clean_capture(raw)?;
        return Some(Captured { text, fresh: true, exact, raw });
    }
    let seq = unsafe { GetClipboardSequenceNumber() };
    snapshot.restore_if_unchanged(seq);
    read_text().and_then(clean).map(|text| Captured { text, fresh: false, exact: false, raw: String::new() })
}
pub fn replace_selected_text(source: &str, translated: &str) -> ReplaceOutcome {
    let snapshot = ClipboardSnapshot::capture();
    let Some((copied, seq_after_copy)) = copy_wait(unsafe { GetClipboardSequenceNumber() }) else {
        snapshot.restore_if_unchanged(unsafe { GetClipboardSequenceNumber() });
        return ReplaceOutcome::SelectionChanged;
    };
    if copied != source {
        snapshot.restore_if_unchanged(seq_after_copy);
        return ReplaceOutcome::SelectionChanged;
    }
    release_modifiers();
    if !write_text(translated) {
        snapshot.restore_if_unchanged(unsafe { GetClipboardSequenceNumber() });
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
        assert_eq!((text.as_str(), raw.as_str(), exact), ("Hello, world", "Hello, world", true));
        let (text, exact, raw) = clean_capture(" Hello \n".to_string()).unwrap();
        assert_eq!((text.as_str(), raw.as_str(), exact), ("Hello", " Hello \n", true));
        let (text, exact, _) = clean_capture("a".repeat(MAX_CHARS + 1)).unwrap();
        assert_eq!(text.chars().count(), MAX_CHARS);
        assert!(!exact);
    }
}
