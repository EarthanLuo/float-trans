use float_trans::config::{
    load_settings, normalize_proxy_input, parse_timeout_ms, save_settings, validate_target_lang,
    Settings,
};
use float_trans::hotkey::{key_name, parse_hotkey};
use float_trans::translate::{
    google_url, lang_label, parse_google_response, resolve_target, translate_with,
};
use float_trans::update::{
    apply_update_with, evaluate_latest, is_valid_pe, parse_version, tag_from_release_url,
};

const MOCK_BODY: &str = r#"[[["你好，世界","Hello, world",null,null,10]],null,"en",null,null,null,1,[],[["en"],null,[1],["en"]]]"#;

#[test]
fn builds_google_url() {
    let url = google_url("zh-CN");
    assert!(url.starts_with("https://clients5.google.com/translate_a/t?"));
    assert!(url.contains("tl=zh-CN"));
    assert!(url.contains("client=dict-chrome-ex"));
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
fn parses_google_segments() {
    let (text, lang) = parse_google_response(MOCK_BODY).unwrap();
    assert_eq!(text, "你好，世界");
    assert_eq!(lang, "en");
}

#[test]
fn parses_clients5_response() {
    let (text, lang) = parse_google_response(r#"[["你好，世界","en"]]"#).unwrap();
    assert_eq!(text, "你好，世界");
    assert_eq!(lang, "en");
}

#[test]
fn falls_back_to_mymemory_when_google_fails() {
    let settings = Settings::default();
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("Hello, world", &settings, |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("api.mymemory.translated.net") {
            Ok(r#"{"responseData":{"translatedText":"你好，世界"},"responseStatus":200,"quotaFinished":false}"#.to_string())
        } else {
            Err("翻译请求过于频繁，请稍后再试".into())
        }
    })
    .unwrap();
    assert_eq!(t.translated, "你好，世界");
    assert_eq!(t.source_lang, "en");
    assert_eq!(t.target_lang, "zh-CN");
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 3);
    assert!(urls[1].contains("bing.com/ttranslatev3"));
    assert!(urls[2].contains("api.mymemory.translated.net/get"));
    assert!(urls[2].contains("langpair=en%7Czh-CN"));
}

#[test]
fn falls_back_to_bing_before_later_routes() {
    let settings = Settings::default();
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("Hello, world", &settings, |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("bing.com") {
            Ok(r#"[{"translations":[{"text":"你好，世界","to":"zh-Hans"}],"detectedLanguage":{"language":"en"}}]"#.to_string())
        } else {
            Err("翻译请求过于频繁，请稍后再试".into())
        }
    })
    .unwrap();
    assert_eq!(t.translated, "你好，世界");
    assert_eq!(t.source_lang, "en");
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 2);
    assert!(urls[1].contains("bing.com"));
}

#[test]
fn mymemory_uses_chinese_source_for_chinese_input() {
    let settings = Settings::default();
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("你好，世界", &settings, |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("api.mymemory.translated.net") {
            Ok(r#"{"responseData":{"translatedText":"Hello, world"},"responseStatus":200}"#.to_string())
        } else {
            Err("翻译请求过于频繁，请稍后再试".into())
        }
    })
    .unwrap();
    assert_eq!(t.translated, "Hello, world");
    assert_eq!(t.target_lang, "en");
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 3);
    assert!(urls[2].contains("langpair=zh-CN%7Cen"));
}

#[test]
fn falls_back_to_legacy_endpoint() {
    let settings = Settings::default();
    let urls = std::cell::RefCell::new(Vec::new());
    let t = translate_with("Hello, world", &settings, |url, _| {
        urls.borrow_mut().push(url.to_string());
        if url.contains("clients5.google.com") {
            Err("翻译请求过于频繁".into())
        } else {
            Ok(MOCK_BODY.to_string())
        }
    })
    .unwrap();
    assert_eq!(t.translated, "你好，世界");
    let urls = urls.into_inner();
    assert_eq!(urls.len(), 4);
    assert!(urls[0].contains("clients5.google.com"));
    assert!(urls[1].contains("bing.com"));
    assert!(urls[2].contains("api.mymemory.translated.net"));
    assert!(urls[3].contains("translate.googleapis.com"));
}

#[test]
fn rejects_non_json_and_empty_body() {
    assert!(parse_google_response("<html>").is_err());
    assert!(parse_google_response("{}").is_err());
}

#[test]
fn translate_with_mock_http() {
    let settings = Settings::default();
    let t = translate_with("  Hello, world  ", &settings, |url, q| {
        assert!(url.contains("tl=zh-CN"));
        assert_eq!(q, "Hello, world");
        Ok(MOCK_BODY.to_string())
    })
    .unwrap();
    assert_eq!(t.source, "Hello, world");
    assert_eq!(t.translated, "你好，世界");
    assert_eq!(t.source_lang, "en");
    assert_eq!(t.target_lang, "zh-CN");
}

