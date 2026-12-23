#![allow(unsafe_op_in_unsafe_fn)]
use crate::{config::{self, Settings}, hotkey, theme::{self, Theme}, ui};
use std::{cell::RefCell, ffi::c_void, mem::size_of};
use windows::{core::PCWSTR, Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM}};
use windows::Win32::Graphics::Gdi::{BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, GetStockObject, InvalidateRect, MapWindowPoints, Polygon, RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, NULL_BRUSH, NULL_PEN, PAINTSTRUCT, PS_SOLID, TRANSPARENT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{SetWindowTheme, DRAWITEMSTRUCT, ODS_SELECTED, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{AdjustWindowRect, BN_CLICKED, BS_OWNERDRAW, CallWindowProcW, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_KILLFOCUS, CBN_SELCHANGE, CBN_SETFOCUS, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW, DestroyWindow, EN_KILLFOCUS, EN_SETFOCUS, ES_AUTOHSCROLL, ES_READONLY, GetClientRect, GetDlgCtrlID, GetDlgItem, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GWLP_WNDPROC, HMENU, IDC_ARROW, IsWindow, LoadCursorW, MessageBoxW, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, ShowWindow, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_MOUSEMOVE, WM_PAINT, WM_SETFONT, WM_SETTINGCHANGE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WNDCLASS_STYLES, WINDOW_EX_STYLE, WINDOW_STYLE, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, MB_ICONWARNING, MB_OK};

const CLASS_NAME: &str = "FloatTransSettings";
const TITLE: &str = "划词翻译设置";
const ID_EDIT_HOTKEY: i32 = 101; const ID_COMBO_TARGET: i32 = 102; const ID_EDIT_TIMEOUT: i32 = 103;
const ID_EDIT_PROXY: i32 = 104; const ID_EDIT_REPLACE_HOTKEY: i32 = 105; const ID_BTN_SAVE: i32 = 111; const ID_BTN_CANCEL: i32 = 112;
const ID_HINT: i32 = 200;
const FIELD_IDS: [i32; 5] = [ID_EDIT_HOTKEY, ID_EDIT_REPLACE_HOTKEY, ID_COMBO_TARGET, ID_EDIT_TIMEOUT, ID_EDIT_PROXY];
const BUTTON_IDS: [i32; 2] = [ID_BTN_SAVE, ID_BTN_CANCEL];

struct SettingsWindow {
    hwnd: HWND, fonts: [HFONT; 3], theme: Theme, bg_brush: HBRUSH, surface_brush: HBRUSH, dpi: u32, focused: i32,
}
impl SettingsWindow {
    unsafe fn create(hwnd: HWND, fonts: [HFONT; 3], theme: Theme, dpi: u32) -> Self {
        Self { hwnd, fonts, theme, bg_brush: CreateSolidBrush(COLORREF(theme.bg)), surface_brush: CreateSolidBrush(COLORREF(theme.surface)), dpi, focused: 0 }
    }
    unsafe fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        let old = [self.bg_brush, self.surface_brush];
        self.bg_brush = CreateSolidBrush(COLORREF(theme.bg));
        self.surface_brush = CreateSolidBrush(COLORREF(theme.surface));
        for b in old { let _ = DeleteObject(b); }
    }
}
impl Drop for SettingsWindow {
    fn drop(&mut self) {
        for f in self.fonts { unsafe { let _ = DeleteObject(f); } }
        unsafe { let _ = DeleteObject(self.bg_brush); let _ = DeleteObject(self.surface_brush); }
    }
}
struct HotkeyCapture { old_proc: isize, hwnd_hotkey: HWND, hwnd_replace: HWND, hotkey: String, replace_hotkey: String }
struct ButtonSub { hwnd: isize, old: isize, hover: bool }
thread_local! {
    static WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
    static CAPTURE: RefCell<Option<HotkeyCapture>> = const { RefCell::new(None) };
    static COMBO_CODES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    static BUTTONS: RefCell<Vec<ButtonSub>> = const { RefCell::new(Vec::new()) };
    static COMBO_SUB: RefCell<Option<(isize, isize)>> = const { RefCell::new(None) };
}
fn px(v: i32, dpi: u32) -> i32 { (v * dpi as i32) / 96 }
fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() }
fn wtext(text: &str) -> Vec<u16> { text.encode_utf16().collect() }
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
unsafe fn add_label_hint(parent: HWND, dpi: u32, y: i32, label: &str, hint: &str, fonts: &[HFONT; 3]) -> Result<(), String> {
    let (pad, w, style) = (px(20, dpi), px(440, dpi), WS_CHILD.0 | WS_VISIBLE.0);
    create_control(parent, "STATIC", label, style, 0, 0, (pad, y, w, px(18, dpi)), fonts[0])?;
    create_control(parent, "STATIC", hint, style, 0, ID_HINT, (pad, y + px(50, dpi), w, px(16, dpi)), fonts[1])?;
    Ok(())
}
unsafe fn add_field(parent: HWND, dpi: u32, y: i32, label: &str, id: i32, value: &str, hint: &str, fonts: &[HFONT; 3], readonly: bool) -> Result<HWND, String> {
    add_label_hint(parent, dpi, y, label, hint, fonts)?;
    let style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | if readonly { ES_READONLY as u32 } else { 0 };
    let edit = create_control(parent, "EDIT", value, style, 0, id, (px(20, dpi) + 1, y + px(20, dpi) + 1, px(440, dpi) - 2, px(26, dpi) - 2), fonts[0])?;
    let margin = (px(8, dpi) & 0xFFFF) | ((px(8, dpi) & 0xFFFF) << 16);
    SendMessageW(edit, windows::Win32::UI::Controls::EM_SETMARGINS, WPARAM(3), LPARAM(margin as isize));
    Ok(edit)
}
fn target_options(current: &str) -> Vec<(String, String)> {
    let base = [("自动判断", "auto"), ("中文", "zh-CN"), ("English", "en"), ("日本語", "ja"), ("한국어", "ko"), ("Français", "fr"), ("Deutsch", "de"), ("Español", "es"), ("Русский", "ru")];
    let mut options: Vec<(String, String)> = base.iter().map(|(n, c)| (format!("{n} ({c})"), (*c).to_string())).collect();
    if !current.is_empty() && !options.iter().any(|(_, c)| c == current) { options.push((format!("{current} ({current})"), current.to_string())); }
    options
}
unsafe fn add_combo_field(parent: HWND, dpi: u32, y: i32, label: &str, current: &str, hint: &str, fonts: &[HFONT; 3]) -> Result<(), String> {
    add_label_hint(parent, dpi, y, label, hint, fonts)?;
    let options = target_options(current);
    let combo = create_control(parent, "COMBOBOX", "", WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32, 0, ID_COMBO_TARGET, (px(20, dpi) + 1, y + px(20, dpi) + 1, px(440, dpi) - 2, px(210, dpi)), fonts[0])?;
    for (item, _) in &options {
        let text = wide(item);
        SendMessageW(combo, CB_ADDSTRING, WPARAM(0), LPARAM(text.as_ptr() as isize));
    }
    let selected = options.iter().position(|(_, c)| c == current).unwrap_or(0);
    SendMessageW(combo, CB_SETCURSEL, WPARAM(selected), LPARAM(0));
    COMBO_CODES.with(|c| *c.borrow_mut() = options);
    let old = SetWindowLongPtrW(combo, GWLP_WNDPROC, combo_subclass_proc as *const () as isize);
    COMBO_SUB.with(|c| *c.borrow_mut() = Some((combo.0 as isize, old)));
    Ok(())
}
unsafe fn apply_control_theme(hwnd: HWND, dark: bool) {
    for (id, name) in [(ID_EDIT_HOTKEY, "DarkMode_Explorer"), (ID_EDIT_REPLACE_HOTKEY, "DarkMode_Explorer"), (ID_EDIT_TIMEOUT, "DarkMode_Explorer"), (ID_EDIT_PROXY, "DarkMode_Explorer"), (ID_COMBO_TARGET, "DarkMode_CFD")] {
        let Ok(ctl) = GetDlgItem(hwnd, id) else { continue; };
        theme::allow_dark_for_window(ctl, dark);
        if dark {
            let n = wide(name);
            let _ = SetWindowTheme(ctl, PCWSTR(n.as_ptr()), PCWSTR::null());
        } else {
            let _ = SetWindowTheme(ctl, PCWSTR::null(), PCWSTR::null());
        }
    }
}
unsafe fn stroke_round_rect(hdc: HDC, rect: &RECT, radius: i32, color: u32) {
    let pen = CreatePen(PS_SOLID, 1, COLORREF(color));
    let old_pen = SelectObject(hdc, pen);
    let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
    let _ = RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, radius * 2, radius * 2);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(pen);
}
unsafe fn round_rect(hdc: HDC, rect: &RECT, radius: i32, fill: u32, border: u32) {
    let brush = CreateSolidBrush(COLORREF(fill));
    let pen = CreatePen(PS_SOLID, 1, COLORREF(border));
    let old_brush = SelectObject(hdc, brush);
    let old_pen = SelectObject(hdc, pen);
    let _ = RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, radius * 2, radius * 2);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(brush);
    let _ = DeleteObject(pen);
}
unsafe fn apply_theme(hwnd: HWND) {
    let t = theme::current();
    theme::set_preferred_app_mode(t.dark);
    WINDOW.with(|c| if let Some(w) = c.borrow_mut().as_mut() { w.set_theme(t); });
    theme::set_titlebar_dark(hwnd, t.dark);
    theme::prefer_round_corners(hwnd);
    theme::set_border_color(hwnd, t.border);
    apply_control_theme(hwnd, t.dark);
    for id in FIELD_IDS.iter().chain(BUTTON_IDS.iter()) {
        if let Ok(ctl) = GetDlgItem(hwnd, *id) { let _ = InvalidateRect(ctl, None, true); }
    }
    let _ = InvalidateRect(hwnd, None, true);
}
unsafe fn create_window(app_hwnd: HWND, settings: &Settings) -> Result<HWND, String> {
    let instance = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
    let (class, title) = (wide(CLASS_NAME), wide(TITLE));
    let cursor = LoadCursorW(instance, IDC_ARROW).unwrap_or_default();
    let wc = WNDCLASSW {
        style: WNDCLASS_STYLES(0x0002 | 0x0001), lpfnWndProc: Some(settings_wndproc), hInstance: instance, hCursor: cursor,
        hbrBackground: HBRUSH::default(), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default()
    };
    RegisterClassW(&wc);
    let raw_dpi = GetDpiForWindow(app_hwnd);
    let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
    let fonts = [create_font(-px(12, dpi), 400), create_font(-px(11, dpi), 400), create_font(-px(12, dpi), 600)];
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
    let theme = theme::current();
    theme::set_preferred_app_mode(theme.dark);
    WINDOW.with(|c| *c.borrow_mut() = Some(SettingsWindow::create(hwnd, fonts, theme, dpi)));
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
        let btn = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32;
        for (text, id, left) in [("保存", ID_BTN_SAVE, px(282, dpi)), ("取消", ID_BTN_CANCEL, px(376, dpi))] {
            let h = create_control(hwnd, "BUTTON", text, btn, 0, id, (left, px(400, dpi), px(84, dpi), px(32, dpi)), fonts[2])?;
            let old = SetWindowLongPtrW(h, GWLP_WNDPROC, button_subclass_proc as *const () as isize);
            BUTTONS.with(|b| b.borrow_mut().push(ButtonSub { hwnd: h.0 as isize, old, hover: false }));
        }
        Ok(())
    })();
    if let Err(e) = result { let _ = DestroyWindow(hwnd); return Err(e); }
    apply_theme(hwnd);
    ui::set_settings_window_open(true);
    Ok(hwnd)
}
unsafe fn cleanup_window_error(fonts: [HFONT; 3], msg: String) -> String {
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
unsafe extern "system" fn button_subclass_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = BUTTONS.with(|b| b.borrow().iter().find(|s| s.hwnd == hwnd.0 as isize).map(|s| s.old).unwrap_or(0));
    match msg {
        WM_MOUSEMOVE => {
            let changed = BUTTONS.with(|b| {
                let mut v = b.borrow_mut();
                match v.iter_mut().find(|s| s.hwnd == hwnd.0 as isize) {
                    Some(s) if !s.hover => { s.hover = true; true }
                    _ => false,
                }
            });
            if changed { let _ = InvalidateRect(hwnd, None, false); }
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
        }
        WM_MOUSELEAVE => {
            let changed = BUTTONS.with(|b| {
                let mut v = b.borrow_mut();
                match v.iter_mut().find(|s| s.hwnd == hwnd.0 as isize) {
                    Some(s) if s.hover => { s.hover = false; true }
                    _ => false,
                }
            });
            if changed { let _ = InvalidateRect(hwnd, None, false); }
        }
        WM_DESTROY => {
            BUTTONS.with(|b| { b.borrow_mut().retain(|s| s.hwnd != hwnd.0 as isize); });
        }
        _ => {}
    }
    call_old_proc(old, hwnd, msg, wp, lp)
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
            let code = if selected >= 0 { COMBO_CODES.with(|c| c.borrow().get(selected as usize).map(|(_, code)| code.clone())) } else { None };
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
unsafe fn control_colors(msg: u32, ctl: HWND) -> Option<(u32, u32, HBRUSH)> {
    WINDOW.with(|c| {
        let borrow = c.borrow();
        let w = borrow.as_ref()?;
        let t = w.theme;
        let id = GetDlgCtrlID(ctl);
        let is_edit = id == ID_EDIT_HOTKEY || id == ID_EDIT_REPLACE_HOTKEY || id == ID_EDIT_TIMEOUT || id == ID_EDIT_PROXY;
        Some(match msg {
            WM_CTLCOLOREDIT => (t.text, t.surface, w.surface_brush),
            WM_CTLCOLORLISTBOX => (t.text, t.surface, w.surface_brush),
            WM_CTLCOLORSTATIC if is_edit || id == ID_COMBO_TARGET => (t.text, t.surface, w.surface_brush),
            WM_CTLCOLORSTATIC if id == ID_HINT => (t.muted, t.bg, w.bg_brush),
            WM_CTLCOLORSTATIC => (t.text, t.bg, w.bg_brush),
            _ => return None,
        })
    })
}
unsafe fn paint_frames(hwnd: HWND) {
    let info = WINDOW.with(|c| c.borrow().as_ref().map(|w| (w.theme, w.dpi, w.focused)));
    let Some((t, dpi, focused)) = info else { return; };
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    for id in FIELD_IDS {
        let Ok(ctl) = GetDlgItem(hwnd, id) else { continue; };
        let mut rc = RECT::default();
        if GetWindowRect(ctl, &mut rc).is_err() { continue; }
        let mut pts = [POINT { x: rc.left, y: rc.top }, POINT { x: rc.right, y: rc.bottom }];
        MapWindowPoints(HWND::default(), hwnd, &mut pts);
        let r = RECT { left: pts[0].x - 1, top: pts[0].y - 1, right: pts[1].x + 1, bottom: pts[1].y + 1 };
        let color = if focused == id { t.accent } else { t.border };
        stroke_round_rect(hdc, &r, px(6, dpi), color);
    }
    let _ = EndPaint(hwnd, &ps);
}
unsafe fn draw_button(dis: &DRAWITEMSTRUCT) {
    let info = WINDOW.with(|c| c.borrow().as_ref().map(|w| (w.theme, w.fonts[2], w.dpi)));
    let Some((t, font, dpi)) = info else { return; };
    let hover = BUTTONS.with(|b| b.borrow().iter().find(|s| s.hwnd == dis.hwndItem.0 as isize).is_some_and(|s| s.hover));
    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let rc = dis.rcItem;
    let hdc = dis.hDC;
    let bg = CreateSolidBrush(COLORREF(t.bg));
    FillRect(hdc, &rc, bg);
    let _ = DeleteObject(bg);
    let (fill_c, border_c, text_c) = if dis.CtlID as i32 == ID_BTN_SAVE {
        let f = if pressed { t.accent_pressed } else if hover { t.accent_hover } else { t.accent };
        (f, f, t.on_accent)
    } else {
        (if pressed { t.surface } else if hover { t.hover } else { t.surface }, t.border, t.text)
    };
    round_rect(hdc, &rc, px(7, dpi), fill_c, border_c);
    let label = if dis.CtlID as i32 == ID_BTN_SAVE { "保存" } else { "取消" };
    let mut buf = wtext(label);
    let old = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(text_c));
    let mut r = rc;
    DrawTextW(hdc, &mut buf, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, old);
}
unsafe extern "system" fn combo_subclass_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = COMBO_SUB.with(|c| c.borrow().as_ref().filter(|(h, _)| *h == hwnd.0 as isize).map(|(_, old)| *old).unwrap_or(0));
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let info = WINDOW.with(|c| c.borrow().as_ref().map(|w| (w.theme, w.fonts[0], w.dpi)));
            if let Some((t, font, dpi)) = info {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let bg = CreateSolidBrush(COLORREF(t.bg));
                FillRect(hdc, &rc, bg);
                let _ = DeleteObject(bg);
                round_rect(hdc, &rc, px(6, dpi), t.surface, t.border);
                let selected = SendMessageW(hwnd, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0.max(0) as usize;
                let label = COMBO_CODES.with(|c| c.borrow().get(selected).map(|(name, _)| name.clone())).unwrap_or_default();
                let text_rect = RECT { left: rc.left + px(8, dpi), top: rc.top, right: rc.right - px(24, dpi), bottom: rc.bottom };
                draw_text_clipped(hdc, font, t.text, &label, text_rect, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
                let (cx, cy) = (rc.right - px(14, dpi), (rc.top + rc.bottom) / 2);
                let pts = [POINT { x: cx - px(4, dpi), y: cy - px(2, dpi) }, POINT { x: cx + px(4, dpi), y: cy - px(2, dpi) }, POINT { x: cx, y: cy + px(3, dpi) }];
                let brush = CreateSolidBrush(COLORREF(t.muted));
                let old_brush = SelectObject(hdc, brush);
                let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
                let _ = Polygon(hdc, &pts);
                SelectObject(hdc, old_brush);
                SelectObject(hdc, old_pen);
                let _ = DeleteObject(brush);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => call_old_proc(old, hwnd, msg, wp, lp),
    }
}
unsafe fn draw_text_clipped(hdc: HDC, font: HFONT, color: u32, text: &str, rect: RECT, flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT) {
    let old = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(color));
    let mut buf = wtext(text);
    let mut r = rect;
    DrawTextW(hdc, &mut buf, &mut r, flags);
    SelectObject(hdc, old);
}
unsafe fn is_field(id: i32) -> bool { FIELD_IDS.contains(&id) }
unsafe extern "system" fn settings_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let w = wp.0 as u32;
            let code = (w >> 16) & 0xFFFF;
            let id = (w & 0xFFFF) as i32;
            if code == BN_CLICKED {
                if id == ID_BTN_SAVE { handle_save(hwnd); }
                else if id == ID_BTN_CANCEL { let _ = DestroyWindow(hwnd); }
            } else if code == CBN_SELCHANGE {
                if let Ok(combo) = GetDlgItem(hwnd, ID_COMBO_TARGET) { let _ = InvalidateRect(combo, None, false); }
            } else if code == EN_SETFOCUS || code == CBN_SETFOCUS {
                if is_field(id) {
                    WINDOW.with(|c| if let Some(win) = c.borrow_mut().as_mut() { win.focused = id; });
                    let _ = InvalidateRect(hwnd, None, false);
                    if id == ID_COMBO_TARGET { let _ = InvalidateRect(HWND(lp.0 as *mut c_void), None, false); }
                }
            } else if code == EN_KILLFOCUS || code == CBN_KILLFOCUS {
                if is_field(id) {
                    WINDOW.with(|c| if let Some(win) = c.borrow_mut().as_mut() { if win.focused == id { win.focused = 0; } });
                    let _ = InvalidateRect(hwnd, None, false);
                    if id == ID_COMBO_TARGET { let _ = InvalidateRect(HWND(lp.0 as *mut c_void), None, false); }
                }
            }
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let dis = &*(lp.0 as *const DRAWITEMSTRUCT);
            draw_button(dis);
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let ctl = HWND(lp.0 as *mut c_void);
            if let Some((fg, bg, brush)) = control_colors(msg, ctl) {
                let hdc = HDC(wp.0 as *mut c_void);
                SetTextColor(hdc, COLORREF(fg));
                SetBkColor(hdc, COLORREF(bg));
                return LRESULT(brush.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_ERASEBKGND => {
            let hdc = HDC(wp.0 as *mut c_void);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let brush = WINDOW.with(|c| c.borrow().as_ref().map(|w| w.bg_brush));
            if let Some(b) = brush { FillRect(hdc, &rc, b); }
            LRESULT(1)
        }
        WM_PAINT => { paint_frames(hwnd); LRESULT(0) }
        WM_SETTINGCHANGE => {
            if theme::is_theme_change(lp) { apply_theme(hwnd); }
            LRESULT(0)
        }
        WM_CLOSE => { let _ = DestroyWindow(hwnd); LRESULT(0) }
        WM_DESTROY => {
            WINDOW.with(|c| { c.borrow_mut().take(); });
            CAPTURE.with(|c| { c.borrow_mut().take(); });
            COMBO_CODES.with(|c| c.borrow_mut().clear());
            COMBO_SUB.with(|c| { c.borrow_mut().take(); });
            BUTTONS.with(|c| c.borrow_mut().clear());
            ui::set_settings_window_open(false);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
