use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
};
pub const HOTKEY_ID: i32 = 1;
pub const REPLACE_HOTKEY_ID: i32 = 2;

fn parse_key(p: &str) -> Option<u32> {
    if p.eq_ignore_ascii_case("space") { return Some(0x20); }
    let b = p.as_bytes();
    if b.len() == 1 {
        return match b[0] {
            b'0'..=b'9' => Some(b[0] as u32),
            b'a'..=b'z' | b'A'..=b'Z' => Some(b[0].to_ascii_uppercase() as u32),
            _ => None,
        };
    }
    if b[0] == b'f' || b[0] == b'F' {
        if let Ok(n) = p[1..].parse::<u32>() {
            if (1..=12).contains(&n) { return Some(0x6F + n); }
        }
    }
    None
}
pub fn parse_hotkey(spec: &str) -> Result<(u32, u32), String> {
    let (mut mods, mut key, mut parts) = (0u32, None, 0);
    for raw in spec.split('+') {
        let p = raw.trim();
        if p.is_empty() { return Err(format!("快捷键格式无效：{spec}")); }
        parts += 1;
        if p.eq_ignore_ascii_case("ctrl") || p.eq_ignore_ascii_case("control") { mods |= MOD_CONTROL.0; }
        else if p.eq_ignore_ascii_case("alt") { mods |= MOD_ALT.0; }
        else if p.eq_ignore_ascii_case("shift") { mods |= MOD_SHIFT.0; }
        else if p.eq_ignore_ascii_case("win") || p.eq_ignore_ascii_case("windows") { mods |= MOD_WIN.0; }
        else {
            if key.is_some() { return Err(format!("快捷键只能包含一个主键：{spec}")); }
            key = Some(parse_key(p).ok_or_else(|| format!("不支持的按键：{}", p.to_ascii_lowercase()))?);
        }
    }
    let vk = key.ok_or_else(|| format!("快捷键缺少主键：{spec}"))?;
    debug_assert!(parts > 0);
    Ok((mods | MOD_NOREPEAT.0, vk))
}
pub fn key_name(vk: u32) -> Option<&'static str> {
    const NAMES: [&str; 47] = [
        "space", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f", "g", "h", "i",
        "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z", "f1", "f2", "f3",
        "f4", "f5", "f6", "f7", "f8", "f9", "f10",
    ];
    let idx = match vk {
        0x20 => 0,
        0x30..=0x39 => (vk - 0x2F) as usize,
        0x41..=0x5A => (vk - 0x41 + 11) as usize,
        0x70..=0x7B => (vk - 0x70 + 37) as usize,
        _ => return None,
    };
    match vk {
        0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x70..=0x79 => NAMES.get(idx).copied(),
        0x7A => Some("f11"),
        0x7B => Some("f12"),
        _ => None,
    }
}
pub fn validate_distinct(hotkey: &str, replace_hotkey: &str) -> Result<(), String> {
    let (a, ka) = parse_hotkey(hotkey)?;
    let (b, kb) = parse_hotkey(replace_hotkey)?;
    if a & !MOD_NOREPEAT.0 == b & !MOD_NOREPEAT.0 && ka == kb {
        return Err(format!("快捷键冲突：hotkey 与 replace_hotkey 不能使用相同的组合（{hotkey}）"));
    }
    Ok(())
}
pub fn register(id: i32, spec: &str, hwnd: HWND) -> Result<(), String> {
    let (mods, vk) = parse_hotkey(spec)?;
    unsafe { RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(mods), vk) }
        .map_err(|e| format!("注册全局快捷键失败（{spec} 可能已被其他程序占用）：{e}"))
}
pub fn unregister(id: i32, hwnd: HWND) { unsafe { let _ = UnregisterHotKey(hwnd, id); } }
