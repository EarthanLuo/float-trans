use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, HICON, IDI_APPLICATION, IMAGE_FLAGS, LoadIconW, WM_APP,
};

/// Tray callback message id.
pub const WM_TRAY: u32 = WM_APP + 3;
const TRAY_ID: u32 = 1;
const ICON: &[u8] = include_bytes!("../assets/icon.ico");

/// Tray icon lifecycle and menu ids.
pub const MENU_TRANSLATE: u32 = 1;
pub const MENU_QUIT: u32 = 2;
pub const MENU_SETTINGS: u32 = 3;
pub const MENU_CHECK_UPDATE: u32 = 4;
pub const MENU_INSTALL_UPDATE: u32 = 5;

unsafe fn load_icon() -> HICON {
    unsafe {
        if ICON.len() >= 22
            && u16::from_le_bytes([ICON[0], ICON[1]]) == 0
            && u16::from_le_bytes([ICON[2], ICON[3]]) == 1
            && u16::from_le_bytes([ICON[4], ICON[5]]) > 0
        {
            let size = u32::from_le_bytes([ICON[14], ICON[15], ICON[16], ICON[17]]) as usize;
            let offset = u32::from_le_bytes([ICON[18], ICON[19], ICON[20], ICON[21]]) as usize;
            if offset + size <= ICON.len() {
                if let Ok(icon) = CreateIconFromResourceEx(
                    &ICON[offset..offset + size],
                    true,
                    0x0003_0000,
                    32,
                    32,
                    IMAGE_FLAGS(0),
                ) {
                    return icon;
                }
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

pub fn add_icon(hwnd: isize, hotkey: &str) -> Result<(), String> {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(hwnd as *mut core::ffi::c_void),
        uID: TRAY_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: unsafe { load_icon() },
        ..Default::default()
    };
    let tip: Vec<u16> = format!("划词翻译 · {hotkey}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    for (dst, src) in nid.szTip.iter_mut().zip(tip.iter()) {
        *dst = *src;
    }
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
    if ok.as_bool() {
        Ok(())
    } else {
        Err("无法添加系统托盘图标".to_string())
    }
}

pub fn remove_icon(hwnd: isize) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(hwnd as *mut core::ffi::c_void),
        uID: TRAY_ID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

pub fn update_tip(hwnd: isize, hotkey: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(hwnd as *mut core::ffi::c_void),
        uID: TRAY_ID,
        uFlags: NIF_TIP,
        ..Default::default()
    };
    let tip: Vec<u16> = format!("划词翻译 · {hotkey}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    for (dst, src) in nid.szTip.iter_mut().zip(tip.iter()) {
        *dst = *src;
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}
