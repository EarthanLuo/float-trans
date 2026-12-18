#![allow(unsafe_op_in_unsafe_fn)]
use crate::clipboard;
use crate::config::Settings;
use crate::hotkey::{self, HOTKEY_ID, REPLACE_HOTKEY_ID};
use crate::replace::{self, PendingReplace, ReplaceOutcome, ReplacePhase};
use crate::settings;
use crate::translate::{lang_label, translate, Translation};
use crate::tray::{
    self, MENU_CHECK_UPDATE, MENU_INSTALL_UPDATE, MENU_QUIT, MENU_SETTINGS, MENU_TRANSLATE,
};
use crate::update::{self, UpdateInfo};
use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM,
    LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetDC, GetMonitorInfoW, InvalidateRect,
    MonitorFromPoint, ReleaseDC, SelectObject, SetBkMode, SetTextColor, DT_CALCRECT,
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HBRUSH, HDC,
    HFONT, MONITOR_DEFAULTTONEAREST, MONITORINFO, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect,
    KillTimer, LoadCursorW,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SendMessageW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
    HTCAPTION, HWND_TOPMOST, IDC_ARROW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION,
    MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MENU_ITEM_FLAGS, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MSG,
    SWP_NOACTIVATE, SW_HIDE, SW_SHOW, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND,
    WM_DESTROY, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN,
    WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WNDCLASS_STYLES, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

/// Popup states rendered by the floating window.
#[derive(Debug, Clone, PartialEq)]
pub enum PopupState {
    Hidden,
    Loading { source: String },
    Result { translation: Translation, copied: bool },
    Error { source: String, message: String },
}

/// Text shown in the popup body for a state. Shared by the window painter and `--demo`.
pub fn render_lines(state: &PopupState) -> Vec<String> {
    match state {
        PopupState::Hidden => Vec::new(),
        PopupState::Loading { source } => {
            let mut lines = Vec::new();
            if !source.is_empty() {
                lines.push(source.clone());
            }
            lines.push("翻译中…".to_string());
            lines
        }
        PopupState::Result { translation, .. } => {
            let mut lines = vec![format!(
                "{} → {}",
                lang_label(&translation.source_lang),
                lang_label(&translation.target_lang)
            )];
            lines.push(display_source(&translation.source));
            lines.push(translation.translated.clone());
            lines
        }
        PopupState::Error { source, message } => {
            let mut lines = Vec::new();
            if !source.is_empty() {
                lines.push(display_source(source));
            }
            lines.push(message.clone());
            lines
        }
    }
}

fn display_source(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.chars().count() > 140 {
        let head: String = trimmed.chars().take(139).collect();
        format!("{head}…")
    } else {
        trimmed.to_string()
    }
}

const WM_APP_RESULT: u32 = WM_APP + 1;
const TIMER_COPIED: usize = 1;
const TIMER_PREVIEW_QUIT: usize = 2;
const TIMER_FEEDBACK: usize = 3;
const WM_APP_REPLACE: u32 = WM_APP + 2;
const TIMER_UPDATE_START: usize = 4;
const TIMER_UPDATE_PERIODIC: usize = 5;
const WM_APP_UPDATE: u32 = WM_APP + 4;
const UPDATE_CHECK_DELAY_MS: u32 = 3000;
const UPDATE_INTERVAL_MS: u32 = 6 * 60 * 60 * 1000;
const MUTEX_NAME: &str = "Local\\FloatTransSingleInstance";

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
const C_BG: u32 = 0xFFFFFF;
const C_BORDER: u32 = rgb(0xD0, 0xD7, 0xDE);
const C_MUTED: u32 = rgb(0x6B, 0x72, 0x80);
const C_SOURCE: u32 = rgb(0x57, 0x60, 0x6A);
const C_TEXT: u32 = rgb(0x1F, 0x23, 0x28);
const C_ACCENT: u32 = rgb(0x25, 0x63, 0xEB);
const C_SEP: u32 = rgb(0xE5, 0xE7, 0xEB);
const C_ERROR: u32 = rgb(0xB4, 0x23, 0x18);

struct Fonts {
    header: HFONT,
    source: HFONT,
    translation: HFONT,
    button: HFONT,
}

impl Fonts {
    unsafe fn create(dpi: u32) -> Self {
        let height = |px: i32| -((px * dpi as i32) / 96).max(1);
        unsafe fn font(height: i32, weight: i32) -> HFONT {
            let face: Vec<u16> = "Microsoft YaHei UI"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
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
        }
        Self {
            header: font(height(11), 600),
            source: font(height(12), 400),
            translation: font(height(16), 400),
            button: font(height(12), 400),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.header);
            let _ = DeleteObject(self.source);
            let _ = DeleteObject(self.translation);
            let _ = DeleteObject(self.button);
        }
    }
}

struct Layout {
    height: i32,
    header_y: i32,
    source_y: i32,
    sep_y: i32,
    body_y: i32,
    copy_rect: Option<RECT>,
    close_rect: RECT,
    footer_y: Option<i32>,
}