#[test]
fn translate_with_chinese_picks_english() {
    let settings = Settings::default();
    let body = r#"[[["Hello","你好",null,null,10]],null,"zh-CN",null,null,null,1,[],[["zh-CN"],null,[1],["zh-CN"]]]"#;
    let t = translate_with("你好", &settings, |url, q| {
        assert!(url.contains("tl=en"));
        assert_eq!(q, "你好");
        Ok(body.to_string())
    })
    .unwrap();
    assert_eq!(t.translated, "Hello");
    assert_eq!(t.source_lang, "zh-CN");
    assert_eq!(t.target_lang, "en");
}

#[test]
fn rejects_empty_text() {
    let settings = Settings::default();
    assert!(translate_with("   ", &settings, |_, _| Ok(MOCK_BODY.to_string())).is_err());
}

#[test]
fn surfaces_http_errors() {
    let settings = Settings::default();
    let err = translate_with("hello", &settings, |_, _| Err("timeout".into())).unwrap_err();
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
    assert_eq!(mods & 0x0002, 0x0002);
    assert_eq!(mods & 0x0001, 0x0001);
    assert_eq!(mods & 0x4000, 0x4000);
    assert_eq!(vk, b'T' as u32);
    assert!(parse_hotkey("ctrl+alt").is_err());
    assert!(parse_hotkey("ctrl+nope").is_err());
}

#[test]
fn maps_virtual_keys_to_names() {
    assert_eq!(key_name(0x41), Some("a"));
    assert_eq!(key_name(0x5A), Some("z"));
    assert_eq!(key_name(0x30), Some("0"));
    assert_eq!(key_name(0x70), Some("f1"));
    assert_eq!(key_name(0x7B), Some("f12"));
    assert_eq!(key_name(0x20), Some("space"));
    assert_eq!(key_name(0x1B), None);
    assert_eq!(key_name(0x11), None);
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
    assert_eq!(s.hotkey, "shift+f2");
    assert_eq!(s.replace_hotkey, "ctrl+alt+g");
    assert_eq!(s.target_lang, "en");
    assert_eq!(s.timeout_ms, Settings::default().timeout_ms);
}

#[test]
fn rejects_same_translate_and_replace_hotkey() {
    let dir = std::env::temp_dir().join("float-trans-test-duplicate-hotkey");
    let path = dir.join("config.json");
    let _ = std::fs::remove_file(&path);
    let settings = Settings {
        hotkey: "ctrl+alt+q".into(),
        replace_hotkey: "ctrl+alt+q".into(),
        ..Settings::default()
    };
    let err = save_settings(&path, &settings).unwrap_err();
    assert!(err.contains("replace_hotkey"));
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
    let err = load_settings(&path).unwrap_err();
    assert!(err.contains("config.json"));
}

#[test]
fn validates_target_lang_and_timeout() {
    assert_eq!(validate_target_lang(" auto ").unwrap(), "auto");
    assert_eq!(validate_target_lang("zh-CN").unwrap(), "zh-CN");
    assert!(validate_target_lang("zh CN").is_err());
    assert!(validate_target_lang("").is_err());
    assert_eq!(parse_timeout_ms(" 8000 ").unwrap(), 8000);
    assert!(parse_timeout_ms("0").is_err());
    assert!(parse_timeout_ms("600001").is_err());
    assert!(parse_timeout_ms("abc").is_err());
}

#[test]
fn proxy_input_accepts_port_only_and_host_port() {
    assert_eq!(normalize_proxy_input("").unwrap(), "");
    assert_eq!(normalize_proxy_input("8000").unwrap(), "127.0.0.1:8000");
    assert_eq!(normalize_proxy_input("127.0.0.1:7897").unwrap(), "127.0.0.1:7897");
    assert_eq!(
        normalize_proxy_input("http://127.0.0.1:7897/").unwrap(),
        "127.0.0.1:7897"
    );
}

#[test]
fn proxy_input_rejects_invalid_values() {
    assert!(normalize_proxy_input("abc").is_err());
    assert!(normalize_proxy_input("127.0.0.1:99999").is_err());
    assert!(normalize_proxy_input("127.0.0.1:0").is_err());
    assert!(normalize_proxy_input("host:").is_err());
    assert!(normalize_proxy_input(":8000").is_err());
}

#[test]
fn saves_settings_roundtrip() {
    let dir = std::env::temp_dir().join("float-trans-test-save");
    let path = dir.join("config.json");
    let settings = Settings {
        hotkey: "ctrl+alt+y".into(),
        replace_hotkey: "ctrl+alt+k".into(),
        target_lang: "en".into(),
        timeout_ms: 9000,
        proxy: "127.0.0.1:8000".into(),
    };
    save_settings(&path, &settings).unwrap();
    assert_eq!(load_settings(&path).unwrap(), settings);
}

