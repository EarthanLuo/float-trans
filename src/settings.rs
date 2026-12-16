#![allow(unsafe_op_in_unsafe_fn)]
use crate::config::{self, Settings};
use crate::hotkey;
use crate::ui;
use std::cell::RefCell;
use std::ffi::c_void;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_BTNFACE, CreateFontW, DeleteObject, GetSysColorBrush, HFONT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, BN_CLICKED, BS_DEFPUSHBUTTON, CallWindowProcW, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL,
    ES_READONLY, GWLP_WNDPROC, GetDlgItem, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW,
    HMENU, IDC_ARROW, IsWindow, LoadCursorW, MB_ICONWARNING, MB_OK, MessageBoxW, RegisterClassW,
    SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowTextW, ShowWindow, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_KEYDOWN, WM_KEYUP,
    WM_SETFONT, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WNDCLASS_STYLES, WINDOW_EX_STYLE,
    WINDOW_STYLE, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_TOPMOST, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE,
};

const CLASS_NAME: &str = "FloatTransSettings";
const TITLE: &str = "划词翻译设置";
const ID_EDIT_HOTKEY: i32 = 101;
const ID_COMBO_TARGET: i32 = 102;
const ID_EDIT_REPLACE_HOTKEY: i32 = 105;
const ID_EDIT_TIMEOUT: i32 = 103;
const ID_EDIT_PROXY: i32 = 104;
const ID_BTN_SAVE: i32 = 111;
const ID_BTN_CANCEL: i32 = 112;

struct SettingsWindow {
    hwnd: HWND,
    fonts: [HFONT; 2],
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        unsafe {
            for font in &self.fonts {
                let _ = DeleteObject(*font);
            }
        }
    }
}

struct HotkeyCapture {
    old_proc: isize,
    hwnd_hotkey: HWND,
    hwnd_replace: HWND,
    hotkey: String,
    replace_hotkey: String,
}

thread_local! {
    static WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
    static CAPTURE: RefCell<Option<HotkeyCapture>> = const { RefCell::new(None) };
    static COMBO_CODES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn px(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32) / 96
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn open(app_hwnd: HWND) {
    unsafe {
        let existing = WINDOW.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|w| IsWindow(w.hwnd).as_bool().then_some(w.hwnd))
        });
        if let Some(hwnd) = existing {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            return;
        }
        let settings = ui::current_settings();
        match create_window(app_hwnd, &settings) {
            Ok(hwnd) => {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
                if let Ok(edit) = GetDlgItem(hwnd, ID_EDIT_HOTKEY) {
                    let _ = SetFocus(edit);
                }
            }
            Err(e) => show_error(app_hwnd, &e),
        }
    }
}

unsafe fn create_font(height: i32, weight: i32) -> HFONT {
    let face = wide("Microsoft YaHei UI");
    CreateFontW(
        height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        PCWSTR(face.as_ptr()),
    )
}

unsafe fn create_control(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    exstyle: u32,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: HFONT,
) -> Result<HWND, String> {
    let cls = wide(class);
    let txt = wide(text);
    let instance = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(exstyle),
        PCWSTR(cls.as_ptr()),
        PCWSTR(txt.as_ptr()),
        WINDOW_STYLE(style),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as *mut c_void),
        instance,
        None,
    )
    .map_err(|e| format!("无法创建设置控件：{e}"))?;
    SendMessageW(
        hwnd,
        WM_SETFONT,
        WPARAM(font.0 as usize),
        LPARAM(1),
    );
    Ok(hwnd)
}

unsafe fn add_label_hint(
    parent: HWND,
    dpi: u32,
    y: i32,
    label: &str,
    hint: &str,
    fonts: &[HFONT; 2],
) -> Result<(), String> {
    let pad = px(20, dpi);
    let content_w = px(440, dpi);
    let style = WS_CHILD.0 | WS_VISIBLE.0;
    create_control(
        parent,
        "STATIC",
        label,
        style,
        0,
        0,
        pad,
        y,
        content_w,
        px(18, dpi),
        fonts[0],
    )?;
    create_control(
        parent,
        "STATIC",
        hint,
        style,
        0,
        0,
        pad,
        y + px(50, dpi),
        content_w,
        px(16, dpi),
        fonts[1],
    )?;
    Ok(())
}

