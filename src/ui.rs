#![allow(unsafe_op_in_unsafe_fn)]
use crate::{clipboard, config::Settings, hotkey::{self, HOTKEY_ID, REPLACE_HOTKEY_ID}, replace::{self, PendingReplace, ReplaceOutcome, ReplacePhase}, settings, theme::{self, Theme}, translate::{lang_cow, lang_label, translate, Translation}, tray::{self, MENU_CHECK_UPDATE, MENU_INSTALL_UPDATE, MENU_QUIT, MENU_SETTINGS, MENU_TRANSLATE}, update::{self, UpdateInfo}};
use std::{cell::RefCell, ffi::c_void, mem::size_of, sync::OnceLock, thread, time::{Duration, Instant}};
use windows::{core::PCWSTR, Win32::Foundation::{CloseHandle, GetLastError, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM}};
use windows::Win32::Graphics::Gdi::{BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromPoint, ReleaseDC, RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DRAW_TEXT_FORMAT, HBRUSH, HDC, HFONT, MONITOR_DEFAULTTONEAREST, MONITORINFO, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW};
use windows::Win32::UI::{HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2}, Input::KeyboardAndMouse::{ReleaseCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT}};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::WindowsAndMessaging::{AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect, KillTimer, LoadCursorW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, HTCAPTION, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MENU_ITEM_FLAGS, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, SWP_NOACTIVATE, SW_HIDE, SW_SHOW, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND, WM_DESTROY, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WNDCLASS_STYLES, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP};

