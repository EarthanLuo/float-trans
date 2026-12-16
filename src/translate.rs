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

/// Primary Google free endpoint.
pub fn google_url(target_lang: &str) -> String {
    format!(
        "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl={target_lang}"
    )
}

/// Alternate Google host with the same response shape.
fn google_dict_alt_url(target_lang: &str) -> String {
    format!(
        "https://translate.googleapis.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl={target_lang}"
    )
}

/// Older Google endpoint used as another fallback.
pub fn legacy_google_url(target_lang: &str) -> String {
    format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={target_lang}&dt=t"
    )
}

fn mymemory_url(source_lang: &str, target_lang: &str) -> String {
    format!(
        "https://api.mymemory.translated.net/get?langpair={source_lang}%7C{target_lang}"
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

fn looks_chinese(text: &str) -> bool {
    text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn guess_source_lang(text: &str) -> &'static str {
    if looks_chinese(text) {
        "zh-CN"
    } else if text
        .chars()
        .any(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
    {
        "ja"
    } else if text
        .chars()
        .any(|c| ('\u{AC00}'..='\u{D7AF}').contains(&c))
    {
        "ko"
    } else if text
        .chars()
        .any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
    {
        "ru"
    } else {
        "en"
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

fn decode_entities(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse_mymemory_response(body: &str, source_lang: &str) -> Result<(String, String), String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("翻译服务返回了无法解析的数据：{e}"))?;
    let status = value.get("responseStatus").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
    });
    if let Some(status) = status {
        if status != 200 {
            return Err(if status == 429 {
                "翻译请求过于频繁，请稍后再试".to_string()
            } else {
                format!("翻译请求失败（HTTP {status}）")
            });
        }
    }
    if value
        .get("quotaFinished")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Err("翻译请求过于频繁，请稍后再试".to_string());
    }
    let translated = value
        .pointer("/responseData/translatedText")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "翻译服务返回格式异常：缺少译文".to_string())?;
    if translated.trim().is_empty() {
        return Err("翻译服务没有返回译文".to_string());
    }
    Ok((decode_entities(translated), source_lang.to_string()))
}

#[derive(Clone, Copy)]
enum RouteKind {
    Google,
    MyMemory,
}

struct Route {
    kind: RouteKind,
    url: String,
}

fn map_http_error(error: String) -> String {
    if error.contains("超时")
        || error.contains("网络")
        || error.contains("请求")
        || error.contains("翻译")
    {
        error
    } else {
        format!("网络请求失败：{error}")
    }
}

fn translate_with_timeout<F>(
    text: &str,
    settings: &Settings,
    http: F,
) -> Result<Translation, String>
where
    F: Fn(&str, &str, u32) -> Result<String, String>,
{
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("请先选中要翻译的文字".to_string());
    }
    let source: String = trimmed.chars().take(MAX_CHARS).collect();
    let hint = if looks_chinese(&source) { "zh" } else { "en" };
    let target = resolve_target(hint, &settings.target_lang);
    let source_guess = guess_source_lang(&source);
    let routes = [
        Route {
            kind: RouteKind::Google,
            url: google_url(&target),
        },
        Route {
            kind: RouteKind::Google,
            url: google_dict_alt_url(&target),
        },
        Route {
            kind: RouteKind::Google,
            url: legacy_google_url(&target),
        },
        Route {
            kind: RouteKind::MyMemory,
            url: mymemory_url(source_guess, &target),
        },
    ];
    let per_route_timeout = (settings.timeout_ms / routes.len() as u32)
        .max(800)
        .min(settings.timeout_ms);
    let mut last_error = None;
    for route in &routes {
        match http(&route.url, &source, per_route_timeout) {
            Ok(body) => {
                let parsed = match route.kind {
                    RouteKind::Google => parse_google_response(&body),
                    RouteKind::MyMemory => parse_mymemory_response(&body, source_guess),
                };
                match parsed {
                    Ok((translated, detected)) => {
                        return Ok(Translation {
                            source,
                            translated,
                            source_lang: detected,
                            target_lang: target,
                        });
                    }
                    Err(e) => last_error = Some(e),
                }
            }
            Err(e) => last_error = Some(map_http_error(e)),
        }
    }
    Err(last_error.unwrap_or_else(|| "翻译服务不可用".to_string()))
}

/// Translate with an injected HTTP function so tests and the demo run offline.
pub fn translate_with<F>(text: &str, settings: &Settings, http: F) -> Result<Translation, String>
where
    F: Fn(&str, &str) -> Result<String, String>,
{
    translate_with_timeout(text, settings, |url, q, _| http(url, q))
}

/// Live translation through system curl, trying each route in order.
pub fn translate(text: &str, settings: &Settings) -> Result<Translation, String> {
    translate_with_timeout(text, settings, |url, q, timeout| {
        crate::http::http_get(url, q, timeout, &settings.proxy)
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
