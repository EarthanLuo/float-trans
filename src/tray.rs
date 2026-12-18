use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, HICON, IDI_APPLICATION, IMAGE_FLAGS, LoadIconW, WM_APP};

pub const WM_TRAY: u32 = WM_APP + 3;
const TRAY_ID: u32 = 1;
const ICON: &[u8] = include_bytes!("../assets/icon.ico");
pub const MENU_TRANSLATE: u32 = 1;
pub const MENU_QUIT: u32 = 2;
pub const MENU_SETTINGS: u32 = 3;
pub const MENU_CHECK_UPDATE: u32 = 4;
pub const MENU_INSTALL_UPDATE: u32 = 5;

unsafe fn load_icon() -> HICON {
    let le = |i: usize| u16::from_le_bytes([ICON[i], ICON[i + 1]]);
    let le32 = |i: usize| u32::from_le_bytes([ICON[i], ICON[i + 1], ICON[i + 2], ICON[i + 3]]);
    if ICON.len() >= 6 && le(0) == 0 && le(2) == 1 {
        // Prefer the 32x32 image; fall back to the closest larger, then the closest smaller one.
        let mut best: Option<(u32, usize, usize)> = None;
        for i in 0..le(4) as usize {
            let e = 6 + i * 16;
            if e + 16 > ICON.len() { break; }
            let edge = |b: u8| if b == 0 { 256 } else { b as u32 };
            let edge = edge(ICON[e]).min(edge(ICON[e + 1]));
            let rank = if edge == 32 { 0 } else if edge > 32 { edge } else { 1000 - edge };
            let (size, off) = (le32(e + 8) as usize, le32(e + 12) as usize);
            if off.checked_add(size).is_some_and(|end| end <= ICON.len()) && best.is_none_or(|(r, _, _)| rank < r) {
                best = Some((rank, off, size));
            }
        }
        if let Some((_, off, size)) = best {
            if let Ok(icon) = CreateIconFromResourceEx(&ICON[off..off + size], true, 0x0003_0000, 32, 32, IMAGE_FLAGS(0)) { return icon; }
        }
    }
    LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
}
fn nid(hwnd: isize) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: HWND(hwnd as *mut _), uID: TRAY_ID, ..Default::default() }
}
fn tip(hotkey: &str) -> Vec<u16> { format!("划词翻译 · {hotkey}").encode_utf16().chain(std::iter::once(0)).collect() }
fn set_tip(data: &mut NOTIFYICONDATAW, hotkey: &str) {
    for (dst, src) in data.szTip.iter_mut().zip(tip(hotkey)) { *dst = src; }
}
pub fn add_icon(hwnd: isize, hotkey: &str) -> Result<(), String> {
    let mut data = nid(hwnd);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = unsafe { load_icon() };
    set_tip(&mut data, hotkey);
    if unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() { Ok(()) } else { Err("无法添加系统托盘图标".to_string()) }
}
pub fn remove_icon(hwnd: isize) { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &nid(hwnd)); } }
pub fn update_tip(hwnd: isize, hotkey: &str) {
    let mut data = nid(hwnd);
    data.uFlags = NIF_TIP;
    set_tip(&mut data, hotkey);
    unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &data); }
}