#[derive(Debug, Clone, PartialEq)]
pub enum PopupState { Hidden, Loading { source: String }, Result { translation: Translation, copied: bool }, Error { source: String, message: String } }
fn display_source(source: &str) -> String {
    let t = source.trim();
    if t.len() <= 140 { return t.to_string(); }
    if t.chars().count() > 140 {
        let head: String = t.chars().take(139).collect();
        format!("{head}…")
    } else {
        t.to_string()
    }
}
pub fn render_lines(state: &PopupState) -> Vec<String> {
    match state {
        PopupState::Hidden => Vec::new(),
        PopupState::Loading { source } => {
            let mut v = Vec::with_capacity(2);
            if !source.is_empty() { v.push(source.clone()); }
            v.push("翻译中…".to_string());
            v
        }
        PopupState::Result { translation, .. } => {
            let (a, b) = (lang_cow(&translation.source_lang), lang_cow(&translation.target_lang));
            let mut header = String::with_capacity(a.len() + b.len() + 4);
            header.push_str(&a); header.push_str(" → "); header.push_str(&b);
            let mut v = Vec::with_capacity(3);
            v.push(header); v.push(display_source(&translation.source)); v.push(translation.translated.clone());
            v
        }
        PopupState::Error { source, message } => {
            let mut v = Vec::with_capacity(2);
            if !source.is_empty() { v.push(display_source(source)); }
            v.push(message.clone());
            v
        }
    }
}
fn source_text(state: &PopupState) -> String {
    match state {
        PopupState::Result { translation, .. } => display_source(&translation.source),
        PopupState::Error { source, .. } | PopupState::Loading { source } => display_source(source),
        PopupState::Hidden => String::new(),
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

struct Fonts { header: HFONT, source: HFONT, translation: HFONT, button: HFONT }
impl Fonts {
    unsafe fn create(dpi: u32) -> Self {
        fn make(height: i32, weight: i32) -> HFONT {
            let face: Vec<u16> = "Microsoft YaHei UI".encode_utf16().chain(std::iter::once(0)).collect();
            unsafe { CreateFontW(height, 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, 0, 0, PCWSTR(face.as_ptr())) }
        }
        let h = |px: i32| -((px * dpi as i32) / 96).max(1);
        Self { header: make(h(11), 600), source: make(h(12), 400), translation: make(h(16), 600), button: make(h(12), 600) }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for f in [self.header, self.source, self.translation, self.button] { unsafe { let _ = DeleteObject(f); } }
    }
}
struct Layout {
    height: i32,
    copy_rect: Option<RECT>, close_rect: RECT,
    source_rect: Option<RECT>, source_text_rect: Option<RECT>,
    body_rect: RECT, footer_y: Option<i32>,
    source_text: String, body_text: String, footer: Option<(String, bool)>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hover { None, Copy, Close }
impl Layout {
    fn hover_at(&self, pt: POINT) -> Hover {
        let inside = |r: &RECT| pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom;
        if self.copy_rect.is_some_and(|r| inside(&r)) { Hover::Copy }
        else if inside(&self.close_rect) { Hover::Close }
        else { Hover::None }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct FooterFeedback { text: String, is_error: bool }
#[derive(Debug, Clone, PartialEq)]
enum UpdateState { Idle, Checking { manual: bool }, Available(UpdateInfo), Updating(UpdateInfo) }
enum UpdateEvent { Checked { manual: bool, outcome: Result<Option<UpdateInfo>, String> }, Installed { info: UpdateInfo, outcome: Result<(), String> } }
struct AppState {
    hwnd: HWND, settings: Settings, state: PopupState, update: UpdateState, generation: u64, dpi: u32,
    width: i32, pos_x: i32, pos_y: i32, work: RECT, fonts: Fonts, tray_added: bool, preview_mode: bool,
    replace: ReplacePhase, replace_feedback: Option<FooterFeedback>, _mutex: Option<HANDLE>,
    theme: Theme, hover: Hover, tracking_mouse: bool, dwm_round: bool, hotkeys_suspended: bool,
}
impl Drop for AppState {
    fn drop(&mut self) {
        if self.tray_added { tray::remove_icon(self.hwnd.0 as isize); }
        if let Some(h) = self._mutex.take() { unsafe { let _ = CloseHandle(h); } }
    }
}
thread_local! { static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) }; }
fn dbg_log(message: &str) {
    if std::env::var_os("FLOAT_TRANS_DEBUG").is_some() {
        eprintln!("[debug] {message}");
        if let Ok(dir) = std::env::var("TEMP") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::path::Path::new(&dir).join("float-trans-debug.log")) {
                let _ = writeln!(f, "{message}");
            }
        }
    }
}
fn px(v: i32, dpi: u32) -> i32 { (v * dpi as i32) / 96 }
fn wide(text: &str) -> Vec<u16> { text.encode_utf16().collect() }
fn wide_z(text: &str) -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() }
fn taskbar_created_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| { let name = wide_z("TaskbarCreated"); unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) } })
}
fn footer_feedback(st: &AppState) -> Option<(String, bool)> {
    if let Some(f) = &st.replace_feedback { return Some((f.text.clone(), f.is_error)); }
    if !matches!(st.state, PopupState::Result { .. }) { return None; }
    match &st.replace {
        ReplacePhase::Ready(_) => Some((format!("按 {} 替换原文", st.settings.replace_hotkey.to_uppercase()), false)),
        ReplacePhase::InFlight(_) => Some(("替换中…".to_string(), false)),
        ReplacePhase::None => None,
    }
}
fn clear_replace_state(st: &mut AppState) {
    st.replace = ReplacePhase::None;
    st.replace_feedback = None;
    unsafe { let _ = KillTimer(st.hwnd, TIMER_FEEDBACK); }
}
fn body_info<'a>(state: &'a PopupState, fonts: &Fonts, theme: &Theme) -> (&'a str, u32, HFONT) {
    match state {
        PopupState::Result { translation, .. } => (&translation.translated, theme.text, fonts.translation),
        PopupState::Error { message, .. } => (message, theme.error, fonts.source),
        PopupState::Loading { .. } => ("翻译中…", theme.muted, fonts.translation),
        PopupState::Hidden => ("", theme.text, fonts.translation),
    }
}
unsafe fn text_size(hdc: HDC, font: HFONT, text: &str, max_width: i32) -> (i32, i32) {
    if text.is_empty() { return (0, 0); }
    let old = SelectObject(hdc, font);
    let mut buf = wide(text);
    let mut rect = RECT { left: 0, top: 0, right: max_width, bottom: 0 };
    DrawTextW(hdc, &mut buf, &mut rect, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
    SelectObject(hdc, old);
    (rect.right - rect.left, rect.bottom - rect.top)
}
unsafe fn fill(hdc: HDC, rect: &RECT, color: u32) {
    let brush = CreateSolidBrush(COLORREF(color));
    FillRect(hdc, rect, brush);
    let _ = DeleteObject(brush);
}
unsafe fn draw_text(hdc: HDC, font: HFONT, color: u32, text: &str, rect: RECT, flags: DRAW_TEXT_FORMAT) {
    let old = SelectObject(hdc, font);
    SetTextColor(hdc, COLORREF(color));
    let mut buf = wide(text);
    let mut r = rect;
    DrawTextW(hdc, &mut buf, &mut r, flags);
    SelectObject(hdc, old);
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
unsafe fn stroke_round_rect(hdc: HDC, rect: &RECT, radius: i32, color: u32) {
    let pen = CreatePen(PS_SOLID, 1, COLORREF(color));
    let old_pen = SelectObject(hdc, pen);
    let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
    let _ = RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, radius * 2, radius * 2);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(pen);
}
unsafe fn compute_layout(hdc: HDC, st: &AppState) -> Layout {
    let dpi = st.dpi;
    let pad = px(16, dpi);
    let top = px(12, dpi);
    let content_w = st.width - pad * 2;
    let btn_h = px(26, dpi);
    let close_rect = RECT { left: st.width - pad - px(28, dpi), top, right: st.width - pad, bottom: top + btn_h };
    let mut copy_rect = None;
    if let PopupState::Result { copied, .. } = &st.state {
        let label = if *copied { "已复制" } else { "复制" };
        let (bw, _) = text_size(hdc, st.fonts.button, label, px(80, dpi));
        let bw = (bw + px(22, dpi)).max(px(44, dpi));
        copy_rect = Some(RECT { left: close_rect.left - px(6, dpi) - bw, top, right: close_rect.left - px(6, dpi), bottom: top + btn_h });
    }
    let mut y = top + btn_h;
    let src_text = source_text(&st.state);
    let mut source_rect = None;
    let mut source_text_rect = None;
    if !src_text.is_empty() {
        let box_pad_x = px(12, dpi);
        let box_pad_y = px(9, dpi);
        let inner_w = (content_w - box_pad_x * 2).max(px(40, dpi));
        let (_, sh) = text_size(hdc, st.fonts.source, &src_text, inner_w);
        let inner_h = sh.min(px(18, dpi) * 4);
        let frame = RECT { left: pad, top: y + px(10, dpi), right: st.width - pad, bottom: y + px(10, dpi) + inner_h + box_pad_y * 2 };
        source_text_rect = Some(RECT { left: frame.left + box_pad_x, top: frame.top + box_pad_y, right: frame.right - box_pad_x, bottom: frame.top + box_pad_y + inner_h });
        source_rect = Some(frame);
        y = frame.bottom;
    }
    y += if source_rect.is_some() { px(12, dpi) } else { px(10, dpi) };
    let body_y = y;
    let (body_ref, _, body_font) = body_info(&st.state, &st.fonts, &st.theme);
    let body_text = body_ref.to_string();
    let (_, bh) = text_size(hdc, body_font, &body_text, content_w);
    let footer = footer_feedback(st);
    let footer_h = px(18, dpi);
    let extra = if footer.is_some() { px(8, dpi) + footer_h } else { 0 };
    let height = (body_y + bh + extra + pad).clamp(px(88, dpi), px(600, dpi));
    let footer_y = footer.as_ref().map(|_| (height - pad - footer_h).max(body_y));
    let body_bottom = footer_y.map(|fy| fy - px(6, dpi)).unwrap_or(height - pad).max(body_y + px(18, dpi));
    Layout {
        height, copy_rect, close_rect, source_rect, source_text_rect,
        body_rect: RECT { left: pad, top: body_y, right: pad + content_w, bottom: body_bottom },
        footer_y, source_text: src_text, body_text, footer,
    }
}
unsafe fn paint(hwnd: HWND, st: &AppState) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let (w, h) = (client.right, client.bottom);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem, bmp);
    let t = st.theme;
    fill(mem, &client, t.bg);
    SetBkMode(mem, TRANSPARENT);
    let layout = compute_layout(mem, st);
    let dpi = st.dpi;
    let pad = px(16, dpi);
    let header_label = match &st.state {
        PopupState::Result { translation, .. } => format!("{} → {}", lang_label(&translation.source_lang), lang_label(&translation.target_lang)),
        _ => "划词翻译".to_string(),
    };
    let header_right = layout.copy_rect.map(|r| r.left).unwrap_or(layout.close_rect.left) - px(6, dpi);
    let header_rect = RECT { left: pad, top: layout.close_rect.top, right: header_right.max(pad + px(40, dpi)), bottom: layout.close_rect.bottom };
    draw_text(mem, st.fonts.header, t.muted, &header_label, header_rect, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
    if let Some(rect) = layout.copy_rect {
        let copied = matches!(st.state, PopupState::Result { copied: true, .. });
        let (fill_c, text_c) = if copied { (t.accent, t.on_accent) }
            else if st.hover == Hover::Copy { (t.accent_soft_hover, t.accent_text) }
            else { (t.accent_soft, t.accent_text) };
        round_rect(mem, &rect, px(7, dpi), fill_c, fill_c);
        let label = if copied { "已复制" } else { "复制" };
        draw_text(mem, st.fonts.button, text_c, label, rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
    let close = layout.close_rect;
    if st.hover == Hover::Close { round_rect(mem, &close, px(7, dpi), t.hover, t.hover); }
    let close_color = if st.hover == Hover::Close { t.text } else { t.muted };
    draw_text(mem, st.fonts.button, close_color, "×", close, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    if let (Some(box_rect), Some(text_rect)) = (layout.source_rect, layout.source_text_rect) {
        round_rect(mem, &box_rect, px(8, dpi), t.surface, t.surface);
        draw_text(mem, st.fonts.source, t.source, &layout.source_text, text_rect, DT_WORDBREAK | DT_NOPREFIX);
    }
    if !layout.body_text.is_empty() {
        let (_, body_color, body_font) = body_info(&st.state, &st.fonts, &t);
        draw_text(mem, body_font, body_color, &layout.body_text, layout.body_rect, DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS);
    }
    if let (Some(fy), Some((footer_text, is_error))) = (layout.footer_y, &layout.footer) {
        let rect = RECT { left: pad, top: fy, right: pad + (st.width - pad * 2), bottom: fy + px(18, dpi) };
        draw_text(mem, st.fonts.source, if *is_error { t.error } else { t.muted }, footer_text, rect, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
    }
    if !st.dwm_round {
        stroke_round_rect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, px(10, dpi), t.border);
    }
    let _ = BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old_bmp);
    let _ = DeleteObject(bmp);
    let _ = DeleteDC(mem);
    let _ = EndPaint(hwnd, &ps);
}
unsafe fn refresh_window(hwnd: HWND, st: &mut AppState, reposition: bool) {
    if !reposition {
        let mut current = RECT::default();
        if GetWindowRect(hwnd, &mut current).is_ok() { st.pos_x = current.left; st.pos_y = current.top; }
    }
    let hdc = GetDC(hwnd);
    let layout = compute_layout(hdc, st);
    let _ = ReleaseDC(hwnd, hdc);
    let (w, h) = (st.width, layout.height);
    let margin = px(8, st.dpi);
    let min_x = st.work.left + margin;
    let max_x = (st.work.right - w - margin).max(min_x);
    let min_y = st.work.top + margin;
    let max_y = (st.work.bottom - h - margin).max(min_y);
    st.pos_x = st.pos_x.clamp(min_x, max_x);
    st.pos_y = st.pos_y.clamp(min_y, max_y);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, st.pos_x, st.pos_y, w, h, SWP_NOACTIVATE);
    if !st.dwm_round {
        let radius = px(10, st.dpi);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius * 2, radius * 2);
        let _ = SetWindowRgn(hwnd, rgn, true);
    }
    let _ = InvalidateRect(hwnd, None, true);
}
struct WorkerResult { source: String, raw_source: String, outcome: Result<Translation, String>, target: isize, eligible: bool }
unsafe fn present(state: PopupState) -> Option<(usize, u64, Settings)> {
    let prepared = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.generation += 1;
        let generation = st.generation;
        clear_replace_state(st);
        st.state = state;
        st.hover = Hover::None;
        st.tracking_mouse = false;
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi).as_bool() { st.work = mi.rcWork; }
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
    let hotkey_label = STATE.with(|c| c.borrow().as_ref().map(|st| st.settings.hotkey.to_uppercase()).unwrap_or_default());
    let popup_raw = STATE.with(|c| c.borrow().as_ref().map(|st| st.hwnd.0 as isize).unwrap_or(0));
    let (source, raw_source, target, eligible) = match text_override {
        Some(text) => (text, String::new(), 0, false),
        None => {
            let target = unsafe { GetForegroundWindow() }.0 as isize;
            match clipboard::capture_selection() {
                Some(cap) => {
                    let eligible = cap.fresh && cap.exact && target != 0 && target != popup_raw;
                    dbg_log(&format!("captured fresh={} exact={} target={} popup={} eligible={} len={}", cap.fresh, cap.exact, target, popup_raw, eligible, cap.text.len()));
                    (cap.text, cap.raw, target, eligible)
                }
                None => {
                    dbg_log("capture returned None");
                    present(PopupState::Error { source: String::new(), message: format!("未检测到选中文本\n先选中文字，再按 {hotkey_label}") });
                    return;
                }
            }
        }
    };
    let Some((hwnd_raw, generation, settings)) = present(PopupState::Loading { source: source.clone() }) else { return; };
    dbg_log(&format!("translate gen={generation}"));
    thread::spawn(move || {
        let outcome = translate(&source, &settings);
        let payload = Box::into_raw(Box::new(WorkerResult { source, raw_source, outcome, target, eligible }));
        let _ = unsafe { PostMessageW(HWND(hwnd_raw as *mut c_void), WM_APP_RESULT, WPARAM(generation as usize), LPARAM(payload as isize)) };
    });
}
unsafe fn handle_worker_result(hwnd: HWND, generation: u64, payload: *mut WorkerResult) {
    let result = *Box::from_raw(payload);
    let mut preview_lines = None;
    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else { return; };
        if st.generation != generation {
            dbg_log(&format!("stale result gen={generation} current={}", st.generation));
            return;
        }
        dbg_log(&format!("result gen={generation} ok={}", result.outcome.is_ok()));
        st.state = match result.outcome {
            Ok(translation) => {
                st.replace = replace::pending_from(result.eligible, result.target, st.hwnd.0 as isize, &result.raw_source, &translation.translated)
                    .map(ReplacePhase::Ready).unwrap_or(ReplacePhase::None);
                PopupState::Result { translation, copied: false }
            }
            Err(message) => { st.replace = ReplacePhase::None; PopupState::Error { source: result.source, message } }
        };
        if st.preview_mode { preview_lines = Some(render_lines(&st.state)); }
        refresh_window(hwnd, st, false);
    });
    if let Some(lines) = preview_lines { for line in lines { println!("{line}"); } }
}
struct ReplaceResult { generation: u64, outcome: ReplaceOutcome }
fn run_replace(pending: PendingReplace, popup_raw: isize) -> ReplaceOutcome {
    unsafe {
        let (target, popup) = (HWND(pending.target as *mut c_void), HWND(popup_raw as *mut c_void));
        let foreground = GetForegroundWindow();
        if foreground.0 != target.0 {
            if foreground.0 != popup.0 { return ReplaceOutcome::WrongForeground; }
            let _ = SetForegroundWindow(target);
            let deadline = Instant::now() + Duration::from_millis(300);
            let mut restored = false;
            while Instant::now() < deadline {
                if GetForegroundWindow().0 == target.0 { restored = true; break; }
                thread::sleep(Duration::from_millis(20));
            }
            if !restored { return ReplaceOutcome::RefocusFailed; }
        }
        clipboard::replace_selected_text(&pending.source, &pending.translated)
    }
}
unsafe fn trigger_replace() {
    let prepared = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        let pending = match (&st.state, &st.replace) {
            (PopupState::Result { .. }, ReplacePhase::Ready(p)) => p.clone(),
            _ => return None,
        };
        st.replace = ReplacePhase::InFlight(pending.clone());
        st.replace_feedback = None;
        let _ = KillTimer(st.hwnd, TIMER_FEEDBACK);
        refresh_window(st.hwnd, st, false);
        Some((pending, st.hwnd.0 as isize, st.generation, st.hwnd.0 as usize))
    });
    let Some((pending, popup_raw, generation, hwnd_raw)) = prepared else { return; };
    thread::spawn(move || {
        let outcome = run_replace(pending, popup_raw);
        let payload = Box::into_raw(Box::new(ReplaceResult { generation, outcome }));
        let _ = unsafe { PostMessageW(HWND(hwnd_raw as *mut c_void), WM_APP_REPLACE, WPARAM(0), LPARAM(payload as isize)) };
    });
}
unsafe fn handle_replace_result(hwnd: HWND, payload: *mut ReplaceResult) {
    let result = *Box::from_raw(payload);
    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else { return; };
        if st.generation != result.generation { return; }
        let phase = std::mem::replace(&mut st.replace, ReplacePhase::None);
        st.replace = replace::finish(phase, result.outcome);
        st.replace_feedback = Some(FooterFeedback { text: result.outcome.message().to_string(), is_error: result.outcome.is_error() });
        let _ = SetTimer(hwnd, TIMER_FEEDBACK, 2000, None);
        refresh_window(hwnd, st, false);
    });
}
fn message_box(text: &str, title: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (m, t) = (wide(text), wide(title));
    let m: Vec<u16> = m.into_iter().chain(std::iter::once(0)).collect();
    let t: Vec<u16> = t.into_iter().chain(std::iter::once(0)).collect();
    unsafe { MessageBoxW(HWND::default(), PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), style) }
}
unsafe fn show_update_message(text: &str, style: MESSAGEBOX_STYLE) { message_box(text, "划词翻译更新", style); }
unsafe fn prompt_update(info: &UpdateInfo) {
    let text = format!("发现新版本 v{}（当前 v{}）\n\n是否立即下载并更新？\n更新完成后程序会自动重启。", info.version, update::CURRENT_VERSION);
    if message_box(&text, "划词翻译更新", MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST) == IDYES {
        start_update_install(info.clone());
    }
}
unsafe fn start_update_check(manual: bool) {
    enum Action { None, Prompt(UpdateInfo), Spawn(usize, Settings) }
    let action = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else { return Action::None; };
        match &st.update {
            UpdateState::Checking { .. } | UpdateState::Updating(_) => Action::None,
            UpdateState::Available(info) => if manual { Action::Prompt(info.clone()) } else { Action::None },
            UpdateState::Idle => { st.update = UpdateState::Checking { manual }; Action::Spawn(st.hwnd.0 as usize, st.settings.clone()) }
        }
    });
    match action {
        Action::None => {}
        Action::Prompt(info) => prompt_update(&info),
        Action::Spawn(hwnd_raw, settings) => {
            thread::spawn(move || {
                let outcome = update::check_for_update(&settings);
                match &outcome {
                    Ok(Some(info)) => dbg_log(&format!("update check: available {}", info.tag)),
                    Ok(None) => dbg_log("update check: up to date"),
                    Err(e) => dbg_log(&format!("update check failed: {e}")),
                }
                let payload = Box::into_raw(Box::new(UpdateEvent::Checked { manual, outcome }));
                let _ = unsafe { PostMessageW(HWND(hwnd_raw as *mut c_void), WM_APP_UPDATE, WPARAM(0), LPARAM(payload as isize)) };
            });
        }
    }
}
unsafe fn start_update_install(info: UpdateInfo) {
    let prepared = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if !matches!(st.update, UpdateState::Available(_)) { return None; }
        st.update = UpdateState::Updating(info.clone());
        Some((st.hwnd.0 as usize, st.settings.clone()))
    });
    let Some((hwnd_raw, settings)) = prepared else { return; };
    thread::spawn(move || {
        let outcome = update::install_update(&info, &settings);
        match &outcome {
            Ok(()) => dbg_log(&format!("update installed {}", info.tag)),
            Err(e) => dbg_log(&format!("update install failed: {e}")),
        }
        let payload = Box::into_raw(Box::new(UpdateEvent::Installed { info, outcome }));
        let _ = unsafe { PostMessageW(HWND(hwnd_raw as *mut c_void), WM_APP_UPDATE, WPARAM(0), LPARAM(payload as isize)) };
    });
}
unsafe fn handle_update_event(hwnd: HWND, payload: *mut UpdateEvent) {
    let event = *Box::from_raw(payload);
    enum Action { None, Prompt(UpdateInfo), Info(String), Error(String), Quit }
    let action = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else { return Action::None; };
        match event {
            UpdateEvent::Checked { manual, outcome } => match outcome {
                Ok(Some(info)) => { st.update = UpdateState::Available(info.clone()); Action::Prompt(info) }
                Ok(None) => {
                    st.update = UpdateState::Idle;
                    if manual { Action::Info(format!("当前已是最新版本 v{}", update::CURRENT_VERSION)) } else { dbg_log("update check: already latest"); Action::None }
                }
                Err(e) => {
                    st.update = UpdateState::Idle;
                    if manual { Action::Error(format!("检查更新失败：{e}")) } else { dbg_log(&format!("update check failed: {e}")); Action::None }
                }
            },
            UpdateEvent::Installed { info, outcome } => match outcome {
                Ok(()) => Action::Quit,
                Err(e) => { st.update = UpdateState::Available(info); Action::Error(format!("更新失败：{e}")) }
            },
        }
    });
    match action {
        Action::None => {}
        Action::Prompt(info) => prompt_update(&info),
        Action::Info(text) => show_update_message(&text, MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST),
        Action::Error(text) => show_update_message(&text, MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST),
        Action::Quit => { let _ = DestroyWindow(hwnd); }
    }
}
unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return; };
    let append = |flags: MENU_ITEM_FLAGS, id: u32, text: &str| {
        let buf: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(buf.as_ptr()));
    };
    let update_state = STATE.with(|c| c.borrow().as_ref().map(|st| st.update.clone()));
    append(MF_STRING, MENU_TRANSLATE, "翻译选中文本");
    match update_state {
        Some(UpdateState::Available(info)) => append(MF_STRING, MENU_INSTALL_UPDATE, &format!("发现新版本 {}，点击更新", info.tag)),
        Some(UpdateState::Updating(info)) => append(MF_STRING | MF_GRAYED, MENU_INSTALL_UPDATE, &format!("正在更新到 {}...", info.tag)),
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
fn lparam_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xFFFF) as u16 as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32 }
}
enum ClickAction { Close, Copy, Drag }
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == taskbar_created_message() {
        let info = STATE.with(|c| c.borrow().as_ref().filter(|st| !st.preview_mode).map(|st| (st.hwnd.0 as usize, st.settings.hotkey.clone())));
        if let Some((raw, hotkey)) = info {
            if tray::add_icon(raw as isize, &hotkey).is_ok() {
                STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() { st.tray_added = true; });
            }
        }
        return LRESULT(0);
    }
    match msg {
        WM_PAINT => {
            STATE.with(|c| if let Some(st) = c.borrow().as_ref() { if st.hwnd == hwnd { paint(hwnd, st); } });
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            let hover = STATE.with(|c| c.borrow().as_ref().is_some_and(|st| st.hover != Hover::None));
            let cursor = LoadCursorW(HINSTANCE::default(), if hover { IDC_HAND } else { IDC_ARROW }).unwrap_or_default();
            let _ = SetCursor(cursor);
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            STATE.with(|c| {
                let mut borrow = c.borrow_mut();
                let Some(st) = borrow.as_mut() else { return; };
                if st.state == PopupState::Hidden { return; }
                let hdc = GetDC(hwnd);
                let layout = compute_layout(hdc, st);
                let _ = ReleaseDC(hwnd, hdc);
                let hover = layout.hover_at(lparam_point(lparam));
                if hover != st.hover {
                    st.hover = hover;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                if !st.tracking_mouse {
                    st.tracking_mouse = true;
                    let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tme);
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() {
                st.tracking_mouse = false;
                if st.hover != Hover::None {
                    st.hover = Hover::None;
                    let _ = InvalidateRect(hwnd, None, false);
                }
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if theme::is_theme_change(lparam) {
                let t = theme::current();
                let dwm = theme::decorate_popup(hwnd, &t);
                STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() {
                    if st.hwnd == hwnd {
                        st.theme = t;
                        st.dwm_round = dwm;
                        refresh_window(hwnd, st, false);
                    }
                });
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            dbg_log(&format!("WM_HOTKEY id={}", wparam.0));
            if wparam.0 as i32 == HOTKEY_ID { start_translation(None); }
            else if wparam.0 as i32 == REPLACE_HOTKEY_ID { trigger_replace(); }
            LRESULT(0)
        }
        crate::tray::WM_TRAY => {
            let event = (lparam.0 as u32) & 0xFFFF;
            if event == WM_LBUTTONDBLCLK { start_translation(None); }
            else if event == WM_RBUTTONUP { show_tray_menu(hwnd); }
            LRESULT(0)
        }
        WM_APP_RESULT => { handle_worker_result(hwnd, wparam.0 as u64, lparam.0 as *mut WorkerResult); LRESULT(0) }
        WM_APP_REPLACE => { handle_replace_result(hwnd, lparam.0 as *mut ReplaceResult); LRESULT(0) }
        WM_APP_UPDATE => { handle_update_event(hwnd, lparam.0 as *mut UpdateEvent); LRESULT(0) }
        WM_COMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFFF;
            if cmd == MENU_TRANSLATE { start_translation(None); }
            else if cmd == MENU_CHECK_UPDATE { start_update_check(true); }
            else if cmd == MENU_INSTALL_UPDATE {
                let info = STATE.with(|c| c.borrow().as_ref().and_then(|st| match &st.update { UpdateState::Available(i) => Some(i.clone()), _ => None }));
                if let Some(info) = info { start_update_install(info); }
            } else if cmd == MENU_SETTINGS {
                let raw = STATE.with(|c| c.borrow().as_ref().map(|st| st.hwnd.0 as usize));
                if let Some(raw) = raw { settings::open(HWND(raw as *mut c_void)); }
            } else if cmd == MENU_QUIT { let _ = DestroyWindow(hwnd); }
            LRESULT(0)
        }
        WM_TIMER => {
            let id = wparam.0;
            if id == TIMER_COPIED {
                STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() {
                    if let PopupState::Result { copied, .. } = &mut st.state { *copied = false; }
                    let _ = KillTimer(st.hwnd, TIMER_COPIED);
                    refresh_window(st.hwnd, st, false);
                });
            } else if id == TIMER_FEEDBACK {
                STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() {
                    st.replace_feedback = None;
                    let _ = KillTimer(st.hwnd, TIMER_FEEDBACK);
                    refresh_window(st.hwnd, st, false);
                });
            } else if id == TIMER_PREVIEW_QUIT {
                let _ = KillTimer(hwnd, TIMER_PREVIEW_QUIT);
                let _ = DestroyWindow(hwnd);
            } else if id == TIMER_UPDATE_START {
                let _ = KillTimer(hwnd, TIMER_UPDATE_START);
                let _ = SetTimer(hwnd, TIMER_UPDATE_PERIODIC, UPDATE_INTERVAL_MS, None);
                start_update_check(false);
            } else if id == TIMER_UPDATE_PERIODIC { start_update_check(false); }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let action = STATE.with(|cell| -> Option<ClickAction> {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                if st.state == PopupState::Hidden { return None; }
                let pt = lparam_point(lparam);
                let hdc = GetDC(hwnd);
                let layout = compute_layout(hdc, st);
                let _ = ReleaseDC(hwnd, hdc);
                let inside = |r: &RECT| pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom;
                if inside(&layout.close_rect) {
                    clear_replace_state(st);
                    st.state = PopupState::Hidden;
                    Some(ClickAction::Close)
                } else if let Some(copy_rect) = layout.copy_rect {
                    if inside(&copy_rect) {
                        if let PopupState::Result { translation, copied } = &mut st.state {
                            clipboard::write_text(&translation.translated);
                            *copied = true;
                            Some(ClickAction::Copy)
                        } else { None }
                    } else { Some(ClickAction::Drag) }
                } else { Some(ClickAction::Drag) }
            });
            match action {
                Some(ClickAction::Close) => STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() {
                    clear_replace_state(st);
                    let _ = ShowWindow(st.hwnd, SW_HIDE);
                }),
                Some(ClickAction::Copy) => STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() {
                    let _ = SetTimer(hwnd, TIMER_COPIED, 1200, None);
                    refresh_window(st.hwnd, st, false);
                }),
                Some(ClickAction::Drag) => drag_window(hwnd),
                None => return DefWindowProcW(hwnd, msg, wparam, lparam),
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == 0x1B {
                STATE.with(|c| if let Some(st) = c.borrow_mut().as_mut() {
                    clear_replace_state(st);
                    st.state = PopupState::Hidden;
                    let _ = ShowWindow(st.hwnd, SW_HIDE);
                });
                LRESULT(0)
            } else { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DESTROY => { PostQuitMessage(0); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
unsafe fn drag_window(hwnd: HWND) {
    let _ = ReleaseCapture();
    let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
}
unsafe fn message_loop() {
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
unsafe fn create_popup(settings: Settings, preview_mode: bool, mutex: Option<HANDLE>) -> Result<HWND, String> {
    let instance = GetModuleHandleW(None).unwrap_or_default();
    let (class_name, title) = (wide_z("FloatTransPopup"), wide_z("划词翻译"));
    let wc = WNDCLASSW {
        style: WNDCLASS_STYLES(0x00020000 | 0x0002 | 0x0001), lpfnWndProc: Some(wndproc),
        hInstance: HINSTANCE::from(instance), hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        hbrBackground: HBRUSH::default(), lpszClassName: PCWSTR(class_name.as_ptr()), ..Default::default()
    };
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, PCWSTR(class_name.as_ptr()), PCWSTR(title.as_ptr()), WS_POPUP, 0, 0, px(420, 96), px(120, 96), HWND::default(), None, HINSTANCE::from(instance), None)
        .map_err(|e| format!("无法创建浮窗：{e}"))?;
    let dpi = GetDpiForWindow(hwnd);
    let dpi = if dpi == 0 { 96 } else { dpi };
    let t = theme::current();
    let dwm_round = theme::decorate_popup(hwnd, &t);
    STATE.with(|cell| *cell.borrow_mut() = Some(AppState {
        hwnd, settings, state: PopupState::Hidden, generation: 0, dpi, width: px(420, dpi), pos_x: 0, pos_y: 0,
        work: RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, fonts: Fonts::create(dpi), tray_added: false,
        preview_mode, replace: ReplacePhase::None, replace_feedback: None, update: UpdateState::Idle, _mutex: mutex,
        theme: t, hover: Hover::None, tracking_mouse: false, dwm_round, hotkeys_suspended: false,
    }));
    Ok(hwnd)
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
    let msg = format!("{error}\n请在 %USERPROFILE%\\.float-trans\\config.json 修改 {field}。");
    message_box(&msg, "划词翻译", MB_OK | MB_ICONERROR);
}
pub fn run(settings: Settings) -> Result<(), String> {
    dbg_log(&format!("run start hotkey={} replace_hotkey={}", settings.hotkey, settings.replace_hotkey));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex_name: Vec<u16> = MUTEX_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        let mutex = match CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) {
            Ok(h) => h,
            Err(e) => return Err(format!("无法初始化单实例锁：{e}")),
        };
        if GetLastError() == ERROR_ALREADY_EXISTS { let _ = CloseHandle(mutex); return Ok(()); }
        let hwnd = match create_popup(settings.clone(), false, Some(mutex)) {
            Ok(h) => h,
            Err(e) => { let _ = CloseHandle(mutex); return Err(e); }
        };
        for (id, spec, field) in [(HOTKEY_ID, &settings.hotkey, "hotkey"), (REPLACE_HOTKEY_ID, &settings.replace_hotkey, "replace_hotkey")] {
            if let Err(e) = hotkey::register(id, spec, hwnd) {
                dbg_log(&format!("register failed: {e}"));
                if id == REPLACE_HOTKEY_ID { hotkey::unregister(HOTKEY_ID, hwnd); }
                show_hotkey_error(&e, field);
                let _ = DestroyWindow(hwnd);
                STATE.with(|cell| *cell.borrow_mut() = None);
                return Err(e);
            }
        }
        let tray_ok = tray::add_icon(hwnd.0 as isize, &settings.hotkey).is_ok();
        dbg_log(&format!("hotkey registered={} tray={tray_ok}", settings.hotkey));
        STATE.with(|cell| if let Some(st) = cell.borrow_mut().as_mut() { st.tray_added = tray_ok; });
        update::cleanup_backup();
        let _ = SetTimer(hwnd, TIMER_UPDATE_START, UPDATE_CHECK_DELAY_MS, None);
        message_loop();
        cleanup_after_loop();
        Ok(())
    }
}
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
    STATE.with(|cell| cell.borrow().as_ref().map(|st| st.settings.clone()).unwrap_or_default())
}
fn register_hotkeys(hwnd: HWND, settings: &Settings) -> Result<(), String> {
    hotkey::register(HOTKEY_ID, &settings.hotkey, hwnd)?;
    if let Err(e) = hotkey::register(REPLACE_HOTKEY_ID, &settings.replace_hotkey, hwnd) {
        hotkey::unregister(HOTKEY_ID, hwnd);
        return Err(e);
    }
    Ok(())
}
/// The settings window records key presses in its hotkey fields, so the app's own global hotkeys are
/// unregistered while it is open; otherwise pressing a currently registered combination would trigger
/// the hotkey instead of reaching the field.
pub(crate) fn set_settings_window_open(open: bool) {
    let info = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        if st.hotkeys_suspended == open { return None; }
        st.hotkeys_suspended = open;
        Some((st.hwnd, st.settings.clone()))
    });
    let Some((hwnd, settings)) = info else { return; };
    if open {
        hotkey::unregister(HOTKEY_ID, hwnd);
        hotkey::unregister(REPLACE_HOTKEY_ID, hwnd);
    } else if let Err(e) = register_hotkeys(hwnd, &settings) {
        dbg_log(&format!("resume hotkeys failed: {e}"));
        message_box(&format!("{e}\n请在设置中重新选择快捷键。"), "划词翻译", MB_OK | MB_ICONERROR);
    }
}
pub(crate) fn apply_settings(new_settings: Settings) -> Result<(), String> {
    let (hwnd, old, suspended) = STATE.with(|cell| {
        let borrow = cell.borrow();
        let st = borrow.as_ref().ok_or_else(|| "应用尚未初始化".to_string())?;
        Ok::<_, String>((st.hwnd, st.settings.clone(), st.hotkeys_suspended))
    })?;
    if suspended {
        register_hotkeys(hwnd, &new_settings)?;
        hotkey::unregister(HOTKEY_ID, hwnd);
        hotkey::unregister(REPLACE_HOTKEY_ID, hwnd);
    }
    let translate_changed = new_settings.hotkey != old.hotkey;
    let replace_changed = new_settings.replace_hotkey != old.replace_hotkey;
    if !suspended && translate_changed { hotkey::unregister(HOTKEY_ID, hwnd); }
    if !suspended && replace_changed { hotkey::unregister(REPLACE_HOTKEY_ID, hwnd); }
    if !suspended && translate_changed {
        if let Err(e) = hotkey::register(HOTKEY_ID, &new_settings.hotkey, hwnd) {
            let _ = hotkey::register(HOTKEY_ID, &old.hotkey, hwnd);
            if replace_changed { let _ = hotkey::register(REPLACE_HOTKEY_ID, &old.replace_hotkey, hwnd); }
            return Err(e);
        }
    }
    if !suspended && replace_changed {
        if let Err(e) = hotkey::register(REPLACE_HOTKEY_ID, &new_settings.replace_hotkey, hwnd) {
            if translate_changed {
                hotkey::unregister(HOTKEY_ID, hwnd);
                let _ = hotkey::register(HOTKEY_ID, &old.hotkey, hwnd);
            }
            let _ = hotkey::register(REPLACE_HOTKEY_ID, &old.replace_hotkey, hwnd);
            return Err(e);
        }
    }
    crate::config::save_settings(&crate::config::default_config_path(), &new_settings)?;
    STATE.with(|cell| if let Some(st) = cell.borrow_mut().as_mut() { st.settings = new_settings.clone(); });
    tray::update_tip(hwnd.0 as isize, &new_settings.hotkey);
    Ok(())
}
