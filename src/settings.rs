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
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, BN_CLICKED, BS_DEFPUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow,
    ES_AUTOHSCROLL, GetDlgItem, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, HMENU,
    IDC_ARROW, IsWindow, LoadCursorW, MB_ICONWARNING, MB_OK, MessageBoxW, RegisterClassW,
    SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SendMessageW, SetForegroundWindow,
    ShowWindow, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WNDCLASSW, WNDCLASS_STYLES,
    WINDOW_EX_STYLE, WINDOW_STYLE, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_TOPMOST,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

const CLASS_NAME: &str = "FloatTransSettings";
const TITLE: &str = "划词翻译设置";
const ID_EDIT_HOTKEY: i32 = 101;
const ID_EDIT_TARGET: i32 = 102;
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

thread_local! {
    static WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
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

unsafe fn add_field(
    parent: HWND,
    dpi: u32,
    y: i32,
    label: &str,
    edit_id: i32,
    value: &str,
    hint: &str,
    fonts: &[HFONT; 2],
) -> Result<(), String> {
    let pad = px(20, dpi);
    let content_w = px(440, dpi);
    let label_h = px(18, dpi);
    let edit_h = px(26, dpi);
    let hint_h = px(16, dpi);
    let label_style = WS_CHILD.0 | WS_VISIBLE.0;
    create_control(
        parent,
        "STATIC",
        label,
        label_style,
        0,
        0,
        pad,
        y,
        content_w,
        label_h,
        fonts[0],
    )?;
    let edit_style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
    create_control(
        parent,
        "EDIT",
        value,
        edit_style,
        WS_EX_CLIENTEDGE.0,
        edit_id,
        pad,
        y + px(20, dpi),
        content_w,
        edit_h,
        fonts[0],
    )?;
    create_control(
        parent,
        "STATIC",
        hint,
        label_style,
        0,
        0,
        pad,
        y + px(50, dpi),
        content_w,
        hint_h,
        fonts[1],
    )?;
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
    let client_h = px(374, dpi);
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
        *cell.borrow_mut() = Some(SettingsWindow { hwnd, fonts: [regular, small] });
    });

    let result = (|| -> Result<(), String> {
        let start_y = px(16, dpi);
        let row_h = px(76, dpi);
        add_field(
            hwnd,
            dpi,
            start_y,
            "快捷键",
            ID_EDIT_HOTKEY,
            &settings.hotkey,
            "组合键用 + 连接，例如 ctrl+alt+q、shift+f2",
            &fonts,
        )?;
        add_field(
            hwnd,
            dpi,
            start_y + row_h,
            "目标语言",
            ID_EDIT_TARGET,
            &settings.target_lang,
            "auto 自动判断，或填写 en、zh-CN 等语言代码",
            &fonts,
        )?;
        add_field(
            hwnd,
            dpi,
            start_y + row_h * 2,
            "超时时间（毫秒）",
            ID_EDIT_TIMEOUT,
            &settings.timeout_ms.to_string(),
            "一次翻译请求的超时时间，例如 8000",
            &fonts,
        )?;
        add_field(
            hwnd,
            dpi,
            start_y + row_h * 3,
            "代理端口",
            ID_EDIT_PROXY,
            &settings.proxy,
            "只填端口如 8000 等同 127.0.0.1:8000，也可填 host:port，留空用系统代理",
            &fonts,
        )?;

        let btn_y = px(326, dpi);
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

unsafe fn handle_save(hwnd: HWND) {
    let hotkey = get_text(hwnd, ID_EDIT_HOTKEY)
        .trim()
        .to_ascii_lowercase();
    if let Err(e) = hotkey::parse_hotkey(&hotkey) {
        show_error(hwnd, &e);
        return;
    }
    let target_lang = match config::validate_target_lang(&get_text(hwnd, ID_EDIT_TARGET)) {
        Ok(v) => v,
        Err(e) => {
            show_error(hwnd, &e);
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
        target_lang,
        timeout_ms,
        proxy,
    };
    match ui::apply_settings(settings) {
        Ok(()) => {
            let _ = DestroyWindow(hwnd);
        }
        Err(e) => {
            show_error(hwnd, &e);
        }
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
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
