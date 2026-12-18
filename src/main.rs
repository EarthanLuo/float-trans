#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use float_trans::config::{default_config_path, ensure_config_file, load_settings};
use float_trans::{demo, translate, ui};

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}
fn has(args: &[String], flag: &str) -> bool { args.iter().any(|a| a == flag) }
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = arg(&args, "--wait-for-pid").and_then(|s| s.parse().ok()) { float_trans::update::wait_for_process_exit(pid); }
    if has(&args, "--quit") {
        use float_trans::tray::MENU_QUIT;
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_COMMAND};
        use windows::core::PCWSTR;
        let class: Vec<u16> = "FloatTransPopup\0".encode_utf16().collect();
        unsafe {
            if let Ok(hwnd) = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) {
                let _ = PostMessageW(hwnd, WM_COMMAND, WPARAM(MENU_QUIT as usize), LPARAM(0));
            }
        }
        return;
    }
    if has(&args, "--demo") {
        if let Err(e) = demo::run_demo() { eprintln!("demo failed: {e}"); std::process::exit(1); }
        return;
    }
    let config_path = default_config_path();
    let settings = load_settings(&config_path).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1); });
    let _ = ensure_config_file(&config_path, &settings);
    if let Some(text) = arg(&args, "--once") {
        match translate::translate(&text, &settings) {
            Ok(t) => println!("{}", t.translated),
            Err(e) => { eprintln!("{e}"); std::process::exit(1); }
        }
        return;
    }
    if let Some(text) = arg(&args, "--preview") {
        let seconds = arg(&args, "--seconds").and_then(|s| s.parse().ok()).unwrap_or(4);
        if let Err(e) = ui::preview(&text, settings, seconds) { eprintln!("{e}"); std::process::exit(1); }
        return;
    }
    if let Err(e) = ui::run(settings) { eprintln!("{e}"); std::process::exit(1); }
}
