use windows::Win32::Foundation::HWND;
use windows::core::Error as Win32Error;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};

pub const HOTKEY_ID: i32 = 1;
pub const REPLACE_HOTKEY_ID: i32 = 2;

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
    if part == "space" {
        return Some(0x20);
    }
    for digit in 0..10 {
        if part == &digit.to_string() {
            return Some(0x30 + digit);
        }
    }
    if part.len() == 1 {
        let ch = part.as_bytes()[0];
        if ch.is_ascii_lowercase() {
            return Some(ch.to_ascii_uppercase() as u32);
        }
        return None;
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

/// Name of a virtual-key code accepted by `parse_hotkey`, or None when unsupported.
pub fn key_name(vk: u32) -> Option<&'static str> {
    const LETTERS: [&str; 26] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p",
        "q", "r", "s", "t", "u", "v", "w", "x", "y", "z",
    ];
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    const FKEYS: [&str; 12] = [
        "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
    ];
    match vk {
        0x20 => Some("space"),
        0x30..=0x39 => Some(DIGITS[(vk - 0x30) as usize]),
        0x41..=0x5A => Some(LETTERS[(vk - 0x41) as usize]),
        0x70..=0x7B => Some(FKEYS[(vk - 0x70) as usize]),
        _ => None,
    }
}

/// Validate that two hotkey specs parse and do not resolve to the same combination.
pub fn validate_distinct(hotkey: &str, replace_hotkey: &str) -> Result<(), String> {
    let (mods_a, vk_a) = parse_hotkey(hotkey)?;
    let (mods_b, vk_b) = parse_hotkey(replace_hotkey)?;
    let mods_a = mods_a & !MOD_NOREPEAT.0;
    let mods_b = mods_b & !MOD_NOREPEAT.0;
    if mods_a == mods_b && vk_a == vk_b {
        return Err(format!(
            "快捷键冲突：hotkey 与 replace_hotkey 不能使用相同的组合（{hotkey}）"
        ));
    }
    Ok(())
}

/// Register the hotkey with `id` on the current thread's message queue; returns Err when taken.
pub fn register(id: i32, spec: &str, hwnd: HWND) -> Result<(), String> {
    let (mods, vk) = parse_hotkey(spec)?;
    unsafe {
        RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(mods), vk)
        .map_err(|e: Win32Error| {
            format!("注册全局快捷键失败（{spec} 可能已被其他程序占用）：{e}")
        })
    }
}

/// Unregister the hotkey with `id`.
pub fn unregister(id: i32, hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, id);
    }
}