#[derive(Debug, Clone, PartialEq)]
struct FooterFeedback {
    text: String,
    is_error: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum UpdateState {
    Idle,
    Checking { manual: bool },
    Available(UpdateInfo),
    Updating(UpdateInfo),
}

enum UpdateEvent {
    Checked {
        manual: bool,
        outcome: Result<Option<UpdateInfo>, String>,
    },
    Installed {
        info: UpdateInfo,
        outcome: Result<(), String>,
    },
}

struct AppState {
    hwnd: HWND,
    settings: Settings,
    state: PopupState,
    update: UpdateState,
    generation: u64,
    dpi: u32,
    width: i32,
    pos_x: i32,
    pos_y: i32,
    work: RECT,
    fonts: Fonts,
    tray_added: bool,
    preview_mode: bool,
    replace: ReplacePhase,
    replace_feedback: Option<FooterFeedback>,
    _mutex: Option<HANDLE>,
}

impl Drop for AppState {
    fn drop(&mut self) {
        if self.tray_added {
            tray::remove_icon(self.hwnd.0 as isize);
        }
        if let Some(handle) = self._mutex.take() {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn dbg_log(message: &str) {
    if std::env::var_os("FLOAT_TRANS_DEBUG").is_some() {
        eprintln!("[debug] {message}");
        if let Ok(dir) = std::env::var("TEMP") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::path::Path::new(&dir).join("float-trans-debug.log"))
            {
                let _ = writeln!(f, "{message}");
            }
        }
    }
}

fn px(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32) / 96
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn taskbar_created_message() -> u32 {
    static MESSAGE_ID: OnceLock<u32> = OnceLock::new();
    *MESSAGE_ID.get_or_init(|| {
        let name = wide("TaskbarCreated");
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    })
}

fn footer_feedback(st: &AppState) -> Option<(String, bool)> {
    if let Some(feedback) = &st.replace_feedback {
        return Some((feedback.text.clone(), feedback.is_error));
    }
    if !matches!(st.state, PopupState::Result { .. }) {
        return None;
    }
    match &st.replace {
        ReplacePhase::Ready(_) => Some((
            format!("按 {} 替换原文", st.settings.replace_hotkey.to_uppercase()),
            false,
        )),
        ReplacePhase::InFlight(_) => Some(("替换中…".to_string(), false)),
        ReplacePhase::None => None,
    }
}

fn clear_replace_state(st: &mut AppState) {
    st.replace = ReplacePhase::None;
    st.replace_feedback = None;
    unsafe {
        let _ = KillTimer(st.hwnd, TIMER_FEEDBACK);
    }
}

unsafe fn text_size(hdc: HDC, font: HFONT, text: &str, max_width: i32) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    unsafe {
        let old = SelectObject(hdc, font);
        let mut buf = wide(text);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: max_width,
            bottom: 0,
        };
        DrawTextW(
            hdc,
            &mut buf,
            &mut rect,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        (rect.right - rect.left, rect.bottom - rect.top)
    }
}

unsafe fn compute_layout(hdc: HDC, st: &AppState) -> Layout {
    unsafe {
        let dpi = st.dpi;
        let pad = px(16, dpi);
        let header_h = px(22, dpi);
        let gap = px(8, dpi);
        let content_w = st.width - pad * 2;
        let header_y = pad;

        let (cw, ch) = text_size(hdc, st.fonts.button, "×", px(40, dpi));
        let btn_h = ch.max(px(16, dpi)) + px(8, dpi);
        let close_w = cw + px(14, dpi);
        let close_rect = RECT {
            left: st.width - pad - close_w,
            top: header_y,
            right: st.width - pad,
            bottom: header_y + btn_h,
        };

        let mut copy_rect = None;
        let right_edge = close_rect.left;
        if let PopupState::Result { copied, .. } = &st.state {
            let label = if *copied { "已复制" } else { "复制" };
            let (bw, _) = text_size(hdc, st.fonts.button, label, px(80, dpi));
            let w = bw + px(14, dpi);
            copy_rect = Some(RECT {
                left: right_edge - px(8, dpi) - w,
                top: header_y,
                right: right_edge - px(8, dpi),
                bottom: header_y + btn_h,
            });
        }

        let mut y = header_y + header_h;
        let source_text = match &st.state {
            PopupState::Result { translation, .. } => display_source(&translation.source),
            PopupState::Error { source, .. } => display_source(source),
            PopupState::Loading { source } => display_source(source),
            PopupState::Hidden => String::new(),
        };
        let source_y;
        if !source_text.is_empty() {
            y += gap;
            source_y = y;
            let (_, sh) = text_size(hdc, st.fonts.source, &source_text, content_w);
            let max_sh = px(18, dpi) * 4;
            y += sh.min(max_sh);
        } else {
            source_y = y;
        }

        let sep_y = y + gap;
        y = sep_y + px(10, dpi);
        let body_y = y;

        let (body_text, body_font) = match &st.state {
            PopupState::Result { translation, .. } => (translation.translated.clone(), st.fonts.translation),
            PopupState::Error { message, .. } => (message.clone(), st.fonts.source),
            PopupState::Loading { .. } => ("翻译中…".to_string(), st.fonts.translation),
            PopupState::Hidden => (String::new(), st.fonts.translation),
        };
        let (_, bh) = text_size(hdc, body_font, &body_text, content_w);
        let min_h = px(96, dpi);
        let max_h = px(560, dpi);
        let footer = footer_feedback(st);
        let footer_h = px(18, dpi);
        let footer_gap = px(6, dpi);
        let extra = if footer.is_some() {
            footer_gap + footer_h
        } else {
            0
        };
        let height = (body_y + bh + extra + pad).clamp(min_h, max_h);
        let footer_y = footer.as_ref().map(|_| (height - pad - footer_h).max(0));

        Layout {
            height,
            header_y,
            source_y,
            sep_y,
            body_y,
            copy_rect,
            close_rect,
            footer_y,
        }
    }
}

unsafe fn paint(hwnd: HWND, st: &AppState) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let w = client.right;
        let h = client.bottom;
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem, bmp);

        let bg = CreateSolidBrush(COLORREF(C_BG));
        FillRect(mem, &client, bg);
        let _ = DeleteObject(bg);

        SetBkMode(mem, TRANSPARENT);
        let layout = compute_layout(mem, st);
        let dpi = st.dpi;
        let pad = px(16, dpi);
        let content_w = st.width - pad * 2;

        let header_label = match &st.state {
            PopupState::Result { translation, .. } => format!(
                "{} → {}",
                lang_label(&translation.source_lang),
                lang_label(&translation.target_lang)
            ),
            _ => "划词翻译".to_string(),
        };
        let header_right = layout
            .copy_rect
            .map(|r| r.left)
            .unwrap_or(layout.close_rect.left)
            - px(8, dpi);
        let header_width = (header_right - pad).max(px(40, dpi));

        let old = SelectObject(mem, st.fonts.header);
        SetTextColor(mem, COLORREF(C_MUTED));
        let mut hb = wide(&header_label);
        let mut hr = RECT {
            left: pad,
            top: layout.header_y,
            right: pad + header_width,
            bottom: layout.header_y + px(22, dpi),
        };
        DrawTextW(
            mem,
            &mut hb,
            &mut hr,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(mem, old);

        let draw_button = |text: &str, rect: RECT| {
            let old = SelectObject(mem, st.fonts.button);
            SetTextColor(mem, COLORREF(C_ACCENT));
            let mut buf = wide(text);
            let mut r = RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            };
            DrawTextW(
                mem,
                &mut buf,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(mem, old);
        };
        if let Some(rect) = layout.copy_rect {
            let label = match &st.state {
                PopupState::Result { copied: true, .. } => "已复制",
                _ => "复制",
            };
            draw_button(label, rect);
        }
        draw_button("×", layout.close_rect);

        let source_text = match &st.state {
            PopupState::Result { translation, .. } => display_source(&translation.source),
            PopupState::Error { source, .. } => display_source(source),
            PopupState::Loading { source } => display_source(source),
            PopupState::Hidden => String::new(),
        };
        if !source_text.is_empty() {
            let old = SelectObject(mem, st.fonts.source);
            SetTextColor(mem, COLORREF(C_SOURCE));
            let mut buf = wide(&source_text);
            let mut r = RECT {
                left: pad,
                top: layout.source_y,
                right: pad + content_w,
                bottom: layout.source_y + px(18, dpi) * 4,
            };
            DrawTextW(mem, &mut buf, &mut r, DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(mem, old);
        }

        let sep = CreateSolidBrush(COLORREF(C_SEP));
        let sep_rect = RECT {
            left: pad,
            top: layout.sep_y,
            right: st.width - pad,
            bottom: layout.sep_y + 1,
        };
        FillRect(mem, &sep_rect, sep);
        let _ = DeleteObject(sep);

        let (body_text, body_color, body_font) = match &st.state {
            PopupState::Result { translation, .. } => {
                (translation.translated.clone(), C_TEXT, st.fonts.translation)
            }
            PopupState::Error { message, .. } => (message.clone(), C_ERROR, st.fonts.source),
            PopupState::Loading { .. } => ("翻译中…".to_string(), C_MUTED, st.fonts.translation),
            PopupState::Hidden => (String::new(), C_TEXT, st.fonts.translation),
        };
        if !body_text.is_empty() {
            let old = SelectObject(mem, body_font);
            SetTextColor(mem, COLORREF(body_color));
            let mut buf = wide(&body_text);
            let bottom = layout
                .footer_y
                .map(|fy| fy - px(4, dpi))
                .unwrap_or(h - pad)
                .max(layout.body_y + px(16, dpi));
            let mut r = RECT {
                left: pad,
                top: layout.body_y,
                right: pad + content_w,
                bottom,
            };
            DrawTextW(
                mem,
                &mut buf,
                &mut r,
                DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(mem, old);
        }

        if let (Some(fy), Some((footer_text, is_error))) = (layout.footer_y, footer_feedback(st)) {
            let old = SelectObject(mem, st.fonts.source);
            SetTextColor(mem, COLORREF(if is_error { C_ERROR } else { C_MUTED }));
            let mut buf = wide(&footer_text);
            let mut r = RECT {
                left: pad,
                top: fy,
                right: pad + content_w,
                bottom: fy + px(18, dpi),
            };
            DrawTextW(
                mem,
                &mut buf,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(mem, old);
        }

        let border = CreateSolidBrush(COLORREF(C_BORDER));
        FrameRect(mem, &client, border);
        let _ = DeleteObject(border);

        let _ = BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe fn refresh_window(hwnd: HWND, st: &mut AppState, reposition: bool) {
    unsafe {
        if !reposition {
            let mut current = RECT::default();
            if GetWindowRect(hwnd, &mut current).is_ok() {
                st.pos_x = current.left;
                st.pos_y = current.top;
            }
        }
        let hdc = GetDC(hwnd);
        let layout = compute_layout(hdc, st);
        let _ = ReleaseDC(hwnd, hdc);
        let w = st.width;
        let h = layout.height;
        let margin = px(8, st.dpi);
        let min_x = st.work.left + margin;
        let max_x = (st.work.right - w - margin).max(min_x);
        let min_y = st.work.top + margin;
        let max_y = (st.work.bottom - h - margin).max(min_y);
        st.pos_x = st.pos_x.clamp(min_x, max_x);
        st.pos_y = st.pos_y.clamp(min_y, max_y);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            st.pos_x,
            st.pos_y,
            w,
            h,
            SWP_NOACTIVATE,
        );
        let _ = InvalidateRect(hwnd, None, true);
    }
}

struct WorkerResult {
    source: String,
    raw_source: String,
    outcome: Result<Translation, String>,
    target: isize,
    eligible: bool,
}

unsafe fn present(state: PopupState) -> Option<(usize, u64, Settings)> {
    let prepared = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.generation += 1;
        let generation = st.generation;
        clear_replace_state(st);
        st.state = state;
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            st.work = mi.rcWork;
        }
        st.pos_x = pt.x + px(14, st.dpi);
        st.pos_y = pt.y + px(18, st.dpi);
        let hwnd = st.hwnd;
        refresh_window(hwnd, st, true);
        Some((hwnd.0 as usize, generation, st.settings.clone()))
    })?;
    let hwnd = HWND(prepared.0 as *mut c_void);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(hwnd);
    Some(prepared)
}

