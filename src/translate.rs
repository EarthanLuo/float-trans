use crate::config::Settings;

#[derive(Debug, Clone, PartialEq)]
pub struct Translation {
    pub source: String,
    pub translated: String,
    /// Detected source language code from the service, e.g. "en" or "zh-CN".
    pub source_lang: String,
    pub target_lang: String,
}

const MAX_CHARS: usize = 5000;

/// Build the primary Google free endpoint URL for `target_lang`; the query is sent separately.
pub fn google_url(target_lang: &str) -> String {
    format!(
        "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl={target_lang}"
    )
}

/// Older Google endpoint used as a fallback when the primary endpoint fails.
pub fn legacy_google_url(target_lang: &str) -> String {
    format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={target_lang}&dt=t"
    )
}

/// Map a detected source language to the target language.
/// Configured "auto": zh* -> "en", anything else -> "zh-CN".
pub fn resolve_target(detected: &str, configured: &str) -> String {
    if configured != "auto" {
        return configured.to_string();
    }
    if detected.to_ascii_lowercase().starts_with("zh") {
        "en".to_string()
    } else {
        "zh-CN".to_string()
    }
}

/// Parse the Google free endpoint JSON response from either response shape.
/// Returns (translated_text_joined, detected_source_lang).
pub fn parse_google_response(body: &str) -> Result<(String, String), String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("翻译服务返回了无法解析的数据：{e}"))?;
    let payload = value
        .as_array()
        .ok_or_else(|| "翻译服务返回格式异常：不是数组".to_string())?;
    let first = payload
        .first()
        .and_then(|v| v.as_array())
        .ok_or_else(|| "翻译服务返回格式异常：缺少翻译片段".to_string())?;
    let mut translated = String::new();
    let detected = if first.first().is_some_and(|v| v.is_string()) {
        translated.push_str(
            first
                .first()
                .and_then(|v| v.as_str())
                .ok_or_else(|| "翻译服务返回格式异常：翻译片段不完整".to_string())?,
        );
        first
            .get(1)
            .and_then(|v| v.as_str())
            .ok_or_else(|| "翻译服务返回格式异常：缺少源语言".to_string())?
            .to_string()
    } else {
        for segment in first {
            let part = segment
                .as_array()
                .and_then(|s| s.first())
                .and_then(|v| v.as_str())
                .ok_or_else(|| "翻译服务返回格式异常：翻译片段不完整".to_string())?;
            translated.push_str(part);
        }
        payload
            .get(2)
            .and_then(|v| v.as_str())
            .ok_or_else(|| "翻译服务返回格式异常：缺少源语言".to_string())?
            .to_string()
    };
    if translated.trim().is_empty() {
        return Err("翻译服务没有返回译文".to_string());
    }
    if detected.trim().is_empty() {
        return Err("翻译服务没有返回源语言".to_string());
    }
    Ok((translated, detected))
}

fn looks_chinese(text: &str) -> bool {
    text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

/// Translate with an injected HTTP function so tests and the demo run offline.
pub fn translate_with<F>(text: &str, settings: &Settings, http: F) -> Result<Translation, String>
where
    F: Fn(&str, &str) -> Result<String, String>,
{
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("请先选中要翻译的文字".to_string());
    }
    let source: String = trimmed.chars().take(MAX_CHARS).collect();
    let hint = if looks_chinese(&source) { "zh" } else { "en" };
    let target = resolve_target(hint, &settings.target_lang);
    let body = match http(&google_url(&target), &source) {
        Ok(body) => body,
        Err(primary_error) => match http(&legacy_google_url(&target), &source) {
            Ok(body) => body,
            Err(_) => {
                return Err(if primary_error.contains("超时")
                    || primary_error.contains("网络")
                    || primary_error.contains("请求")
                    || primary_error.contains("翻译")
                {
                    primary_error
                } else {
                    format!("网络请求失败：{primary_error}")
                });
            }
        },
    };
    let (translated, detected) = parse_google_response(&body)?;
    Ok(Translation {
        source,
        translated,
        source_lang: detected,
        target_lang: target,
    })
}

/// Live translation through system curl.
pub fn translate(text: &str, settings: &Settings) -> Result<Translation, String> {
    translate_with(text, settings, |url, q| {
        crate::http::http_get(url, q, settings.timeout_ms, &settings.proxy)
    })
}

/// Human-readable label for a language code in the popup header, e.g. "EN → 中文".
pub fn lang_label(code: &str) -> String {
    let lower = code.to_ascii_lowercase();
    if lower == "en" {
        "EN".to_string()
    } else if lower.starts_with("zh") {
        "中文".to_string()
    } else if lower == "ja" {
        "日本語".to_string()
    } else if lower == "ko" {
        "한국어".to_string()
    } else {
        code.to_ascii_uppercase()
    }
}
