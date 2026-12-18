use crate::config::Settings;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Translation {
    pub source: String,
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
}
const MAX_CHARS: usize = 5000;
pub fn google_url(tl: &str) -> String { format!("https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl={tl}") }
fn google_dict_alt_url(tl: &str) -> String { format!("https://translate.googleapis.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl={tl}") }
pub fn legacy_google_url(tl: &str) -> String { format!("https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={tl}&dt=t") }
fn mymemory_url(sl: &str, tl: &str) -> String { format!("https://api.mymemory.translated.net/get?langpair={sl}%7C{tl}") }

pub fn resolve_target(detected: &str, configured: &str) -> String {
    if configured != "auto" { return configured.to_string(); }
    let b = detected.as_bytes();
    if b.len() >= 2 && b[..2].eq_ignore_ascii_case(b"zh") { "en".to_string() } else { "zh-CN".to_string() }
}
fn classify(text: &str) -> &'static str {
    let (mut zh, mut ja, mut ko, mut ru) = (false, false, false, false);
    for c in text.chars() {
        let u = c as u32;
        if (0x4E00..=0x9FFF).contains(&u) { zh = true; break; }
        if (0x3040..=0x30FF).contains(&u) { ja = true; }
        else if (0xAC00..=0xD7AF).contains(&u) { ko = true; }
        else if (0x0400..=0x04FF).contains(&u) { ru = true; }
    }
    if zh { "zh-CN" } else if ja { "ja" } else if ko { "ko" } else if ru { "ru" } else { "en" }
}

static PARSE_CACHE: OnceLock<Mutex<HashMap<String, (String, String)>>> = OnceLock::new();
fn parse_cache() -> &'static Mutex<HashMap<String, (String, String)>> {
    PARSE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}
pub fn parse_google_response(body: &str) -> Result<(String, String), String> {
    {
        if let Some(cache) = PARSE_CACHE.get() {
            let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = guard.get(body) { return Ok(hit.clone()); }
        }
    }
    let value: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("翻译服务返回了无法解析的数据：{e}"))?;
    let payload = value.as_array().ok_or_else(|| "翻译服务返回格式异常：不是数组".to_string())?;
    let first = payload.first().and_then(|v| v.as_array()).ok_or_else(|| "翻译服务返回格式异常：缺少翻译片段".to_string())?;
    let mut translated = String::new();
    let detected = if first.first().is_some_and(|v| v.is_string()) {
        translated.push_str(first[0].as_str().ok_or_else(|| "翻译服务返回格式异常：翻译片段不完整".to_string())?);
        first.get(1).and_then(|v| v.as_str()).ok_or_else(|| "翻译服务返回格式异常：缺少源语言".to_string())?.to_string()
    } else {
        for seg in first {
            let part = seg.as_array().and_then(|s| s.first()).and_then(|v| v.as_str()).ok_or_else(|| "翻译服务返回格式异常：翻译片段不完整".to_string())?;
            translated.push_str(part);
        }
        payload.get(2).and_then(|v| v.as_str()).ok_or_else(|| "翻译服务返回格式异常：缺少源语言".to_string())?.to_string()
    };
    if translated.trim().is_empty() { return Err("翻译服务没有返回译文".to_string()); }
    if detected.trim().is_empty() { return Err("翻译服务没有返回源语言".to_string()); }
    if body.len() <= 65536 {
        let mut guard = parse_cache().lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= 512 { guard.clear(); }
        guard.insert(body.to_string(), (translated.clone(), detected.clone()));
    }
    Ok((translated, detected))
}

fn bing_target_lang(target: &str) -> &str {
    match target { "zh-CN" => "zh-Hans", "zh-TW" => "zh-Hant", other => other }
}
fn parse_bing_response(body: &str, fallback: &str) -> Result<(String, String), String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("翻译服务返回了无法解析的数据：{e}"))?;
    if let Some(m) = value.get("errorMessage").and_then(|v| v.as_str()) { return Err(format!("Bing 翻译服务：{m}")); }
    let first = value.as_array().and_then(|items| items.first()).ok_or_else(|| "Bing 翻译服务返回格式异常".to_string())?;
    let translated = first.pointer("/translations/0/text").and_then(|v| v.as_str()).ok_or_else(|| "翻译服务返回格式异常：缺少译文".to_string())?;
    if translated.trim().is_empty() { return Err("翻译服务没有返回译文".to_string()); }
    let detected = first.pointer("/detectedLanguage/language").and_then(|v| v.as_str()).filter(|v| !v.is_empty()).unwrap_or(fallback);
    Ok((translated.to_string(), detected.to_string()))
}
fn decode_entities(text: &str) -> String {
    text.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}
