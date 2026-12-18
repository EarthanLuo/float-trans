use std::ffi::c_void;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::PWSTR;
use windows::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows::Win32::Networking::WinHttp::{WinHttpGetIEProxyConfigForCurrentUser, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn status_text(status: u32) -> String {
    match status {
        301 | 302 | 303 | 307 | 308 => "翻译服务发生重定向".to_string(),
        400 => "翻译请求无效".to_string(),
        403 => "翻译服务拒绝访问".to_string(),
        404 => "翻译服务地址不存在".to_string(),
        429 => "翻译请求过于频繁，请稍后再试".to_string(),
        500..=599 => format!("翻译服务暂时不可用（HTTP {status}）"),
        _ => format!("翻译请求失败（HTTP {status}）"),
    }
}
fn system_proxy() -> Option<String> {
    unsafe {
        let mut cfg = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        if WinHttpGetIEProxyConfigForCurrentUser(&mut cfg).is_err() { return None; }
        let read = |ptr: PWSTR| -> Option<String> {
            if ptr.is_null() { return None; }
            let mut len = 0usize;
            while *ptr.0.add(len) != 0 && len < 2048 { len += 1; }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr.0, len));
            let t = text.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let result = read(cfg.lpszProxy);
        for ptr in [cfg.lpszAutoConfigUrl, cfg.lpszProxy, cfg.lpszProxyBypass] {
            if !ptr.is_null() { let _ = GlobalFree(HGLOBAL(ptr.0 as *mut c_void)); }
        }
        result
    }
}
fn normalize_proxy(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() { return None; }
    let chosen = if raw.contains('=') {
        let pick = |name: &str| raw.split(';').filter_map(|p| p.split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v);
        pick("https").or_else(|| pick("http")).unwrap_or("")
    } else { raw };
    let s = chosen.trim().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
    (!s.is_empty()).then(|| s.to_string())
}
fn resolve_proxy(configured: &str) -> Option<String> {
    if let Some(p) = normalize_proxy(configured) { return Some(p); }
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(v) = std::env::var(key) { if let Some(p) = normalize_proxy(&v) { return Some(p); } }
    }
    system_proxy().and_then(|p| normalize_proxy(&p))
}
fn max_time(timeout_ms: u32) -> String { format!("{:.1}", timeout_ms as f64 / 1000.0) }
fn add_proxy(cmd: &mut Command, proxy: &str) {
    if let Some(p) = resolve_proxy(proxy) { cmd.arg("--proxy").arg(format!("http://{p}")); }
}
fn exec_stdin(mut cmd: Command, text: &str) -> Result<Output, String> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| format!("无法启动系统 curl.exe：{e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).map_err(|e| format!("无法发送翻译请求：{e}"))?;
    }
    child.wait_with_output().map_err(|e| format!("等待翻译响应失败：{e}"))
}
fn finish_output(output: Output) -> Result<String, String> {
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.contains("timed out") || detail.contains("(28)") { return Err("翻译请求超时，请检查网络或代理".to_string()); }
        if detail.is_empty() { return Err(format!("翻译请求失败（curl 退出码 {:?}）", output.status.code())); }
        return Err(format!("网络请求失败：{detail}"));
    }
    let stdout = String::from_utf8(output.stdout).map_err(|_| "翻译响应不是有效的 UTF-8".to_string())?;
    let (body, status) = stdout.rsplit_once('\n').ok_or_else(|| "翻译服务返回了空响应".to_string())?;
    let status: u32 = status.trim().parse().map_err(|_| "无法读取翻译服务状态".to_string())?;
    if status != 200 { return Err(status_text(status)); }
    if body.trim().is_empty() { return Err("翻译服务返回了空响应".to_string()); }
    Ok(body.to_string())
}
pub fn http_get(url: &str, text: &str, timeout_ms: u32, proxy: &str) -> Result<String, String> {
    if timeout_ms == 0 { return Err("超时时间必须大于 0".to_string()); }
    if !url.starts_with("https://") { return Err("翻译地址必须使用 HTTPS".to_string()); }
    let mut cmd = Command::new("curl.exe");
    cmd.arg("-sS").arg("--max-time").arg(max_time(timeout_ms)).arg("--get").arg("--data-urlencode").arg("q@-")
        .arg("-A").arg(BROWSER_UA)
        .arg("-H").arg("Accept: */*")
        .arg("-H").arg("Accept-Language: zh-CN,zh;q=0.9,en;q=0.8")
        .arg("--write-out").arg("\n%{http_code}").arg(url);
    add_proxy(&mut cmd, proxy);
    finish_output(exec_stdin(cmd, text)?)
}
fn update_user_agent() -> String { format!("float-trans/{}", env!("CARGO_PKG_VERSION")) }
pub fn http_get_effective_url(url: &str, timeout_ms: u32, proxy: &str) -> Result<String, String> {
    if timeout_ms == 0 { return Err("超时时间必须大于 0".to_string()); }
    if !url.starts_with("https://") { return Err("更新地址必须使用 HTTPS".to_string()); }
    let mut cmd = Command::new("curl.exe");
    cmd.arg("-sS").arg("-L").arg("--max-time").arg(max_time(timeout_ms)).arg("-A").arg(update_user_agent())
        .arg("-o").arg("NUL").arg("--write-out").arg("%{url_effective}\n%{http_code}").arg(url)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
    add_proxy(&mut cmd, proxy);
    let output = cmd.output().map_err(|e| format!("无法启动系统 curl.exe：{e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.contains("timed out") || detail.contains("(28)") { return Err("检查更新超时，请检查网络或代理".to_string()); }
        if detail.is_empty() { return Err(format!("检查更新失败（curl 退出码 {:?}）", output.status.code())); }
        return Err(format!("检查更新失败：{detail}"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (effective, status) = stdout.rsplit_once('\n').ok_or_else(|| "检查更新失败：响应为空".to_string())?;
    let effective = effective.trim();
    let status: u32 = status.trim().parse().map_err(|_| "检查更新失败：无法读取响应状态".to_string())?;
    if status == 404 { return Err("未找到可用的 GitHub Release".to_string()); }
    if status != 200 { return Err(format!("检查更新失败（HTTP {status}）")); }
    if effective.is_empty() { return Err("检查更新失败：无法确定最新版本地址".to_string()); }
    Ok(effective.to_string())
}
pub fn http_download(url: &str, dest: &Path, timeout_ms: u32, proxy: &str) -> Result<(), String> {
    if timeout_ms == 0 { return Err("超时时间必须大于 0".to_string()); }
    if !url.starts_with("https://") { return Err("更新地址必须使用 HTTPS".to_string()); }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建更新目录 {}：{e}", parent.display()))?;
    }
    let _ = std::fs::remove_file(dest);
    let mut cmd = Command::new("curl.exe");
    cmd.arg("-sS").arg("-L").arg("--fail").arg("--max-time").arg(max_time(timeout_ms)).arg("-A").arg(update_user_agent())
        .arg("-o").arg(dest).arg(url).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
    add_proxy(&mut cmd, proxy);
    let output = cmd.output().map_err(|e| format!("无法启动系统 curl.exe：{e}"))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(dest);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.contains("timed out") || detail.contains("(28)") { return Err("下载更新超时，请检查网络或代理".to_string()); }
        if detail.is_empty() { return Err(format!("下载更新失败（curl 退出码 {:?}）", output.status.code())); }
        return Err(format!("下载更新失败：{detail}"));
    }
    if std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0) == 0 {
        let _ = std::fs::remove_file(dest);
        return Err("下载更新失败：文件为空".to_string());
    }
    Ok(())
}

#[derive(Clone)]
struct BingSession { cookie: String, key: String, token: String, ig: String, fetched: Instant }
static BING_CACHE: OnceLock<Mutex<Option<BingSession>>> = OnceLock::new();
static BING_COOKIE_SEQ: AtomicU64 = AtomicU64::new(0);
fn bing_cache() -> &'static Mutex<Option<BingSession>> { BING_CACHE.get_or_init(|| Mutex::new(None)) }
fn extract_bing_session(html: &str) -> Result<(String, String, String), String> {
    let rest = &html[html.find("params_AbusePreventionHelper").ok_or_else(|| "Bing 翻译服务页面缺少令牌".to_string())?..];
    let open = rest.find('[').ok_or_else(|| "Bing 翻译服务令牌格式异常".to_string())?;
    let close = rest.find(']').ok_or_else(|| "Bing 翻译服务令牌格式异常".to_string())?;
    if close <= open { return Err("Bing 翻译服务令牌格式异常".to_string()); }
    let mut parts = rest[open + 1..close].split(',');
    let clean = |v: Option<&str>| v.unwrap_or("").trim().trim_matches('"').to_string();
    let (key, token) = (clean(parts.next()), clean(parts.next()));
    let ig = html.find("IG:\"").and_then(|i| {
        let rest = &html[i + 4..];
        rest.find('"').map(|j| rest[..j].to_string())
    }).ok_or_else(|| "Bing 翻译服务缺少 IG 参数".to_string())?;
    if key.is_empty() || token.is_empty() || ig.is_empty() { return Err("Bing 翻译服务令牌格式异常".to_string()); }
    Ok((key, token, ig))
}
fn read_bing_cookies(path: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(path) else { return String::new(); };
    let mut cookies = Vec::new();
    for raw in text.lines() {
        let line = raw.strip_prefix("#HttpOnly_").unwrap_or(raw);
        if line.is_empty() || line.starts_with('#') { continue; }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 7 && parts[0].contains("bing.com") { cookies.push(format!("{}={}", parts[5], parts[6])); }
    }
    cookies.join("; ")
}
fn fetch_bing_session(timeout_ms: u32, proxy: &str) -> Result<BingSession, String> {
    let cookie_path = std::env::temp_dir().join(format!("float-trans-bing-{}-{}.cookies", std::process::id(), BING_COOKIE_SEQ.fetch_add(1, Ordering::Relaxed)));
    let mut cmd = Command::new("curl.exe");
    cmd.arg("-sS").arg("--compressed").arg("--max-time").arg(max_time(timeout_ms)).arg("-A").arg(BROWSER_UA)
        .arg("-c").arg(&cookie_path).arg("-H").arg("Accept-Language: zh-CN,zh;q=0.9,en;q=0.8")
        .arg("--write-out").arg("\n%{http_code}").arg("https://www.bing.com/translator")
        .stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
    add_proxy(&mut cmd, proxy);
    let output = cmd.output().map_err(|e| format!("无法启动系统 curl.exe：{e}"))?;
    let cookie = read_bing_cookies(&cookie_path);
    let _ = std::fs::remove_file(&cookie_path);
    let html = finish_output(output)?;
    let (key, token, ig) = extract_bing_session(&html)?;
    Ok(BingSession { cookie, key, token, ig, fetched: Instant::now() })
}
fn post_bing_text(session: &BingSession, text: &str, target_lang: &str, timeout_ms: u32, proxy: &str) -> Result<String, String> {
    let url = format!("https://www.bing.com/ttranslatev3?isVertical=1&&IG={}&IID=translator.5028.1", session.ig);
    let mut cmd = Command::new("curl.exe");
    cmd.arg("-sS").arg("--compressed").arg("--max-time").arg(max_time(timeout_ms)).arg("-A").arg(BROWSER_UA)
        .arg("-H").arg("Referer: https://www.bing.com/translator").arg("-H").arg("Origin: https://www.bing.com");
    if !session.cookie.is_empty() { cmd.arg("-H").arg(format!("Cookie: {}", session.cookie)); }
    cmd.arg("-X").arg("POST").arg("--data-urlencode").arg("fromLang=auto-detect")
        .arg("--data-urlencode").arg("text@-").arg("--data-urlencode").arg(format!("to={target_lang}"))
        .arg("--data-urlencode").arg(format!("token={}", session.token)).arg("--data-urlencode").arg(format!("key={}", session.key))
        .arg("--write-out").arg("\n%{http_code}").arg(&url);
    add_proxy(&mut cmd, proxy);
    finish_output(exec_stdin(cmd, text)?)
}
pub fn bing_translate_body(text: &str, target_lang: &str, timeout_ms: u32, proxy: &str) -> Result<String, String> {
    if timeout_ms == 0 { return Err("超时时间必须大于 0".to_string()); }
    let cached = {
        let mut guard = bing_cache().lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(s) if s.fetched.elapsed() < Duration::from_secs(25 * 60) => Some(s.clone()),
            _ => { *guard = None; None }
        }
    };
    let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
    let session = match cached {
        Some(s) => s,
        None => {
            let s = fetch_bing_session(timeout_ms, proxy)?;
            *bing_cache().lock().unwrap_or_else(|e| e.into_inner()) = Some(s.clone());
            s
        }
    };
    let remaining = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
    if remaining < 100 { return Err("翻译请求超时，请检查网络或代理".to_string()); }
    match post_bing_text(&session, text, target_lang, remaining, proxy) {
        Ok(body) => Ok(body),
        Err(e) => {
            if !e.contains("超时") && !e.contains("网络") {
                *bing_cache().lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            Err(e)
        }
    }
}