unsafe fn start_translation(text_override: Option<String>) {
    let hotkey_label = STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|st| st.settings.hotkey.to_uppercase())
            .unwrap_or_default()
    });
    let popup_raw = STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|st| st.hwnd.0 as isize)
            .unwrap_or(0)
    });
    let (source, raw_source, target, eligible) = match text_override {
        Some(text) => (text, String::new(), 0, false),
        None => {
            let target = GetForegroundWindow().0 as isize;
            match clipboard::capture_selection() {
                Some(cap) => {
                    let eligible = cap.fresh && cap.exact && target != 0 && target != popup_raw;
                    dbg_log(&format!(
                        "captured fresh={} exact={} target={} popup={} eligible={} len={}",
                        cap.fresh,
                        cap.exact,
                        target,
                        popup_raw,
                        eligible,
                        cap.text.len()
                    ));
                    (cap.text, cap.raw, target, eligible)
                }
                None => {
                    dbg_log("capture returned None");
                    let message = format!("未检测到选中文本\n先选中文字，再按 {hotkey_label}");
                    present(PopupState::Error {
                        source: String::new(),
                        message,
                    });
                    return;
                }
            }
        }
    };
    let Some((hwnd_raw, generation, settings)) =
        present(PopupState::Loading {
            source: source.clone(),
        })
    else {
        return;
    };
    dbg_log(&format!("translate gen={generation}"));
    thread::spawn(move || {
        let outcome = translate(&source, &settings);
        let payload = Box::into_raw(Box::new(WorkerResult {
            source,
            raw_source,
            outcome,
            target,
            eligible,
        }));
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let _ = PostMessageW(
            hwnd,
            WM_APP_RESULT,
            WPARAM(generation as usize),
            LPARAM(payload as isize),
        );
    });
}