fn parse_mymemory_response(body: &str, sl: &str) -> Result<(String, String), String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("翻译服务返回了无法解析的数据：{e}"))?;
    let status = value.get("responseStatus").and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
    if let Some(s) = status {
        if s != 200 {
            return Err(if s == 429 { "翻译请求过于频繁，请稍后再试".to_string() } else { format!("翻译请求失败（HTTP {s}）") });
        }
    }
    if value.get("quotaFinished").and_then(|v| v.as_bool()).unwrap_or(false) { return Err("翻译请求过于频繁，请稍后再试".to_string()); }
    let translated = value.pointer("/responseData/translatedText").and_then(|v| v.as_str()).ok_or_else(|| "翻译服务返回格式异常：缺少译文".to_string())?;
    if translated.trim().is_empty() { return Err("翻译服务没有返回译文".to_string()); }
    Ok((decode_entities(translated), sl.to_string()))
}

enum Route { Google(String), Bing(String), MyMemory(String) }
impl Route {
    fn test_url(&self) -> &str {
        match self { Route::Google(u) | Route::MyMemory(u) => u, Route::Bing(_) => "https://www.bing.com/ttranslatev3" }
    }
}
fn make_route(i: u8, target: &str, source_guess: &str) -> Route {
    match i {
        0 => Route::Google(google_url(target)),
        1 => Route::Bing(bing_target_lang(target).to_string()),
        2 => Route::MyMemory(mymemory_url(source_guess, target)),
        3 => Route::Google(google_dict_alt_url(target)),
        _ => Route::Google(legacy_google_url(target)),
    }
}
fn map_http_error(error: String) -> String {
    if ["超时", "网络", "请求", "翻译"].iter().any(|k| error.contains(k)) { error } else { format!("网络请求失败：{error}") }
}
fn translate_with_timeout<F>(text: &str, settings: &Settings, http: F) -> Result<Translation, String>
where F: Fn(&Route, &str, u32) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() { return Err("请先选中要翻译的文字".to_string()); }
    let source: String = if trimmed.len() <= MAX_CHARS { trimmed.to_string() } else { trimmed.chars().take(MAX_CHARS).collect() };
    let source_guess = classify(&source);
    let target = if settings.target_lang == "auto" {
        if source_guess == "zh-CN" { "en".to_string() } else { "zh-CN".to_string() }
    } else { settings.target_lang.clone() };
    let overall = Instant::now() + Duration::from_millis(settings.timeout_ms as u64 * 2);
    let mut last_error = None;
    for i in 0..5u8 {
        let remaining = overall.saturating_duration_since(Instant::now()).as_millis() as u32;
        if remaining == 0 { break; }
        let route = make_route(i, &target, source_guess);
        let cap = if matches!(route, Route::Bing(_)) { settings.timeout_ms.saturating_mul(2) } else { (settings.timeout_ms / 2).max(500) };
        let timeout = cap.min(remaining).max(1);
        match http(&route, &source, timeout) {
            Ok(body) => {
                let parsed = match &route {
                    Route::Google(_) => parse_google_response(&body),
                    Route::Bing(_) => parse_bing_response(&body, source_guess),
                    Route::MyMemory(_) => parse_mymemory_response(&body, source_guess),
                };
                match parsed {
                    Ok((translated, detected)) => return Ok(Translation { source, translated, source_lang: detected, target_lang: target }),
                    Err(e) => last_error = Some(e),
                }
            }
            Err(e) => last_error = Some(map_http_error(e)),
        }
    }
    Err(last_error.unwrap_or_else(|| "翻译服务不可用".to_string()))
}
pub fn translate_with<F>(text: &str, settings: &Settings, http: F) -> Result<Translation, String>
where F: Fn(&str, &str) -> Result<String, String> {
    translate_with_timeout(text, settings, |route, q, _| http(route.test_url(), q))
}
pub fn translate(text: &str, settings: &Settings) -> Result<Translation, String> {
    translate_with_timeout(text, settings, |route, q, timeout| match route {
        Route::Bing(t) => crate::http::bing_translate_body(q, t, timeout, &settings.proxy),
        Route::Google(u) | Route::MyMemory(u) => crate::http::http_get(u, q, timeout, &settings.proxy),
    })
}
pub(crate) fn lang_cow(code: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow::Borrowed;
    if code.eq_ignore_ascii_case("en") { Borrowed("EN") }
    else if code.len() >= 2 && code.as_bytes()[..2].eq_ignore_ascii_case(b"zh") { Borrowed("中文") }
    else if code.eq_ignore_ascii_case("ja") { Borrowed("日本語") }
    else if code.eq_ignore_ascii_case("ko") { Borrowed("한국어") }
    else { std::borrow::Cow::Owned(code.to_ascii_uppercase()) }
}
pub fn lang_label(code: &str) -> String { lang_cow(code).into_owned() }
