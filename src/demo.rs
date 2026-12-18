use crate::config::Settings;
use crate::translate::{lang_label, translate_with};
use crate::ui::{render_lines, PopupState};

const MOCK_BODY: &str = r#"[[["你好，世界","Hello, world",null,null,10]],null,"en",null,null,null,1,[],[["en"],null,[1],["en"]]]"#;
pub fn run_demo() -> Result<(), String> {
    let translation = translate_with("Hello, world", &Settings::default(), |_, _| Ok(MOCK_BODY.to_string()))?;
    println!("header: {} -> {}", lang_label(&translation.source_lang), lang_label(&translation.target_lang));
    for line in render_lines(&PopupState::Result { translation, copied: false }) { println!("popup: {line}"); }
    Ok(())
}
