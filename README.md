# float-trans

Select text in any Windows app, press `Ctrl+Alt+Q`, and a floating card near the cursor shows the translation. A native Win32 Rust app with no runtime install and a ~1.6 MB exe.

## Use

- Select text in any application.
- Press `Ctrl+Alt+Q`. The card appears near the cursor with the source text and translation.
- `Esc`, the `×` button, or clicking elsewhere dismisses it. Drag the card to move it. `复制` copies the translation.
- The tray icon menu has `翻译选中文本` and `退出`; double-clicking the tray icon also translates.
- Direction is automatic: Chinese to English, other languages to Chinese.

## Config

First run creates `%USERPROFILE%\.float-trans\config.json`:

```json
{
  "hotkey": "ctrl+alt+q",
  "target_lang": "auto",
  "timeout_ms": 8000,
  "proxy": ""
}
```

- `hotkey`: modifiers `ctrl`, `alt`, `shift`, `win` plus one key `a-z`, `0-9`, `f1-f12`, or `space`. If the combination is already taken, startup shows an error and suggests editing this file.
- `target_lang`: `auto`, or a code such as `en` or `zh-CN`.
- `proxy`: `host:port`. Empty uses `HTTPS_PROXY` / `HTTP_PROXY`, then the Windows system proxy.

## Build

Requires the GNU Rust toolchain (`rustup toolchain install stable-x86_64-pc-windows-gnu`) and Windows 10 1803+ (`curl.exe` is used for HTTPS).

```sh
cargo test
cargo build --release
```

The exe is `target/release/float-trans.exe`.

Dev flags (`cargo run -- ...`): `--demo` (mocked pipeline), `--once "text"` (print translation), `--preview "text" --seconds 4` (show the card for a screenshot check).
