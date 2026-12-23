#![allow(unsafe_op_in_unsafe_fn)]
use std::{ffi::c_void, mem::size_of};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

const fn rgb(r: u32, g: u32, b: u32) -> u32 { r | (g << 8) | (b << 16) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub bg: u32,
    pub surface: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub source: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_pressed: u32,
    pub on_accent: u32,
    pub accent_text: u32,
    pub accent_soft: u32,
    pub accent_soft_hover: u32,
    pub hover: u32,
    pub error: u32,
}

pub const LIGHT: Theme = Theme {
    dark: false,
    bg: rgb(0xFF, 0xFF, 0xFF),
    surface: rgb(0xF4, 0xF6, 0xF8),
    border: rgb(0xDD, 0xE2, 0xE8),
    text: rgb(0x1F, 0x23, 0x28),
    muted: rgb(0x6B, 0x74, 0x80),
    source: rgb(0x4B, 0x55, 0x63),
    accent: rgb(0x25, 0x63, 0xEB),
    accent_hover: rgb(0x1D, 0x4E, 0xD8),
    accent_pressed: rgb(0x1A, 0x43, 0xB8),
    on_accent: rgb(0xFF, 0xFF, 0xFF),
    accent_text: rgb(0x25, 0x63, 0xEB),
    accent_soft: rgb(0xEA, 0xF1, 0xFF),
    accent_soft_hover: rgb(0xD9, 0xE6, 0xFF),
    hover: rgb(0xF1, 0xF3, 0xF5),
    error: rgb(0xC6, 0x28, 0x28),
};

pub const DARK: Theme = Theme {
    dark: true,
    bg: rgb(0x20, 0x21, 0x24),
    surface: rgb(0x2B, 0x2D, 0x31),
    border: rgb(0x3C, 0x40, 0x45),
    text: rgb(0xE8, 0xEA, 0xED),
    muted: rgb(0x9A, 0xA0, 0xA6),
    source: rgb(0xB4, 0xBC, 0xC6),
    accent: rgb(0x3B, 0x82, 0xF6),
    accent_hover: rgb(0x52, 0x92, 0xF8),
    accent_pressed: rgb(0x2F, 0x6F, 0xD8),
    on_accent: rgb(0xFF, 0xFF, 0xFF),
    accent_text: rgb(0x8A, 0xB4, 0xF8),
    accent_soft: rgb(0x23, 0x33, 0x4D),
    accent_soft_hover: rgb(0x2C, 0x41, 0x62),
    hover: rgb(0x2E, 0x32, 0x38),
    error: rgb(0xF2, 0x8B, 0x82),
};

pub fn system_dark() -> bool {
    if let Ok(v) = std::env::var("FLOAT_TRANS_THEME") {
        match v.to_ascii_lowercase().as_str() {
            "dark" => return true,
            "light" => return false,
            _ => {}
        }
    }
    unsafe {
        let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0".encode_utf16().collect();
        let name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
        let mut value: u32 = 1;
        let mut size = size_of::<u32>() as u32;
        let status = RegGetValueW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut value as *mut u32 as *mut c_void), Some(&mut size));
        status.0 == 0 && value == 0
    }
}

pub fn current() -> Theme { if system_dark() { DARK } else { LIGHT } }

pub unsafe fn is_theme_change(lparam: LPARAM) -> bool {
    if lparam.0 == 0 { return false; }
    let p = lparam.0 as *const u16;
    let mut buf = Vec::new();
    for i in 0..64 { let c = *p.add(i); if c == 0 { break; } buf.push(c); }
    String::from_utf16_lossy(&buf) == "ImmersiveColorSet"
}

pub unsafe fn set_titlebar_dark(hwnd: HWND, dark: bool) {
    let value: i32 = if dark { 1 } else { 0 };
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &value as *const i32 as *const c_void, size_of::<i32>() as u32);
}

pub unsafe fn prefer_round_corners(hwnd: HWND) -> bool {
    let pref = DWMWCP_ROUND;
    DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const c_void, size_of::<i32>() as u32).is_ok()
}

pub unsafe fn set_border_color(hwnd: HWND, color: u32) {
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &color as *const u32 as *const c_void, size_of::<u32>() as u32);
}

pub unsafe fn decorate_popup(hwnd: HWND, theme: &Theme) -> bool {
    if prefer_round_corners(hwnd) {
        set_border_color(hwnd, theme.border);
        true
    } else {
        false
    }
}

unsafe fn uxtheme_proc(ordinal: u16) -> Option<usize> {
    let name: Vec<u16> = "uxtheme.dll\0".encode_utf16().collect();
    let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR(name.as_ptr())).ok()?;
    let proc = windows::Win32::System::LibraryLoader::GetProcAddress(module, windows::core::PCSTR(ordinal as usize as *const u8))?;
    Some(proc as usize)
}

/// Undocumented uxtheme ordinals 133/135/136: lets classic controls (combo boxes, scroll bars, menus)
/// render dark when the app opts in. Silently does nothing on builds that lack them.
pub unsafe fn set_preferred_app_mode(dark: bool) {
    let Some(addr) = uxtheme_proc(135) else { return; };
    let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(addr);
    set_mode(if dark { 2 } else { 0 });
    if let Some(addr) = uxtheme_proc(136) {
        let flush: unsafe extern "system" fn() = std::mem::transmute(addr);
        flush();
    }
}

pub unsafe fn allow_dark_for_window(hwnd: HWND, dark: bool) {
    let Some(addr) = uxtheme_proc(133) else { return; };
    let allow: unsafe extern "system" fn(HWND, bool) = std::mem::transmute(addr);
    allow(hwnd, dark);
}