unsafe fn add_edit_field(
    parent: HWND,
    dpi: u32,
    y: i32,
    label: &str,
    edit_id: i32,
    value: &str,
    hint: &str,
    fonts: &[HFONT; 2],
) -> Result<(), String> {
    add_label_hint(parent, dpi, y, label, hint, fonts)?;
    let style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
    create_control(
        parent,
        "EDIT",
        value,
        style,
        WS_EX_CLIENTEDGE.0,
        edit_id,
        px(20, dpi),
        y + px(20, dpi),
        px(440, dpi),
        px(26, dpi),
        fonts[0],
    )?;
    Ok(())
}

unsafe fn add_hotkey_field(
    parent: HWND,
    dpi: u32,
    y: i32,
    label: &str,
    edit_id: i32,
    value: &str,
    hint: &str,
    fonts: &[HFONT; 2],
) -> Result<HWND, String> {
    add_label_hint(parent, dpi, y, label, hint, fonts)?;
    let style = WS_CHILD.0
        | WS_VISIBLE.0
        | WS_TABSTOP.0
        | ES_AUTOHSCROLL as u32
        | ES_READONLY as u32;
    create_control(
        parent,
        "EDIT",
        value,
        style,
        WS_EX_CLIENTEDGE.0,
        edit_id,
        px(20, dpi),
        y + px(20, dpi),
        px(440, dpi),
        px(26, dpi),
        fonts[0],
    )
}

fn target_options(current: &str) -> Vec<(String, String)> {
    let base = [
        ("自动判断", "auto"),
        ("中文", "zh-CN"),
        ("English", "en"),
        ("日本語", "ja"),
        ("한국어", "ko"),
        ("Français", "fr"),
        ("Deutsch", "de"),
        ("Español", "es"),
        ("Русский", "ru"),
    ];
    let mut options: Vec<(String, String)> = base
        .iter()
        .map(|(name, code)| (format!("{name} ({code})"), code.to_string()))
        .collect();
    if !current.is_empty() && !options.iter().any(|(_, code)| code == current) {
        options.push((format!("{current} ({current})"), current.to_string()));
    }
    options
}

unsafe fn add_combo_field(
    parent: HWND,
    dpi: u32,
    y: i32,
    label: &str,
    current: &str,
    hint: &str,
    fonts: &[HFONT; 2],
) -> Result<(), String> {
    add_label_hint(parent, dpi, y, label, hint, fonts)?;
    let options = target_options(current);
    let style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32;
    let combo = create_control(
        parent,
        "COMBOBOX",
        "",
        style,
        0,
        ID_COMBO_TARGET,
        px(20, dpi),
        y + px(20, dpi),
        px(440, dpi),
        px(210, dpi),
        fonts[0],
    )?;
    for (item, _) in &options {
        let text = wide(item);
        SendMessageW(
            combo,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(text.as_ptr() as isize),
        );
    }
    let selected = options
        .iter()
        .position(|(_, code)| code == current)
        .unwrap_or(0);
    SendMessageW(combo, CB_SETCURSEL, WPARAM(selected), LPARAM(0));
    COMBO_CODES.with(|cell| {
        *cell.borrow_mut() = options.into_iter().map(|(_, code)| code).collect();
    });
    Ok(())
}

