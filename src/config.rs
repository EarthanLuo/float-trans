use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Global hotkey, e.g. "ctrl+alt+t".
    pub hotkey: String,
    /// "auto": Chinese text -> English, everything else -> zh-CN. Or an explicit code like "en", "zh-CN".
    pub target_lang: String,
    /// WinHTTP resolve/connect/send/receive timeout in milliseconds.
    pub timeout_ms: u32,
    /// Optional proxy like "127.0.0.1:7897". Empty means use HTTPS_PROXY/HTTP_PROXY env or automatic proxy.
    pub proxy: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "ctrl+alt+q".into(),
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
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建配置目录 {}：{e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("无法序列化配置：{e}"))?;
    std::fs::write(path, json)
        .map_err(|e| format!("无法写入配置文件 {}：{e}", path.display()))
}