unsafe fn handle_worker_result(hwnd: HWND, generation: u64, payload: *mut WorkerResult) {
    unsafe {
        let result = *Box::from_raw(payload);
        let mut preview_lines = None;
        STATE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let Some(st) = borrow.as_mut() else {
                return;
            };
            if st.generation != generation {
                dbg_log(&format!("stale result gen={generation} current={}", st.generation));
                return;
            }
            dbg_log(&format!("result gen={generation} ok={}", result.outcome.is_ok()));
            st.state = match result.outcome {
                Ok(translation) => {
                    st.replace = match replace::pending_from(
                        result.eligible,
                        result.target,
                        st.hwnd.0 as isize,
                        &result.raw_source,
                        &translation.translated,
                    ) {
                        Some(pending) => ReplacePhase::Ready(pending),
                        None => ReplacePhase::None,
                    };
                    PopupState::Result {
                        translation,
                        copied: false,
                    }
                }
                Err(message) => {
                    st.replace = ReplacePhase::None;
                    PopupState::Error {
                        source: result.source,
                        message,
                    }
                }
            };
            if st.preview_mode {
                preview_lines = Some(render_lines(&st.state));
            }
            refresh_window(hwnd, st, false);
        });
        if let Some(lines) = preview_lines {
            for line in lines {
                println!("{line}");
            }
        }
    }
}

struct ReplaceResult {
    generation: u64,
    outcome: ReplaceOutcome,
}

