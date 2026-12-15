use windows::Win32::Foundation::HWND;
use windows::core::Error as Win32Error;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};

pub const HOTKEY_ID: i32 = 1;

/// Parse a hotkey spec like "ctrl+alt+t", "shift+f2", "win+space".
/// Returns (modifiers including MOD_NOREPEAT, virtual-key code).
pub fn parse_hotkey(spec: &str) -> Result<(u32, u32), String> {
    let mut mods: u32 = 0;
    let mut key: Option<u32> = None;
    let mut parts = 0;
    for raw in spec.split('+') {
        let part = raw.trim().to_ascii_lowercase();
        if part.is_empty() {
            return Err(format!("快捷键格式无效：{spec}"));
        }
        parts += 1;
        match part.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL.0,
            "alt" => mods |= MOD_ALT.0,
            "shift" => mods |= MOD_SHIFT.0,
            "win" | "windows" => mods |= MOD_WIN.0,
            _ => {
                if key.is_some() {
                    return Err(format!("快捷键只能包含一个主键：{spec}"));
                }
                key = Some(parse_key(&part).ok_or_else(|| format!("不支持的按键：{part}"))?);
            }
        }
    }
    let vk = key.ok_or_else(|| format!("快捷键缺少主键：{spec}"))?;
    if parts == 0 {
        return Err("快捷键不能为空".to_string());
    }
    Ok((mods | MOD_NOREPEAT.0, vk))
}

fn parse_key(part: &str) -> Option<u32> {
    if part.len() == 1 {
        let ch = part.as_bytes()[0];
        if ch.is_ascii_lowercase() {
            return Some(ch.to_ascii_uppercase() as u32);
        }
        if ch.is_ascii_digit() {
            return Some(ch as u32);
        }
        return None;
    }
    if part == "space" {
        return Some(0x20);
    }
    if let Some(rest) = part.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Some(0x70 + n - 1);
            }
        }
    }
    None
}

/// Register the hotkey on the current thread's message queue; returns Err when taken.
pub fn register(spec: &str, hwnd: HWND) -> Result<(), String> {
    let (mods, vk) = parse_hotkey(spec)?;
    unsafe {
        RegisterHotKey(hwnd, HOTKEY_ID, HOT_KEY_MODIFIERS(mods), vk)
        .map_err(|e: Win32Error| {
            format!("注册全局快捷键失败（{spec} 可能已被其他程序占用）：{e}")
        })
    }
}

/// Unregister the hotkey.
pub fn unregister(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
    }
}
