use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hotkey: String,
    pub replace_hotkey: String,
    pub target_lang: String,
    pub timeout_ms: u32,
    pub proxy: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self { hotkey: "ctrl+alt+q".into(), replace_hotkey: "ctrl+alt+g".into(), target_lang: "auto".into(), timeout_ms: 8000, proxy: String::new() }
    }
}
pub fn default_config_path() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".float-trans").join("config.json")
}
pub fn load_settings(path: &Path) -> Result<Settings, String> {
    if !path.exists() { return Ok(Settings::default()); }
    let text = std::fs::read_to_string(path).map_err(|e| format!("无法读取配置文件 {}：{e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("配置文件 {} 解析失败：{e}", path.display()))
}
pub fn ensure_config_file(path: &Path, settings: &Settings) -> Result<(), String> {
    if path.exists() { Ok(()) } else { save_settings(path, settings) }
}
pub fn save_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    crate::hotkey::validate_distinct(&settings.hotkey, &settings.replace_hotkey)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录 {}：{e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| format!("无法序列化配置：{e}"))?;
    std::fs::write(path, json).map_err(|e| format!("无法写入配置文件 {}：{e}", path.display()))
}
fn bad_port() -> String { "代理端口无效：请填写 1 到 65535 之间的端口".to_string() }
fn bad_proxy() -> String { "代理格式无效：请填写端口（如 8000）或 host:port（如 127.0.0.1:8000）".to_string() }
fn port(text: &str) -> Result<u16, String> {
    let p: u16 = text.parse().map_err(|_| bad_port())?;
    if p == 0 { Err(bad_port()) } else { Ok(p) }
}
pub fn normalize_proxy_input(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() { return Ok(String::new()); }
    let s = s.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
    if s.is_empty() { return Ok(String::new()); }
    if s.bytes().all(|b| b.is_ascii_digit()) { return Ok(format!("127.0.0.1:{}", port(s)?)); }
    let (host, p) = s.rsplit_once(':').ok_or_else(bad_proxy)?;
    if host.is_empty() || host.chars().any(char::is_whitespace) || p.is_empty() { return Err(bad_proxy()); }
    Ok(format!("{host}:{}", port(p)?))
}
pub fn validate_target_lang(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() { return Err("目标语言不能为空：请填写 auto、en 或 zh-CN".to_string()); }
    if s.len() > 16 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("目标语言格式无效：请填写 auto、en 或 zh-CN 等代码".to_string());
    }
    Ok(s.to_string())
}
pub fn parse_timeout_ms(raw: &str) -> Result<u32, String> {
    let bad = || "超时时间需要是 1 到 600000 之间的整数（毫秒）".to_string();
    let v: u32 = raw.trim().parse().map_err(|_| bad())?;
    if v == 0 || v > 600_000 { Err(bad()) } else { Ok(v) }
}