unsafe fn create_window(app_hwnd: HWND, settings: &Settings) -> Result<HWND, String> {
    let instance = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
    let class = wide(CLASS_NAME);
    let title = wide(TITLE);
    let cursor = LoadCursorW(instance, IDC_ARROW).unwrap_or_default();
    let wc = WNDCLASSW {
        style: WNDCLASS_STYLES(0x0002 | 0x0001),
        lpfnWndProc: Some(settings_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: Default::default(),
        hCursor: cursor,
        hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(class.as_ptr()),
    };
    RegisterClassW(&wc);

    let dpi = {
        let raw = GetDpiForWindow(app_hwnd);
        if raw == 0 { 96 } else { raw }
    };
    let regular = create_font(-px(12, dpi), 400);
    let small = create_font(-px(11, dpi), 400);
    let fonts = [regular, small];

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    let client_w = px(480, dpi);
    let client_h = px(450, dpi);
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    if let Err(e) = AdjustWindowRect(&mut rc, style, false) {
        unsafe {
            let _ = DeleteObject(regular);
            let _ = DeleteObject(small);
        }
        return Err(format!("无法计算设置窗口大小：{e}"));
    }
    let win_w = rc.right - rc.left;
    let win_h = rc.bottom - rc.top;
    let x = ((GetSystemMetrics(SM_CXSCREEN) - win_w) / 2).max(0);
    let y = ((GetSystemMetrics(SM_CYSCREEN) - win_h) / 2).max(0);

    let hwnd = match CreateWindowExW(
        WS_EX_TOPMOST,
        PCWSTR(class.as_ptr()),
        PCWSTR(title.as_ptr()),
        style,
        x,
        y,
        win_w,
        win_h,
        app_hwnd,
        HMENU(0 as *mut c_void),
        instance,
        None,
    ) {
        Ok(h) => h,
        Err(e) => {
            unsafe {
                let _ = DeleteObject(regular);
                let _ = DeleteObject(small);
            }
            return Err(format!("无法创建设置窗口：{e}"));
        }
    };
    WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(SettingsWindow {
            hwnd,
            fonts: [regular, small],
        });
    });
    CAPTURE.with(|cell| {
        *cell.borrow_mut() = Some(HotkeyCapture {
            old_proc: 0,
            hwnd_hotkey: HWND::default(),
            hwnd_replace: HWND::default(),
            hotkey: settings.hotkey.clone(),
            replace_hotkey: settings.replace_hotkey.clone(),
        });
    });

    let result = (|| -> Result<(), String> {
        let start_y = px(16, dpi);
        let row_h = px(76, dpi);
        let hotkey_edit = add_hotkey_field(
            hwnd,
            dpi,
            start_y,
            "快捷键",
            ID_EDIT_HOTKEY,
            &settings.hotkey,
            "点击输入框后直接按下组合键（至少包含 Ctrl、Alt、Shift 或 Win）",
            &fonts,
        )?;
        let replace_hotkey_edit = add_hotkey_field(
            hwnd,
            dpi,
            start_y + row_h,
            "替换快捷键",
            ID_EDIT_REPLACE_HOTKEY,
            &settings.replace_hotkey,
            "翻译结果出现后按此键，把原输入栏选区替换为译文",
            &fonts,
        )?;
        add_combo_field(
            hwnd,
            dpi,
            start_y + row_h * 2,
            "目标语言",
            &settings.target_lang,
            "选择翻译的目标语言，auto 按原文自动切换中英文方向",
            &fonts,
        )?;
        add_edit_field(
            hwnd,
            dpi,
            start_y + row_h * 3,
            "超时时间（毫秒）",
            ID_EDIT_TIMEOUT,
            &settings.timeout_ms.to_string(),
            "一次翻译请求的超时时间，例如 8000",
            &fonts,
        )?;
        add_edit_field(
            hwnd,
            dpi,
            start_y + row_h * 4,
            "代理端口",
            ID_EDIT_PROXY,
            &settings.proxy,
            "只填端口如 8000 等同 127.0.0.1:8000，也可填 host:port，留空用系统代理",
            &fonts,
        )?;

        let old_proc = SetWindowLongPtrW(
            hotkey_edit,
            GWLP_WNDPROC,
            hotkey_edit_proc as *const () as isize,
        );
        SetWindowLongPtrW(
            replace_hotkey_edit,
            GWLP_WNDPROC,
            hotkey_edit_proc as *const () as isize,
        );
        CAPTURE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.old_proc = old_proc;
                state.hwnd_hotkey = hotkey_edit;
                state.hwnd_replace = replace_hotkey_edit;
            }
        });

        let btn_y = px(402, dpi);
        let btn_w = px(84, dpi);
        let btn_h = px(30, dpi);
        let btn_style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32;
        create_control(
            hwnd,
            "BUTTON",
            "保存",
            btn_style,
            0,
            ID_BTN_SAVE,
            px(282, dpi),
            btn_y,
            btn_w,
            btn_h,
            fonts[0],
        )?;
        create_control(
            hwnd,
            "BUTTON",
            "取消",
            WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0,
            0,
            ID_BTN_CANCEL,
            px(376, dpi),
            btn_y,
            btn_w,
            btn_h,
            fonts[0],
        )?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = DestroyWindow(hwnd);
        return Err(e);
    }
    Ok(hwnd)
}

unsafe fn get_text(hwnd: HWND, id: i32) -> String {
    let Ok(child) = GetDlgItem(hwnd, id) else {
        return String::new();
    };
    let len = GetWindowTextLengthW(child);
    let mut buf = vec![0u16; (len + 1) as usize];
    let count = GetWindowTextW(child, &mut buf);
    String::from_utf16_lossy(&buf[..count as usize])
}

