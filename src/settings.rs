#![allow(unsafe_op_in_unsafe_fn)]
use crate::{config::{self, Settings}, hotkey, ui};
use std::{cell::RefCell, ffi::c_void};
use windows::{core::PCWSTR, Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM}};
use windows::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, GetSysColorBrush, COLOR_BTNFACE, HFONT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetKeyState, SetFocus}};
use windows::Win32::UI::WindowsAndMessaging::{AdjustWindowRect, BN_CLICKED, BS_DEFPUSHBUTTON, CallWindowProcW, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL, ES_READONLY, GWLP_WNDPROC, GetDlgItem, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, HMENU, IDC_ARROW, IsWindow, LoadCursorW, MessageBoxW, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, ShowWindow, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_KEYDOWN, WM_KEYUP, WM_SETFONT, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WNDCLASS_STYLES, WINDOW_EX_STYLE, WINDOW_STYLE, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_TOPMOST, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, MB_ICONWARNING, MB_OK};

const CLASS_NAME: &str = "FloatTransSettings";
const TITLE: &str = "划词翻译设置";
const ID_EDIT_HOTKEY: i32 = 101; const ID_COMBO_TARGET: i32 = 102; const ID_EDIT_TIMEOUT: i32 = 103;
const ID_EDIT_PROXY: i32 = 104; const ID_EDIT_REPLACE_HOTKEY: i32 = 105; const ID_BTN_SAVE: i32 = 111; const ID_BTN_CANCEL: i32 = 112;