fn run_replace(pending: PendingReplace, popup_raw: isize) -> ReplaceOutcome {
    unsafe {
        let target = HWND(pending.target as *mut c_void);
        let popup = HWND(popup_raw as *mut c_void);
        let foreground = GetForegroundWindow();
        if foreground.0 != target.0 {
            if foreground.0 != popup.0 {
                return ReplaceOutcome::WrongForeground;
            }
            let _ = SetForegroundWindow(target);
            let deadline = Instant::now() + Duration::from_millis(300);
            let mut restored = false;
            while Instant::now() < deadline {
                if GetForegroundWindow().0 == target.0 {
                    restored = true;
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            if !restored {
                return ReplaceOutcome::RefocusFailed;
            }
        }
        clipboard::replace_selected_text(&pending.source, &pending.translated)
    }
}

unsafe fn trigger_replace() {
    let prepared = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        let pending = match (&st.state, &st.replace) {
            (PopupState::Result { .. }, ReplacePhase::Ready(pending)) => pending.clone(),
            _ => return None,
        };
        st.replace = ReplacePhase::InFlight(pending.clone());
        st.replace_feedback = None;
        let _ = KillTimer(st.hwnd, TIMER_FEEDBACK);
        refresh_window(st.hwnd, st, false);
        Some((pending, st.hwnd.0 as isize, st.generation, st.hwnd.0 as usize))
    });
    let Some((pending, popup_raw, generation, hwnd_raw)) = prepared else {
        return;
    };
    thread::spawn(move || {
        let outcome = run_replace(pending, popup_raw);
        let payload = Box::into_raw(Box::new(ReplaceResult { generation, outcome }));
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let _ = PostMessageW(hwnd, WM_APP_REPLACE, WPARAM(0), LPARAM(payload as isize));
    });
}

unsafe fn handle_replace_result(hwnd: HWND, payload: *mut ReplaceResult) {
    let result = *Box::from_raw(payload);
    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        if st.generation != result.generation {
            return;
        }
        let phase = std::mem::replace(&mut st.replace, ReplacePhase::None);
        st.replace = replace::finish(phase, result.outcome);
        st.replace_feedback = Some(FooterFeedback {
            text: result.outcome.message().to_string(),
            is_error: result.outcome.is_error(),
        });
        let _ = SetTimer(hwnd, TIMER_FEEDBACK, 2000, None);
        refresh_window(hwnd, st, false);
    });
}

unsafe fn show_update_message(text: &str, style: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) {
    let message: Vec<u16> = wide(text).into_iter().chain(std::iter::once(0)).collect();
    let title: Vec<u16> = wide("划词翻译更新")
        .into_iter()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
        );
    }
}

unsafe fn prompt_update(info: &UpdateInfo) {
    let text = format!(
        "发现新版本 v{}（当前 v{}）\n\n是否立即下载并更新？\n更新完成后程序会自动重启。",
        info.version,
        update::CURRENT_VERSION
    );
    let message: Vec<u16> = wide(&text).into_iter().chain(std::iter::once(0)).collect();
    let title: Vec<u16> = wide("划词翻译更新")
        .into_iter()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    if result == IDYES {
        unsafe { start_update_install(info.clone()) };
    }
}

unsafe fn start_update_check(manual: bool) {
    enum Action {
        None,
        Prompt(UpdateInfo),
        Spawn(usize, Settings),
    }
    let action = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return Action::None;
        };
        match &st.update {
            UpdateState::Checking { .. } | UpdateState::Updating(_) => Action::None,
            UpdateState::Available(info) => {
                if manual {
                    Action::Prompt(info.clone())
                } else {
                    Action::None
                }
            }
            UpdateState::Idle => {
                st.update = UpdateState::Checking { manual };
                Action::Spawn(st.hwnd.0 as usize, st.settings.clone())
            }
        }
    });
    match action {
        Action::None => {}
        Action::Prompt(info) => unsafe { prompt_update(&info) },
        Action::Spawn(hwnd_raw, settings) => {
            thread::spawn(move || {
                let outcome = update::check_for_update(&settings);
                match &outcome {
                    Ok(Some(info)) => dbg_log(&format!("update check: available {}", info.tag)),
                    Ok(None) => dbg_log("update check: up to date"),
                    Err(e) => dbg_log(&format!("update check failed: {e}")),
                }
                let payload = Box::into_raw(Box::new(UpdateEvent::Checked { manual, outcome }));
                let hwnd = HWND(hwnd_raw as *mut c_void);
                let _ = unsafe {
                    PostMessageW(hwnd, WM_APP_UPDATE, WPARAM(0), LPARAM(payload as isize))
                };
            });
        }
    }
}

unsafe fn start_update_install(info: UpdateInfo) {
    let prepared = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if !matches!(st.update, UpdateState::Available(_)) {
            return None;
        }
        st.update = UpdateState::Updating(info.clone());
        Some((st.hwnd.0 as usize, st.settings.clone()))
    });
    let Some((hwnd_raw, settings)) = prepared else {
        return;
    };
    thread::spawn(move || {
        let outcome = update::install_update(&info, &settings);
        match &outcome {
            Ok(()) => dbg_log(&format!("update installed {}", info.tag)),
            Err(e) => dbg_log(&format!("update install failed: {e}")),
        }
        let payload = Box::into_raw(Box::new(UpdateEvent::Installed { info, outcome }));
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let _ = unsafe { PostMessageW(hwnd, WM_APP_UPDATE, WPARAM(0), LPARAM(payload as isize)) };
    });
}