fn show_error(hwnd: HWND, message: &str) {
    let text = wide(message);
    let title = wide(TITLE);
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

unsafe fn modifier_state() -> (bool, bool, bool, bool) {
    let down = |vk: i32| (GetKeyState(vk) as u16 & 0x8000) != 0;
    (
        down(0x11) || down(0xA2) || down(0xA3),
        down(0x12) || down(0xA4) || down(0xA5),
        down(0x10) || down(0xA0) || down(0xA1),
        down(0x5B) || down(0x5C),
    )
}

fn build_spec(ctrl: bool, alt: bool, shift: bool, win: bool, key: &str) -> String {
    let mut parts = Vec::new();
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    if win {
        parts.push("win");
    }
    parts.push(key);
    parts.join("+")
}

unsafe fn call_old_proc(
    old_proc: isize,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if old_proc == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
        std::mem::transmute(old_proc);
    CallWindowProcW(Some(proc), hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn hotkey_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let old_proc = CAPTURE.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|state| state.old_proc)
                .unwrap_or(0)
        });
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = (wparam.0 & 0xFFFF) as u32;
                if is_modifier_vk(vk) {
                    return LRESULT(0);
                }
                if vk == 0x09 || vk == 0x1B {
                    return call_old_proc(old_proc, hwnd, msg, wparam, lparam);
                }
                let (ctrl, alt, shift, win) = modifier_state();
                if !(ctrl || alt || shift || win) {
                    return LRESULT(0);
                }
                if let Some(key) = hotkey::key_name(vk) {
                    let spec = build_spec(ctrl, alt, shift, win, key);
                    let text = wide(&spec);
                    let _ = SetWindowTextW(hwnd, PCWSTR(text.as_ptr()));
                    CAPTURE.with(|cell| {
                        if let Some(state) = cell.borrow_mut().as_mut() {
                            if state.hwnd_replace.0 == hwnd.0 {
                                state.replace_hotkey = spec;
                            } else {
                                state.hotkey = spec;
                            }
                        }
                    });
                }
                LRESULT(0)
            }
            WM_CHAR | WM_SYSCHAR | WM_KEYUP | WM_SYSKEYUP => LRESULT(0),
            _ => call_old_proc(old_proc, hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn handle_save(hwnd: HWND) {
    let (hotkey, replace_hotkey) = CAPTURE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|state| {
                (
                    state.hotkey.trim().to_ascii_lowercase(),
                    state.replace_hotkey.trim().to_ascii_lowercase(),
                )
            })
            .unwrap_or_default()
    });
    if let Err(e) = hotkey::parse_hotkey(&hotkey) {
        show_error(hwnd, &e);
        return;
    }
    if let Err(e) = hotkey::validate_distinct(&hotkey, &replace_hotkey) {
        show_error(hwnd, &e);
        return;
    }
    let target_lang = match GetDlgItem(hwnd, ID_COMBO_TARGET) {
        Ok(combo) => {
            let selected = SendMessageW(combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
            let code = if selected >= 0 {
                COMBO_CODES.with(|cell| cell.borrow().get(selected as usize).cloned())
            } else {
                None
            };
            match code {
                Some(value) => match config::validate_target_lang(&value) {
                    Ok(v) => v,
                    Err(e) => {
                        show_error(hwnd, &e);
                        return;
                    }
                },
                None => {
                    show_error(hwnd, "请选择目标语言");
                    return;
                }
            }
        }
        Err(_) => {
            show_error(hwnd, "请选择目标语言");
            return;
        }
    };
    let timeout_ms = match config::parse_timeout_ms(&get_text(hwnd, ID_EDIT_TIMEOUT)) {
        Ok(v) => v,
        Err(e) => {
            show_error(hwnd, &e);
            return;
        }
    };
    let proxy = match config::normalize_proxy_input(&get_text(hwnd, ID_EDIT_PROXY)) {
        Ok(v) => v,
        Err(e) => {
            show_error(hwnd, &e);
            return;
        }
    };
    let settings = Settings {
        hotkey,
        replace_hotkey,
        target_lang,
        timeout_ms,
        proxy,
    };
    match ui::apply_settings(settings) {
        Ok(()) => {
            let _ = DestroyWindow(hwnd);
        }
        Err(e) => show_error(hwnd, &e),
    }
}

unsafe extern "system" fn settings_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => {
                let id = (wparam.0 as u32) & 0xFFFF;
                let code = ((wparam.0 as u32) >> 16) & 0xFFFF;
                if code == BN_CLICKED {
                    if id == ID_BTN_SAVE as u32 {
                        handle_save(hwnd);
                    } else if id == ID_BTN_CANCEL as u32 {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                WINDOW.with(|cell| {
                    cell.borrow_mut().take();
                });
                CAPTURE.with(|cell| {
                    cell.borrow_mut().take();
                });
                COMBO_CODES.with(|cell| {
                    cell.borrow_mut().clear();
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