struct SettingsWindow { hwnd: HWND, fonts: [HFONT; 2] }
impl Drop for SettingsWindow {
    fn drop(&mut self) { for f in self.fonts { unsafe { let _ = DeleteObject(f); } } }
}
struct HotkeyCapture { old_proc: isize, hwnd_hotkey: HWND, hwnd_replace: HWND, hotkey: String, replace_hotkey: String }
thread_local! {
    static WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
    static CAPTURE: RefCell<Option<HotkeyCapture>> = const { RefCell::new(None) };
    static COMBO_CODES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
fn px(v: i32, dpi: u32) -> i32 { (v * dpi as i32) / 96 }
fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() }
unsafe fn create_font(height: i32, weight: i32) -> HFONT {
    let face = wide("Microsoft YaHei UI");
    CreateFontW(height, 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, 0, 0, PCWSTR(face.as_ptr()))
}
pub fn open(app_hwnd: HWND) {
    let existing = unsafe { WINDOW.with(|c| c.borrow().as_ref().and_then(|w| IsWindow(w.hwnd).as_bool().then_some(w.hwnd))) };
    if let Some(hwnd) = existing {
        unsafe { let _ = ShowWindow(hwnd, SW_SHOW); let _ = SetForegroundWindow(hwnd); }
        return;
    }
    match unsafe { create_window(app_hwnd, &ui::current_settings()) } {
        Ok(hwnd) => unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            if let Ok(edit) = GetDlgItem(hwnd, ID_EDIT_HOTKEY) { let _ = SetFocus(edit); }
        },
        Err(e) => show_error(app_hwnd, &e),
    }
}
unsafe fn create_control(parent: HWND, class: &str, text: &str, style: u32, exstyle: u32, id: i32, r: (i32, i32, i32, i32), font: HFONT) -> Result<HWND, String> {
    let (cls, txt) = (wide(class), wide(text));
    let instance = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
    let hwnd = CreateWindowExW(WINDOW_EX_STYLE(exstyle), PCWSTR(cls.as_ptr()), PCWSTR(txt.as_ptr()), WINDOW_STYLE(style), r.0, r.1, r.2, r.3, parent, HMENU(id as *mut c_void), instance, None)
        .map_err(|e| format!("无法创建设置控件：{e}"))?;
    SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    Ok(hwnd)
}
unsafe fn add_label_hint(parent: HWND, dpi: u32, y: i32, label: &str, hint: &str, fonts: &[HFONT; 2]) -> Result<(), String> {
    let (pad, w, style) = (px(20, dpi), px(440, dpi), WS_CHILD.0 | WS_VISIBLE.0);
    for (text, yy, h, font) in [(label, y, 18, fonts[0]), (hint, y + px(50, dpi), 16, fonts[1])] {
        create_control(parent, "STATIC", text, style, 0, 0, (pad, yy, w, px(h, dpi)), font)?;
    }
    Ok(())
}
unsafe fn add_field(parent: HWND, dpi: u32, y: i32, label: &str, id: i32, value: &str, hint: &str, fonts: &[HFONT; 2], readonly: bool) -> Result<HWND, String> {
    add_label_hint(parent, dpi, y, label, hint, fonts)?;
    let style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | if readonly { ES_READONLY as u32 } else { 0 };
    create_control(parent, "EDIT", value, style, WS_EX_CLIENTEDGE.0, id, (px(20, dpi), y + px(20, dpi), px(440, dpi), px(26, dpi)), fonts[0])
}
fn target_options(current: &str) -> Vec<(String, String)> {
    let base = [("自动判断", "auto"), ("中文", "zh-CN"), ("English", "en"), ("日本語", "ja"), ("한국어", "ko"), ("Français", "fr"), ("Deutsch", "de"), ("Español", "es"), ("Русский", "ru")];
    let mut options: Vec<(String, String)> = base.iter().map(|(n, c)| (format!("{n} ({c})"), (*c).to_string())).collect();
    if !current.is_empty() && !options.iter().any(|(_, c)| c == current) { options.push((format!("{current} ({current})"), current.to_string())); }
    options
}
unsafe fn add_combo_field(parent: HWND, dpi: u32, y: i32, label: &str, current: &str, hint: &str, fonts: &[HFONT; 2]) -> Result<(), String> {
    add_label_hint(parent, dpi, y, label, hint, fonts)?;
    let options = target_options(current);
    let combo = create_control(parent, "COMBOBOX", "", WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32, 0, ID_COMBO_TARGET, (px(20, dpi), y + px(20, dpi), px(440, dpi), px(210, dpi)), fonts[0])?;
    for (item, _) in &options {
        let text = wide(item);
        SendMessageW(combo, CB_ADDSTRING, WPARAM(0), LPARAM(text.as_ptr() as isize));
    }
    let selected = options.iter().position(|(_, c)| c == current).unwrap_or(0);
    SendMessageW(combo, CB_SETCURSEL, WPARAM(selected), LPARAM(0));
    COMBO_CODES.with(|c| *c.borrow_mut() = options.into_iter().map(|(_, code)| code).collect());
    Ok(())
}
unsafe fn create_window(app_hwnd: HWND, settings: &Settings) -> Result<HWND, String> {
    let instance = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
    let (class, title) = (wide(CLASS_NAME), wide(TITLE));
    let cursor = LoadCursorW(instance, IDC_ARROW).unwrap_or_default();
    let wc = WNDCLASSW {
        style: WNDCLASS_STYLES(0x0002 | 0x0001), lpfnWndProc: Some(settings_wndproc), hInstance: instance, hCursor: cursor,
        hbrBackground: GetSysColorBrush(COLOR_BTNFACE), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default()
    };
    RegisterClassW(&wc);
    let raw_dpi = GetDpiForWindow(app_hwnd);
    let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
    let regular = create_font(-px(12, dpi), 400);
    let small = create_font(-px(11, dpi), 400);
    let fonts = [regular, small];
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    let mut rc = RECT { left: 0, top: 0, right: px(480, dpi), bottom: px(450, dpi) };
    if let Err(e) = AdjustWindowRect(&mut rc, style, false) {
        return Err(cleanup_window_error(fonts, format!("无法计算设置窗口大小：{e}")));
    }
    let (win_w, win_h) = (rc.right - rc.left, rc.bottom - rc.top);
    let x = ((GetSystemMetrics(SM_CXSCREEN) - win_w) / 2).max(0);
    let y = ((GetSystemMetrics(SM_CYSCREEN) - win_h) / 2).max(0);
    let hwnd = match CreateWindowExW(WS_EX_TOPMOST, PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr()), style, x, y, win_w, win_h, app_hwnd, HMENU(0 as *mut c_void), instance, None) {
        Ok(h) => h,
        Err(e) => return Err(cleanup_window_error(fonts, format!("无法创建设置窗口：{e}"))),
    };
    WINDOW.with(|c| *c.borrow_mut() = Some(SettingsWindow { hwnd, fonts }));
    CAPTURE.with(|c| *c.borrow_mut() = Some(HotkeyCapture {
        old_proc: 0, hwnd_hotkey: HWND::default(), hwnd_replace: HWND::default(),
        hotkey: settings.hotkey.clone(), replace_hotkey: settings.replace_hotkey.clone(),
    }));
    let result = (|| -> Result<(), String> {
        let (start_y, row_h) = (px(16, dpi), px(76, dpi));
        let hotkey_edit = add_field(hwnd, dpi, start_y, "快捷键", ID_EDIT_HOTKEY, &settings.hotkey, "点击输入框后直接按下组合键（至少包含 Ctrl、Alt、Shift 或 Win）", &fonts, true)?;
        let replace_edit = add_field(hwnd, dpi, start_y + row_h, "替换快捷键", ID_EDIT_REPLACE_HOTKEY, &settings.replace_hotkey, "翻译结果出现后按此键，把原输入栏选区替换为译文", &fonts, true)?;
        add_combo_field(hwnd, dpi, start_y + row_h * 2, "目标语言", &settings.target_lang, "选择翻译的目标语言，auto 按原文自动切换中英文方向", &fonts)?;
        add_field(hwnd, dpi, start_y + row_h * 3, "超时时间（毫秒）", ID_EDIT_TIMEOUT, &settings.timeout_ms.to_string(), "一次翻译请求的超时时间，例如 8000", &fonts, false)?;
        add_field(hwnd, dpi, start_y + row_h * 4, "代理端口", ID_EDIT_PROXY, &settings.proxy, "只填端口如 8000 等同 127.0.0.1:8000，也可填 host:port，留空用系统代理", &fonts, false)?;
        let old_proc = SetWindowLongPtrW(hotkey_edit, GWLP_WNDPROC, hotkey_edit_proc as *const () as isize);
        SetWindowLongPtrW(replace_edit, GWLP_WNDPROC, hotkey_edit_proc as *const () as isize);
        CAPTURE.with(|c| if let Some(s) = c.borrow_mut().as_mut() { s.old_proc = old_proc; s.hwnd_hotkey = hotkey_edit; s.hwnd_replace = replace_edit; });
        let btn = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0;
        create_control(hwnd, "BUTTON", "保存", btn | BS_DEFPUSHBUTTON as u32, 0, ID_BTN_SAVE, (px(282, dpi), px(402, dpi), px(84, dpi), px(30, dpi)), fonts[0])?;
        create_control(hwnd, "BUTTON", "取消", btn, 0, ID_BTN_CANCEL, (px(376, dpi), px(402, dpi), px(84, dpi), px(30, dpi)), fonts[0])?;
        Ok(())
    })();
    if let Err(e) = result { let _ = DestroyWindow(hwnd); return Err(e); }
    Ok(hwnd)
}
unsafe fn cleanup_window_error(fonts: [HFONT; 2], msg: String) -> String {
    for f in fonts { let _ = DeleteObject(f); }
    msg
}
unsafe fn get_text(hwnd: HWND, id: i32) -> String {
    let Ok(child) = GetDlgItem(hwnd, id) else { return String::new(); };
    let len = GetWindowTextLengthW(child);
    let mut buf = vec![0u16; (len + 1) as usize];
    let count = GetWindowTextW(child, &mut buf);
    String::from_utf16_lossy(&buf[..count as usize])
}
fn show_error(hwnd: HWND, message: &str) {
    let (text, title) = (wide(message), wide(TITLE));
    unsafe { MessageBoxW(hwnd, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONWARNING); }
}
fn is_modifier_vk(vk: u32) -> bool { matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5) }
unsafe fn modifier_state() -> (bool, bool, bool, bool) {
    let down = |vk: i32| (GetKeyState(vk) as u16 & 0x8000) != 0;
    (down(0x11) || down(0xA2) || down(0xA3), down(0x12) || down(0xA4) || down(0xA5), down(0x10) || down(0xA0) || down(0xA1), down(0x5B) || down(0x5C))
}
fn build_spec(ctrl: bool, alt: bool, shift: bool, win: bool, key: &str) -> String {
    let mut parts = Vec::new();
    for (on, name) in [(ctrl, "ctrl"), (alt, "alt"), (shift, "shift"), (win, "win")] { if on { parts.push(name); } }
    parts.push(key);
    parts.join("+")
}
unsafe fn call_old_proc(old: isize, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if old == 0 { return DefWindowProcW(hwnd, msg, wp, lp); }
    let proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT = std::mem::transmute(old);
    CallWindowProcW(Some(proc), hwnd, msg, wp, lp)
}
unsafe extern "system" fn hotkey_edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = CAPTURE.with(|c| c.borrow().as_ref().map(|s| s.old_proc).unwrap_or(0));
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = (wp.0 & 0xFFFF) as u32;
            if is_modifier_vk(vk) { return LRESULT(0); }
            if vk == 0x09 || vk == 0x1B { return call_old_proc(old, hwnd, msg, wp, lp); }
            let (ctrl, alt, shift, win) = modifier_state();
            if !(ctrl || alt || shift || win) { return LRESULT(0); }
            if let Some(key) = hotkey::key_name(vk) {
                let spec = build_spec(ctrl, alt, shift, win, key);
                let text = wide(&spec);
                let _ = SetWindowTextW(hwnd, PCWSTR(text.as_ptr()));
                CAPTURE.with(|c| if let Some(s) = c.borrow_mut().as_mut() {
                    if s.hwnd_replace.0 == hwnd.0 { s.replace_hotkey = spec; } else { s.hotkey = spec; }
                });
            }
            LRESULT(0)
        }
        WM_CHAR | WM_SYSCHAR | WM_KEYUP | WM_SYSKEYUP => LRESULT(0),
        _ => call_old_proc(old, hwnd, msg, wp, lp),
    }
}
unsafe fn handle_save(hwnd: HWND) {
    let (hotkey, replace_hotkey) = CAPTURE.with(|c| c.borrow().as_ref().map(|s| (s.hotkey.trim().to_ascii_lowercase(), s.replace_hotkey.trim().to_ascii_lowercase())).unwrap_or_default());
    if let Err(e) = hotkey::parse_hotkey(&hotkey) { return show_error(hwnd, &e); }
    if let Err(e) = hotkey::validate_distinct(&hotkey, &replace_hotkey) { return show_error(hwnd, &e); }
    let target_lang = match GetDlgItem(hwnd, ID_COMBO_TARGET) {
        Ok(combo) => {
            let selected = SendMessageW(combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
            let code = if selected >= 0 { COMBO_CODES.with(|c| c.borrow().get(selected as usize).cloned()) } else { None };
            match code {
                Some(v) => match config::validate_target_lang(&v) { Ok(v) => v, Err(e) => return show_error(hwnd, &e) },
                None => return show_error(hwnd, "请选择目标语言"),
            }
        }
        Err(_) => return show_error(hwnd, "请选择目标语言"),
    };
    let timeout_ms = match config::parse_timeout_ms(&get_text(hwnd, ID_EDIT_TIMEOUT)) { Ok(v) => v, Err(e) => return show_error(hwnd, &e) };
    let proxy = match config::normalize_proxy_input(&get_text(hwnd, ID_EDIT_PROXY)) { Ok(v) => v, Err(e) => return show_error(hwnd, &e) };
    match ui::apply_settings(Settings { hotkey, replace_hotkey, target_lang, timeout_ms, proxy }) {
        Ok(()) => { let _ = DestroyWindow(hwnd); }
        Err(e) => show_error(hwnd, &e),
    }
}
unsafe extern "system" fn settings_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let w = wp.0 as u32;
            let code = (w >> 16) & 0xFFFF;
            if code == BN_CLICKED {
                let id = w & 0xFFFF;
                if id == ID_BTN_SAVE as u32 { handle_save(hwnd); }
                else if id == ID_BTN_CANCEL as u32 { let _ = DestroyWindow(hwnd); }
            }
            LRESULT(0)
        }
        WM_CLOSE => { let _ = DestroyWindow(hwnd); LRESULT(0) }
        WM_DESTROY => {
            WINDOW.with(|c| { c.borrow_mut().take(); });
            CAPTURE.with(|c| { c.borrow_mut().take(); });
            COMBO_CODES.with(|c| c.borrow_mut().clear());
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