unsafe fn handle_update_event(hwnd: HWND, payload: *mut UpdateEvent) {
    let event = unsafe { *Box::from_raw(payload) };
    enum Action {
        None,
        Prompt(UpdateInfo),
        Info(String),
        Error(String),
        Quit,
    }
    let action = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return Action::None;
        };
        match event {
            UpdateEvent::Checked { manual, outcome } => match outcome {
                Ok(Some(info)) => {
                    st.update = UpdateState::Available(info.clone());
                    Action::Prompt(info)
                }
                Ok(None) => {
                    st.update = UpdateState::Idle;
                    if manual {
                        Action::Info(format!(
                            "当前已是最新版本 v{}",
                            update::CURRENT_VERSION
                        ))
                    } else {
                        dbg_log("update check: already latest");
                        Action::None
                    }
                }
                Err(e) => {
                    st.update = UpdateState::Idle;
                    if manual {
                        Action::Error(format!("检查更新失败：{e}"))
                    } else {
                        dbg_log(&format!("update check failed: {e}"));
                        Action::None
                    }
                }
            },
            UpdateEvent::Installed { info, outcome } => match outcome {
                Ok(()) => Action::Quit,
                Err(e) => {
                    st.update = UpdateState::Available(info);
                    Action::Error(format!("更新失败：{e}"))
                }
            },
        }
    });
    match action {
        Action::None => {}
        Action::Prompt(info) => unsafe { prompt_update(&info) },
        Action::Info(text) => unsafe {
            show_update_message(
                &text,
                MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST,
            )
        },
        Action::Error(text) => unsafe {
            show_update_message(&text, MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST)
        },
        Action::Quit => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let append = |flags: MENU_ITEM_FLAGS, id: u32, text: &str| {
            let buf: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(buf.as_ptr()));
        };
        let update_state = STATE.with(|cell| {
            cell.borrow().as_ref().map(|st| st.update.clone())
        });
        append(MF_STRING, MENU_TRANSLATE, "翻译选中文本");
        match update_state {
            Some(UpdateState::Available(info)) => {
                let label = format!("发现新版本 {}，点击更新", info.tag);
                append(MF_STRING, MENU_INSTALL_UPDATE, &label);
            }
            Some(UpdateState::Updating(info)) => {
                let label = format!("正在更新到 {}...", info.tag);
                append(MF_STRING | MF_GRAYED, MENU_INSTALL_UPDATE, &label);
            }
            _ => {}
        }
        append(MF_STRING, MENU_CHECK_UPDATE, "检查更新...");
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append(MF_STRING, MENU_SETTINGS, "设置...");
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append(MF_STRING, MENU_QUIT, "退出");
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None);
        let _ = PostMessageW(hwnd, 0, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

enum ClickAction {
    Close,
    Copy,
    Drag,
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == taskbar_created_message() {
            let info = STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .filter(|st| !st.preview_mode)
                    .map(|st| (st.hwnd.0 as usize, st.settings.hotkey.clone()))
            });
            if let Some((raw, hotkey)) = info {
                if tray::add_icon(raw as isize, &hotkey).is_ok() {
                    STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.tray_added = true;
                        }
                    });
                }
            }
            return LRESULT(0);
        }
        match msg {
            WM_PAINT => {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        if st.hwnd == hwnd {
                            paint(hwnd, st);
                        }
                    }
                });
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SETCURSOR => {
                let cursor = LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default();
                let _ = SetCursor(cursor);
                LRESULT(1)
            }
            WM_HOTKEY => {
                dbg_log(&format!("WM_HOTKEY id={}", wparam.0));
                if wparam.0 as i32 == HOTKEY_ID {
                    start_translation(None);
                } else if wparam.0 as i32 == REPLACE_HOTKEY_ID {
                    trigger_replace();
                }
                LRESULT(0)
            }
            crate::tray::WM_TRAY => {
                let event = (lparam.0 as u32) & 0xFFFF;
                if event == WM_LBUTTONDBLCLK {
                    start_translation(None);
                } else if event == WM_RBUTTONUP {
                    show_tray_menu(hwnd);
                }
                LRESULT(0)
            }
            WM_APP_RESULT => {
                handle_worker_result(hwnd, wparam.0 as u64, lparam.0 as *mut WorkerResult);
                LRESULT(0)
            }
            WM_APP_REPLACE => {
                handle_replace_result(hwnd, lparam.0 as *mut ReplaceResult);
                LRESULT(0)
            }
            WM_APP_UPDATE => {
                handle_update_event(hwnd, lparam.0 as *mut UpdateEvent);
                LRESULT(0)
            }
            WM_COMMAND => {
                let cmd = (wparam.0 as u32) & 0xFFFF;
                if cmd == MENU_TRANSLATE {
                    start_translation(None);
                } else if cmd == MENU_CHECK_UPDATE {
                    start_update_check(true);
                } else if cmd == MENU_INSTALL_UPDATE {
                    let info = STATE.with(|cell| {
                        cell.borrow().as_ref().and_then(|st| match &st.update {
                            UpdateState::Available(info) => Some(info.clone()),
                            _ => None,
                        })
                    });
                    if let Some(info) = info {
                        start_update_install(info);
                    }
                } else if cmd == MENU_SETTINGS {
                    let raw = STATE.with(|cell| {
                        cell.borrow()
                            .as_ref()
                            .map(|st| st.hwnd.0 as usize)
                    });
                    if let Some(raw) = raw {
                        settings::open(HWND(raw as *mut c_void));
                    }
                } else if cmd == MENU_QUIT {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_COPIED {
                    STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            if let PopupState::Result { copied, .. } = &mut st.state {
                                *copied = false;
                            }
                            let _ = KillTimer(st.hwnd, TIMER_COPIED);
                            refresh_window(st.hwnd, st, false);
                        }
                    });
                } else if wparam.0 == TIMER_FEEDBACK {
                    STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.replace_feedback = None;
                            let _ = KillTimer(st.hwnd, TIMER_FEEDBACK);
                            refresh_window(st.hwnd, st, false);
                        }
                    });
                } else if wparam.0 == TIMER_PREVIEW_QUIT {
                    let _ = KillTimer(hwnd, TIMER_PREVIEW_QUIT);
                    let _ = DestroyWindow(hwnd);
                } else if wparam.0 == TIMER_UPDATE_START {
                    let _ = KillTimer(hwnd, TIMER_UPDATE_START);
                    let _ = SetTimer(hwnd, TIMER_UPDATE_PERIODIC, UPDATE_INTERVAL_MS, None);
                    start_update_check(false);
                } else if wparam.0 == TIMER_UPDATE_PERIODIC {
                    start_update_check(false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let action = STATE.with(|cell| -> Option<ClickAction> {
                    let mut borrow = cell.borrow_mut();
                    let st = borrow.as_mut()?;
                    if st.state == PopupState::Hidden {
                        return None;
                    }
                    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    let pt = POINT { x, y };
                    let hdc = GetDC(hwnd);
                    let layout = compute_layout(hdc, st);
                    let _ = ReleaseDC(hwnd, hdc);
                    let inside = |r: &RECT| {
                        pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
                    };
                    if inside(&layout.close_rect) {
                        clear_replace_state(st);
                        st.state = PopupState::Hidden;
                        Some(ClickAction::Close)
                    } else if let Some(copy_rect) = layout.copy_rect {
                        if inside(&copy_rect) {
                            if let PopupState::Result {
                                translation,
                                copied,
                            } = &mut st.state
                            {
                                clipboard::write_text(&translation.translated);
                                *copied = true;
                                Some(ClickAction::Copy)
                            } else {
                                None
                            }
                        } else {
                            Some(ClickAction::Drag)
                        }
                    } else {
                        Some(ClickAction::Drag)
                    }
                });
                match action {
                    Some(ClickAction::Close) => STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            clear_replace_state(st);
                            let _ = ShowWindow(st.hwnd, SW_HIDE);
                        }
                    }),
                    Some(ClickAction::Copy) => STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            let _ = SetTimer(hwnd, TIMER_COPIED, 1200, None);
                            refresh_window(st.hwnd, st, false);
                        }
                    }),
                    Some(ClickAction::Drag) => drag_window(hwnd),
                    None => return DefWindowProcW(hwnd, msg, wparam, lparam),
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if wparam.0 == 0x1B {
                    STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            clear_replace_state(st);
                            st.state = PopupState::Hidden;
                            let _ = ShowWindow(st.hwnd, SW_HIDE);
                        }
                    });
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn drag_window(hwnd: HWND) {
    unsafe {
        let _ = ReleaseCapture();
        let _ = SendMessageW(
            hwnd,
            WM_NCLBUTTONDOWN,
            WPARAM(HTCAPTION as usize),
            LPARAM(0),
        );
    }
}

