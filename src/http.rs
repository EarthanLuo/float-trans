use std::ffi::c_void;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use windows::core::PWSTR;
use windows::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WinHttpGetIEProxyConfigForCurrentUser,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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

unsafe fn pwstr_to_string(ptr: PWSTR) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.0.add(len) != 0 && len < 2048 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr.0, len);
        let text = String::from_utf16_lossy(slice);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

fn system_proxy() -> Option<String> {
    unsafe {
        let mut cfg = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        if WinHttpGetIEProxyConfigForCurrentUser(&mut cfg).is_err() {
            return None;
        }
        let result = pwstr_to_string(cfg.lpszProxy);
        for ptr in [cfg.lpszAutoConfigUrl, cfg.lpszProxy, cfg.lpszProxyBypass] {
            if !ptr.is_null() {
                let _ = GlobalFree(HGLOBAL(ptr.0 as *mut c_void));
            }
        }
        result
    }
}

fn normalize_proxy(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let chosen = if raw.contains('=') {
        raw.split(';')
            .filter_map(|part| part.split_once('='))
            .find(|(scheme, _)| scheme.eq_ignore_ascii_case("https"))
            .or_else(|| {
                raw.split(';')
                    .filter_map(|part| part.split_once('='))
                    .find(|(scheme, _)| scheme.eq_ignore_ascii_case("http"))
            })
            .map(|(_, value)| value)
            .unwrap_or("")
    } else {
        raw
    };
    let trimmed = chosen
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn resolve_proxy(configured: &str) -> Option<String> {
    if let Some(p) = normalize_proxy(configured) {
        return Some(p);
    }
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(value) = std::env::var(key) {
            if let Some(p) = normalize_proxy(&value) {
                return Some(p);
            }
        }
    }
    system_proxy().and_then(|p| normalize_proxy(&p))
}

/// Blocking HTTPS GET through the system curl.exe (Windows 10 1803+).
/// `text` is sent as the `q` query parameter on stdin, so long selections stay off the command line.
pub fn http_get(url: &str, text: &str, timeout_ms: u32, proxy: &str) -> Result<String, String> {
    if timeout_ms == 0 {
        return Err("超时时间必须大于 0".to_string());
    }
    if !url.starts_with("https://") {
        return Err("翻译地址必须使用 HTTPS".to_string());
    }
    let max_time = format!("{:.1}", timeout_ms as f64 / 1000.0);
    let mut cmd = Command::new("curl.exe");
    cmd.arg("-sS")
        .arg("--max-time")
        .arg(&max_time)
        .arg("--get")
        .arg("--data-urlencode")
        .arg("q@-")
        .arg("-A")
        .arg("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .arg("-H")
        .arg("Accept: */*")
        .arg("-H")
        .arg("Accept-Language: zh-CN,zh;q=0.9,en;q=0.8")
        .arg("--write-out")
        .arg("\n%{http_code}")
        .arg(url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(proxy) = resolve_proxy(proxy) {
        cmd.arg("--proxy").arg(format!("http://{proxy}"));
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动系统 curl.exe：{e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("无法发送翻译请求：{e}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待翻译响应失败：{e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.contains("timed out") || detail.contains("(28)") {
            return Err("翻译请求超时，请检查网络或代理".to_string());
        }
        if detail.is_empty() {
            return Err(format!("翻译请求失败（curl 退出码 {:?}）", output.status.code()));
        }
        return Err(format!("网络请求失败：{detail}"));
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|_| "翻译响应不是有效的 UTF-8".to_string())?;
    let (body, status) = stdout
        .rsplit_once('\n')
        .ok_or_else(|| "翻译服务返回了空响应".to_string())?;
    let status: u32 = status
        .trim()
        .parse()
        .map_err(|_| "无法读取翻译服务状态".to_string())?;
    if status != 200 {
        return Err(status_text(status));
    }
    if body.trim().is_empty() {
        return Err("翻译服务返回了空响应".to_string());
    }
    Ok(body.to_string())
}
