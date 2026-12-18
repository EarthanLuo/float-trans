use float_trans::config::{load_settings, normalize_proxy_input, parse_timeout_ms, save_settings, validate_target_lang, Settings};
use float_trans::hotkey::{key_name, parse_hotkey};
use float_trans::translate::{google_url, lang_label, parse_google_response, resolve_target, translate_with};
use float_trans::update::{apply_update_with, evaluate_latest, is_valid_pe, parse_version, tag_from_release_url};

const MOCK_BODY: &str = r#"[[["你好，世界","Hello, world",null,null,10]],null,"en",null,null,null,1,[],[["en"],null,[1],["en"]]]"#;

#[test]
fn builds_google_url() {
    let url = google_url("zh-CN");
    assert!(url.starts_with("https://clients5.google.com/translate_a/t?") && url.contains("tl=zh-CN") && url.contains("client=dict-chrome-ex"));
}
#[test]
fn auto_direction_switches_on_chinese() {
    assert_eq!(resolve_target("zh-CN", "auto"), "en");
    assert_eq!(resolve_target("zh-TW", "auto"), "en");
    assert_eq!(resolve_target("en", "auto"), "zh-CN");
    assert_eq!(resolve_target("ja", "auto"), "zh-CN");
    assert_eq!(resolve_target("en", "fr"), "fr");
}
#[test]
fn parses_google_segments() { assert_eq!(parse_google_response(MOCK_BODY).unwrap(), ("你好，世界".to_string(), "en".to_string())); }
#[test]
fn parses_clients5_response() { assert_eq!(parse_google_response(r#"[["你好，世界","en"]]"#).unwrap(), ("你好，世界".to_string(), "en".to_string())); }
#[test]
fn falls_back_to_mymemory_when_google_fails() {
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("Hello, world", &Settings::default(), |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("api.mymemory.translated.net") { Ok(r#"{"responseData":{"translatedText":"你好，世界"},"responseStatus":200,"quotaFinished":false}"#.to_string()) }
        else { Err("翻译请求过于频繁，请稍后再试".into()) }
    }).unwrap();
    assert_eq!((t.translated.as_str(), t.source_lang.as_str(), t.target_lang.as_str()), ("你好，世界", "en", "zh-CN"));
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 3);
    assert!(urls[1].contains("bing.com/ttranslatev3"));
    assert!(urls[2].contains("api.mymemory.translated.net/get") && urls[2].contains("langpair=en%7Czh-CN"));
}
#[test]
fn falls_back_to_bing_before_later_routes() {
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("Hello, world", &Settings::default(), |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("bing.com") { Ok(r#"[{"translations":[{"text":"你好，世界","to":"zh-Hans"}],"detectedLanguage":{"language":"en"}}]"#.to_string()) }
        else { Err("翻译请求过于频繁，请稍后再试".into()) }
    }).unwrap();
    assert_eq!((t.translated.as_str(), t.source_lang.as_str()), ("你好，世界", "en"));
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 2);
    assert!(urls[1].contains("bing.com"));
}
#[test]
fn mymemory_uses_chinese_source_for_chinese_input() {
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("你好，世界", &Settings::default(), |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("api.mymemory.translated.net") { Ok(r#"{"responseData":{"translatedText":"Hello, world"},"responseStatus":200}"#.to_string()) }
        else { Err("翻译请求过于频繁，请稍后再试".into()) }
    }).unwrap();
    assert_eq!((t.translated.as_str(), t.target_lang.as_str()), ("Hello, world", "en"));
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 3);
    assert!(urls[2].contains("langpair=zh-CN%7Cen"));
}
#[test]
fn falls_back_to_legacy_endpoint() {
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("Hello, world", &Settings::default(), |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("clients5.google.com") { Err("翻译请求过于频繁".into()) } else { Ok(MOCK_BODY.to_string()) }
    }).unwrap();
    assert_eq!(t.translated, "你好，世界");
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 4);
    assert!(urls[0].contains("clients5.google.com") && urls[1].contains("bing.com"));
    assert!(urls[2].contains("api.mymemory.translated.net") && urls[3].contains("translate.googleapis.com"));
}
#[test]
fn rejects_non_json_and_empty_body() { assert!(parse_google_response("<html>").is_err() && parse_google_response("{}").is_err()); }
#[test]
fn translate_with_mock_http() {
    let t = translate_with("  Hello, world  ", &Settings::default(), |url, q| {
        assert!(url.contains("tl=zh-CN") && q == "Hello, world");
        Ok(MOCK_BODY.to_string())
    }).unwrap();
    assert_eq!((t.source.as_str(), t.translated.as_str(), t.source_lang.as_str(), t.target_lang.as_str()), ("Hello, world", "你好，世界", "en", "zh-CN"));
}
#[test]
fn translate_with_chinese_picks_english() {
    let body = r#"[[["Hello","你好",null,null,10]],null,"zh-CN",null,null,null,1,[],[["zh-CN"],null,[1],["zh-CN"]]]"#;
    let t = translate_with("你好", &Settings::default(), |url, q| {
        assert!(url.contains("tl=en") && q == "你好");
        Ok(body.to_string())
    }).unwrap();
    assert_eq!((t.translated.as_str(), t.source_lang.as_str(), t.target_lang.as_str()), ("Hello", "zh-CN", "en"));
}
#[test]
fn rejects_empty_text() { assert!(translate_with("   ", &Settings::default(), |_, _| Ok(MOCK_BODY.to_string())).is_err()); }
#[test]
fn surfaces_http_errors() {
    let err = translate_with("hello", &Settings::default(), |_, _| Err("timeout".into())).unwrap_err();
    assert!(err.contains("timeout") || err.contains("网络"));
}
#[test]
fn language_labels() {
    assert_eq!(lang_label("en"), "EN");
    assert_eq!(lang_label("zh-CN"), "中文");
    assert_eq!(lang_label("ja"), "日本語");
}
#[test]
fn parses_hotkey_spec() {
    let (mods, vk) = parse_hotkey("ctrl+alt+t").unwrap();
    assert_eq!((mods & 0x0002, mods & 0x0001, mods & 0x4000, vk), (0x0002, 0x0001, 0x4000, b'T' as u32));
    assert!(parse_hotkey("ctrl+alt").is_err() && parse_hotkey("ctrl+nope").is_err());
}
#[test]
fn maps_virtual_keys_to_names() {
    for (vk, name) in [(0x41, Some("a")), (0x5A, Some("z")), (0x30, Some("0")), (0x70, Some("f1")), (0x7B, Some("f12")), (0x20, Some("space")), (0x1B, None), (0x11, None)] {
        assert_eq!(key_name(vk), name);
    }
}
#[test]
fn missing_config_gives_defaults() {
    let dir = std::env::temp_dir().join("float-trans-test-missing");
    let _ = std::fs::remove_file(dir.join("config.json"));
    let s = load_settings(&dir.join("config.json")).unwrap();
    assert_eq!(s, Settings::default());
    assert_eq!(s.replace_hotkey, "ctrl+alt+g");
}
#[test]
fn reads_config_overrides() {
    let dir = std::env::temp_dir().join("float-trans-test-read");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, r#"{"hotkey":"shift+f2","target_lang":"en"}"#).unwrap();
    let s = load_settings(&path).unwrap();
    assert_eq!((s.hotkey.as_str(), s.replace_hotkey.as_str(), s.target_lang.as_str(), s.timeout_ms), ("shift+f2", "ctrl+alt+g", "en", Settings::default().timeout_ms));
}
#[test]
fn rejects_same_translate_and_replace_hotkey() {
    let path = std::env::temp_dir().join("float-trans-test-duplicate-hotkey").join("config.json");
    let _ = std::fs::remove_file(&path);
    let settings = Settings { hotkey: "ctrl+alt+q".into(), replace_hotkey: "ctrl+alt+q".into(), ..Settings::default() };
    assert!(save_settings(&path, &settings).unwrap_err().contains("replace_hotkey"));
    assert!(!path.exists());
    assert!(float_trans::hotkey::validate_distinct("ctrl+alt+q", "shift+f2").is_ok());
    assert!(float_trans::hotkey::validate_distinct("ctrl+alt+q", "q+alt+ctrl").is_err());
}
#[test]
fn malformed_config_names_path() {
    let dir = std::env::temp_dir().join("float-trans-test-bad");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, "{not json").unwrap();
    assert!(load_settings(&path).unwrap_err().contains("config.json"));
}
#[test]
fn validates_target_lang_and_timeout() {
    assert_eq!(validate_target_lang(" auto ").unwrap(), "auto");
    assert_eq!(validate_target_lang("zh-CN").unwrap(), "zh-CN");
    assert!(validate_target_lang("zh CN").is_err() && validate_target_lang("").is_err());
    assert_eq!(parse_timeout_ms(" 8000 ").unwrap(), 8000);
    for bad in ["0", "600001", "abc"] { assert!(parse_timeout_ms(bad).is_err()); }
}
#[test]
fn proxy_input_accepts_port_only_and_host_port() {
    assert_eq!(normalize_proxy_input("").unwrap(), "");
    assert_eq!(normalize_proxy_input("8000").unwrap(), "127.0.0.1:8000");
    assert_eq!(normalize_proxy_input("127.0.0.1:7897").unwrap(), "127.0.0.1:7897");
    assert_eq!(normalize_proxy_input("http://127.0.0.1:7897/").unwrap(), "127.0.0.1:7897");
}
#[test]
fn proxy_input_rejects_invalid_values() {
    for bad in ["abc", "127.0.0.1:99999", "127.0.0.1:0", "host:", ":8000"] { assert!(normalize_proxy_input(bad).is_err()); }
}
#[test]
fn saves_settings_roundtrip() {
    let path = std::env::temp_dir().join("float-trans-test-save").join("config.json");
    let settings = Settings { hotkey: "ctrl+alt+y".into(), replace_hotkey: "ctrl+alt+k".into(), target_lang: "en".into(), timeout_ms: 9000, proxy: "127.0.0.1:8000".into() };
    save_settings(&path, &settings).unwrap();
    assert_eq!(load_settings(&path).unwrap(), settings);
}
#[test]
fn render_lines_for_result() {
    let state = float_trans::ui::PopupState::Result {
        translation: float_trans::translate::Translation { source: "Hello, world".into(), translated: "你好，世界".into(), source_lang: "en".into(), target_lang: "zh-CN".into() },
        copied: false,
    };
    let lines = float_trans::ui::render_lines(&state);
    assert!(lines[0].contains("EN") && lines[0].contains("中文"));
    assert!(lines.iter().any(|l| l == "你好，世界"));
}
fn update_test_dir(name: &str) -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("float-trans-update-test-{}-{name}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
#[test]
fn parses_and_orders_versions() {
    assert!(parse_version("v0.4.0").unwrap() > parse_version("0.3.9").unwrap());
    assert_eq!(parse_version(" V1.20.3 ").unwrap().to_string(), "1.20.3");
    for bad in ["v1.2", "abc", "0.4.0-rc1"] { assert!(parse_version(bad).is_none()); }
}
#[test]
fn extracts_release_tag_from_url() {
    assert_eq!(tag_from_release_url("https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0"), Some("v0.4.0".to_string()));
    assert_eq!(tag_from_release_url("https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0?foo=bar"), Some("v0.4.0".to_string()));
    assert_eq!(tag_from_release_url("https://github.com/EarthanLuo/float-trans/releases/latest"), None);
}
#[test]
fn evaluates_latest_release() {
    let info = evaluate_latest("0.3.0", "https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0").unwrap().unwrap();
    assert_eq!((info.version.as_str(), info.tag.as_str()), ("0.4.0", "v0.4.0"));
    assert!(info.download_url.ends_with("/releases/download/v0.4.0/float-trans.exe"));
    let same = "https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0";
    assert!(evaluate_latest("0.4.0", same).unwrap().is_none() && evaluate_latest("0.5.0", same).unwrap().is_none());
    assert!(evaluate_latest("0.3.0", "https://github.com/EarthanLuo/float-trans/releases/tag/v1.2").is_err());
}
#[test]
fn validates_pe_header() {
    let mut head = vec![0u8; 128];
    head[0..2].copy_from_slice(b"MZ");
    head[0x3C..0x40].copy_from_slice(&64u32.to_le_bytes());
    head[64..68].copy_from_slice(b"PE\0\0");
    assert!(is_valid_pe(&head));
    head[64..68].copy_from_slice(b"NE\0\0");
    assert!(!is_valid_pe(&head));
    let mut wrong = vec![0u8; 128];
    wrong[0..2].copy_from_slice(b"ZM");
    assert!(!is_valid_pe(&wrong) && !is_valid_pe(&[0u8; 32]));
}
#[test]
fn apply_update_swaps_exe_and_keeps_backup() {
    let dir = update_test_dir("apply-ok");
    let (current, downloaded) = (dir.join("float-trans.exe"), dir.join("new.exe"));
    std::fs::write(&current, b"old").unwrap();
    std::fs::write(&downloaded, b"new").unwrap();
    let spawned = std::cell::RefCell::new(None);
    apply_update_with(&current, &downloaded, 4242, |exe, pid| { *spawned.borrow_mut() = Some((exe.to_path_buf(), pid)); Ok(()) }).unwrap();
    assert_eq!(std::fs::read(&current).unwrap(), b"new");
    assert_eq!(std::fs::read(dir.join("float-trans.exe.old")).unwrap(), b"old");
    let spawned = spawned.into_inner().unwrap();
    assert_eq!(spawned, (current, 4242));
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn apply_update_restores_exe_when_spawn_fails() {
    let dir = update_test_dir("apply-spawn-fail");
    let (current, downloaded) = (dir.join("float-trans.exe"), dir.join("new.exe"));
    std::fs::write(&current, b"old").unwrap();
    std::fs::write(&downloaded, b"new").unwrap();
    assert_eq!(apply_update_with(&current, &downloaded, 1, |_, _| Err("无法启动".into())).unwrap_err(), "无法启动");
    assert_eq!(std::fs::read(&current).unwrap(), b"old");
    assert!(!dir.join("float-trans.exe.old").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn apply_update_restores_exe_when_copy_fails() {
    let dir = update_test_dir("apply-copy-fail");
    let current = dir.join("float-trans.exe");
    std::fs::write(&current, b"old").unwrap();
    let err = apply_update_with(&current, &dir.join("missing.exe"), 1, |_, _| Ok(())).unwrap_err();
    assert!(err.contains("无法写入新版本程序"));
    assert_eq!(std::fs::read(&current).unwrap(), b"old");
    assert!(!dir.join("float-trans.exe.old").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