unsafe fn message_loop() {
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn create_popup(
    settings: Settings,
    preview_mode: bool,
    mutex: Option<HANDLE>,
) -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class_name: Vec<u16> = "FloatTransPopup"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let cursor = LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0x0002 | 0x0001),
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance.into(),
            hIcon: Default::default(),
            hCursor: cursor,
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
        };
        RegisterClassW(&wc);
        let title: Vec<u16> = "划词翻译".encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            px(420, 96),
            px(120, 96),
            HWND::default(),
            None,
            HINSTANCE::from(instance),
            None,
        )
        .map_err(|e| format!("无法创建浮窗：{e}"))?;

        let dpi = GetDpiForWindow(hwnd);
        let dpi = if dpi == 0 { 96 } else { dpi };
        let raw = AppState {
            hwnd,
            settings,
            state: PopupState::Hidden,
            generation: 0,
            dpi,
            width: px(420, dpi),
            pos_x: 0,
            pos_y: 0,
            work: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            fonts: Fonts::create(dpi),
            tray_added: false,
            preview_mode,
            replace: ReplacePhase::None,
            replace_feedback: None,
            update: UpdateState::Idle,
            _mutex: mutex,
        };
        STATE.with(|cell| {
            *cell.borrow_mut() = Some(raw);
        });
        Ok(hwnd)
    }
}