#[test]
fn render_lines_for_result() {
    let state = float_trans::ui::PopupState::Result {
        translation: float_trans::translate::Translation {
            source: "Hello, world".into(),
            translated: "你好，世界".into(),
            source_lang: "en".into(),
            target_lang: "zh-CN".into(),
        },
        copied: false,
    };
    let lines = float_trans::ui::render_lines(&state);
    assert!(lines[0].contains("EN") && lines[0].contains("中文"));
    assert!(lines.iter().any(|l| l == "你好，世界"));
}

fn update_test_dir(name: &str) -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "float-trans-update-test-{}-{name}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn parses_and_orders_versions() {
    let newer = parse_version("v0.4.0").unwrap();
    let older = parse_version("0.3.9").unwrap();
    assert!(newer > older);
    assert_eq!(parse_version(" V1.20.3 ").unwrap().to_string(), "1.20.3");
    assert!(parse_version("v1.2").is_none());
    assert!(parse_version("abc").is_none());
    assert!(parse_version("0.4.0-rc1").is_none());
}

#[test]
fn extracts_release_tag_from_url() {
    assert_eq!(
        tag_from_release_url("https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0"),
        Some("v0.4.0".to_string())
    );
    assert_eq!(
        tag_from_release_url(
            "https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0?foo=bar"
        ),
        Some("v0.4.0".to_string())
    );
    assert_eq!(
        tag_from_release_url("https://github.com/EarthanLuo/float-trans/releases/latest"),
        None
    );
}

#[test]
fn evaluates_latest_release() {
    let info = evaluate_latest(
        "0.3.0",
        "https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0",
    )
    .unwrap()
    .unwrap();
    assert_eq!(info.version, "0.4.0");
    assert_eq!(info.tag, "v0.4.0");
    assert!(
        info.download_url
            .ends_with("/releases/download/v0.4.0/float-trans.exe")
    );
    let same = "https://github.com/EarthanLuo/float-trans/releases/tag/v0.4.0";
    assert!(evaluate_latest("0.4.0", same).unwrap().is_none());
    assert!(evaluate_latest("0.5.0", same).unwrap().is_none());
    assert!(
        evaluate_latest(
            "0.3.0",
            "https://github.com/EarthanLuo/float-trans/releases/tag/v1.2"
        )
        .is_err()
    );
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
    let mut wrong_magic = vec![0u8; 128];
    wrong_magic[0..2].copy_from_slice(b"ZM");
    assert!(!is_valid_pe(&wrong_magic));
    assert!(!is_valid_pe(&[0u8; 32]));
}

#[test]
fn apply_update_swaps_exe_and_keeps_backup() {
    let dir = update_test_dir("apply-ok");
    let current = dir.join("float-trans.exe");
    let downloaded = dir.join("new.exe");
    std::fs::write(&current, b"old").unwrap();
    std::fs::write(&downloaded, b"new").unwrap();
    let spawned = std::cell::RefCell::new(None);
    apply_update_with(&current, &downloaded, 4242, |exe, pid| {
        *spawned.borrow_mut() = Some((exe.to_path_buf(), pid));
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(&current).unwrap(), b"new");
    assert_eq!(std::fs::read(dir.join("float-trans.exe.old")).unwrap(), b"old");
    let spawned = spawned.into_inner().unwrap();
    assert_eq!(spawned.0, current);
    assert_eq!(spawned.1, 4242);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_update_restores_exe_when_spawn_fails() {
    let dir = update_test_dir("apply-spawn-fail");
    let current = dir.join("float-trans.exe");
    let downloaded = dir.join("new.exe");
    std::fs::write(&current, b"old").unwrap();
    std::fs::write(&downloaded, b"new").unwrap();
    let err = apply_update_with(&current, &downloaded, 1, |_, _| Err("无法启动".into()))
        .unwrap_err();
    assert_eq!(err, "无法启动");
    assert_eq!(std::fs::read(&current).unwrap(), b"old");
    assert!(!dir.join("float-trans.exe.old").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_update_restores_exe_when_copy_fails() {
    let dir = update_test_dir("apply-copy-fail");
    let current = dir.join("float-trans.exe");
    let downloaded = dir.join("missing.exe");
    std::fs::write(&current, b"old").unwrap();
    let err = apply_update_with(&current, &downloaded, 1, |_, _| Ok(())).unwrap_err();
    assert!(err.contains("无法写入新版本程序"));
    assert_eq!(std::fs::read(&current).unwrap(), b"old");
    assert!(!dir.join("float-trans.exe.old").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
