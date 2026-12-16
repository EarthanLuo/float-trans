use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Global hotkey, e.g. "ctrl+alt+t".
    pub hotkey: String,
    /// Hotkey that replaces the original selection with the translation, e.g. "ctrl+alt+g".
    pub replace_hotkey: String,
    /// "auto": Chinese text -> English, everything else -> zh-CN. Or an explicit code like "en", "zh-CN".
    pub target_lang: String,
    /// WinHTTP resolve/connect/send/receive timeout in milliseconds.
    pub timeout_ms: u32,
    /// Optional proxy like "127.0.0.1:8000". Empty means use HTTPS_PROXY/HTTP_PROXY env or automatic proxy.
    pub proxy: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+alt+q".into(),
            replace_hotkey: "ctrl+alt+g".into(),
            target_lang: "auto".into(),
            timeout_ms: 8000,
            proxy: String::new(),
        }
    }
}

/// `%USERPROFILE%\.float-trans\config.json`
pub fn default_config_path() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".float-trans").join("config.json")
}

/// Missing file yields defaults. Malformed JSON is an error naming the path.
pub fn load_settings(path: &Path) -> Result<Settings, String> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("无法读取配置文件 {}：{e}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|e| format!("配置文件 {} 解析失败：{e}", path.display()))
}

/// Write `settings` if no config file exists yet, so the user can edit it.
pub fn ensure_config_file(path: &Path, settings: &Settings) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    save_settings(path, settings)
}

pub fn save_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    crate::hotkey::validate_distinct(&settings.hotkey, &settings.replace_hotkey)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建配置目录 {}：{e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("无法序列化配置：{e}"))?;
    std::fs::write(path, json)
        .map_err(|e| format!("无法写入配置文件 {}：{e}", path.display()))
}

/// Accepts an empty value, a bare port such as `8000`, or `host:port`.
/// A bare port expands to `127.0.0.1:<port>`.
pub fn normalize_proxy_input(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let stripped = trimmed
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    if stripped.is_empty() {
        return Ok(String::new());
    }
    if stripped.chars().all(|c| c.is_ascii_digit()) {
        let port: u16 = stripped
            .parse()
            .map_err(|_| "代理端口无效：请填写 1 到 65535 之间的端口".to_string())?;
        if port == 0 {
            return Err("代理端口无效：请填写 1 到 65535 之间的端口".to_string());
        }
        return Ok(format!("127.0.0.1:{port}"));
    }
    let Some((host, port_text)) = stripped.rsplit_once(':') else {
        return Err(
            "代理格式无效：请填写端口（如 8000）或 host:port（如 127.0.0.1:8000）".to_string(),
        );
    };
    if host.is_empty() || host.chars().any(char::is_whitespace) || port_text.is_empty() {
        return Err(
            "代理格式无效：请填写端口（如 8000）或 host:port（如 127.0.0.1:8000）".to_string(),
        );
    }
    let port: u16 = port_text
        .parse()
        .map_err(|_| "代理端口无效：请填写 1 到 65535 之间的端口".to_string())?;
    if port == 0 {
        return Err("代理端口无效：请填写 1 到 65535 之间的端口".to_string());
    }
    Ok(format!("{host}:{port}"))
}

pub fn validate_target_lang(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("目标语言不能为空：请填写 auto、en 或 zh-CN".to_string());
    }
    if trimmed.len() > 16
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("目标语言格式无效：请填写 auto、en 或 zh-CN 等代码".to_string());
    }
    Ok(trimmed.to_string())
}

pub fn parse_timeout_ms(raw: &str) -> Result<u32, String> {
    let trimmed = raw.trim();
    let value: u32 = trimmed
        .parse()
        .map_err(|_| "超时时间需要是 1 到 600000 之间的整数（毫秒）".to_string())?;
    if value == 0 || value > 600_000 {
        return Err("超时时间需要是 1 到 600000 之间的整数（毫秒）".to_string());
    }
    Ok(value)
}