unsafe fn cleanup_after_loop() {
    STATE.with(|cell| {
        if let Some(st) = cell.borrow().as_ref() {
            hotkey::unregister(HOTKEY_ID, st.hwnd);
            hotkey::unregister(REPLACE_HOTKEY_ID, st.hwnd);
        }
        *cell.borrow_mut() = None;
    });
}

fn show_hotkey_error(error: &str, field: &str) {
    let msg: Vec<u16> = format!(
        "{error}\n请在 %USERPROFILE%\\.float-trans\\config.json 修改 {field}。"
    )
    .encode_utf16()
    .chain(std::iter::once(0))
    .collect();
    let title: Vec<u16> = "划词翻译"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(msg.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Create the hidden popup window, tray icon, register hotkey, run message loop until quit.
pub fn run(settings: Settings) -> Result<(), String> {
    dbg_log(&format!(
        "run start hotkey={} replace_hotkey={}",
        settings.hotkey, settings.replace_hotkey
    ));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex_name: Vec<u16> = MUTEX_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mutex = match CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) {
            Ok(handle) => handle,
            Err(e) => return Err(format!("无法初始化单实例锁：{e}")),
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return Ok(());
        }
        let hwnd = match create_popup(settings.clone(), false, Some(mutex)) {
            Ok(h) => h,
            Err(e) => {
                let _ = CloseHandle(mutex);
                return Err(e);
            }
        };
        if let Err(e) = hotkey::register(HOTKEY_ID, &settings.hotkey, hwnd) {
            dbg_log(&format!("register failed: {e}"));
            show_hotkey_error(&e, "hotkey");
            let _ = DestroyWindow(hwnd);
            STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            return Err(e);
        }
        if let Err(e) = hotkey::register(REPLACE_HOTKEY_ID, &settings.replace_hotkey, hwnd) {
            dbg_log(&format!("replace register failed: {e}"));
            hotkey::unregister(HOTKEY_ID, hwnd);
            show_hotkey_error(&e, "replace_hotkey");
            let _ = DestroyWindow(hwnd);
            STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            return Err(e);
        }
        let tray_ok = tray::add_icon(hwnd.0 as isize, &settings.hotkey).is_ok();
        dbg_log(&format!("hotkey registered={} tray={tray_ok}", settings.hotkey));
        STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.tray_added = tray_ok;
            }
        });
        update::cleanup_backup();
        let _ = SetTimer(hwnd, TIMER_UPDATE_START, UPDATE_CHECK_DELAY_MS, None);
        message_loop();
        cleanup_after_loop();
        Ok(())
    }
}

/// Show the popup with `text` translated live, keep it for `seconds`, then exit.
/// Verification aid for screenshots; not used in normal runs.
pub fn preview(text: &str, settings: Settings, seconds: u32) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hwnd = create_popup(settings, true, None)?;
        start_translation(Some(text.to_string()));
        let _ = SetTimer(hwnd, TIMER_PREVIEW_QUIT, seconds.max(1) * 1000, None);
        message_loop();
        cleanup_after_loop();
        Ok(())
    }
}

pub(crate) fn current_settings() -> Settings {
    STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|st| st.settings.clone())
            .unwrap_or_default()
    })
}

pub(crate) fn apply_settings(new_settings: Settings) -> Result<(), String> {
    let (hwnd, old_settings) = STATE.with(|cell| {
        let borrow = cell.borrow();
        let st = borrow
            .as_ref()
            .ok_or_else(|| "应用尚未初始化".to_string())?;
        Ok::<_, String>((st.hwnd, st.settings.clone()))
    })?;
    let translate_changed = new_settings.hotkey != old_settings.hotkey;
    let replace_changed = new_settings.replace_hotkey != old_settings.replace_hotkey;
    if translate_changed {
        hotkey::unregister(HOTKEY_ID, hwnd);
    }
    if replace_changed {
        hotkey::unregister(REPLACE_HOTKEY_ID, hwnd);
    }
    if translate_changed {
        if let Err(e) = hotkey::register(HOTKEY_ID, &new_settings.hotkey, hwnd) {
            let _ = hotkey::register(HOTKEY_ID, &old_settings.hotkey, hwnd);
            if replace_changed {
                let _ = hotkey::register(REPLACE_HOTKEY_ID, &old_settings.replace_hotkey, hwnd);
            }
            return Err(e);
        }
    }
    if replace_changed {
        if let Err(e) = hotkey::register(REPLACE_HOTKEY_ID, &new_settings.replace_hotkey, hwnd) {
            if translate_changed {
                hotkey::unregister(HOTKEY_ID, hwnd);
                let _ = hotkey::register(HOTKEY_ID, &old_settings.hotkey, hwnd);
            }
            let _ = hotkey::register(REPLACE_HOTKEY_ID, &old_settings.replace_hotkey, hwnd);
            return Err(e);
        }
    }
    crate::config::save_settings(&crate::config::default_config_path(), &new_settings)?;
    STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.settings = new_settings.clone();
        }
    });
    tray::update_tip(hwnd.0 as isize, &new_settings.hotkey);
    Ok(())
}
