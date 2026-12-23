# float-trans

Select text in any Windows application and press `Ctrl+Alt+Q`. A floating card near the cursor shows the original text and its translation. float-trans is a native Win32 program written in Rust. It needs no runtime and the release executable is about 0.7 MB. The card and the settings window follow the Windows light/dark app theme and switch live when the theme changes.

## Usage

1. Start `float-trans.exe`. The program adds a notification area icon and registers the global hotkey. A second launch exits without starting another copy.
2. Select text in any application.
3. Press `Ctrl+Alt+Q`. The card appears near the pointer.

Chinese text translates to English. Other languages translate to Chinese.

Controls on the card:

- **复制** copies the translation to the clipboard.
- Press `Ctrl+Alt+G` to replace the original selection in the browser or Electron input box with the translation. The card shows this hotkey when replacement is available.
- Drag the card to move it.
- `Esc` or **×** closes the card.

Replacement works only when the original selection was copied fresh from a real edit selection, was at most 5000 characters. It pastes plain text with `Ctrl+V`, so terminal apps and inputs with other paste keys are not supported. Each translation result can replace the selection once. float-trans restores the previous clipboard contents after pasting.

When you trigger a translation, the program copies the selected text, reads the clipboard, and restores the previous text clipboard entry. If the selection cannot be copied, the program translates the current clipboard text instead. When both are empty, the card reports `未检测到选中文本`.

Tray icon actions:

- Right-click the icon and choose **翻译选中文本** to translate the selected text, **设置...** to open the settings window, or **退出** to stop the program.
- Double-click the icon to translate the selected text.
- Stop the program through **退出**, the tray icon, or `--quit` so the tray icon is removed cleanly. After an Explorer restart, float-trans adds its tray icon again.

## Configuration

The first launch creates `%USERPROFILE%\.float-trans\config.json`. Edit the file and restart the program, or right-click the tray icon and choose **设置...** to change the settings in the settings window. The settings window saves to the same file and applies changes immediately. In the settings window, click the **快捷键** field and press a key combination to record the hotkey. Choose **目标语言** from the dropdown list, enter the timeout in milliseconds, and enter a proxy port such as `8000` or an address in `host:port` form.

```json
{
  "hotkey": "ctrl+alt+q",
  "replace_hotkey": "ctrl+alt+g",
  "target_lang": "auto",
  "timeout_ms": 8000,
  "proxy": ""
}
```

| Key | Default | Meaning |
| --- | --- | --- |
| `hotkey` | `ctrl+alt+q` | Global hotkey. Join modifiers `ctrl`, `alt`, `shift`, and `win` with `+`, then add one key: `a-z`, `0-9`, `f1-f12`, or `space`. The settings window records the combination from the keyboard. |
| `replace_hotkey` | `ctrl+alt+g` | Global hotkey that replaces the original input selection with the translation. It must differ from `hotkey`. |
| `target_lang` | `auto` | Target language code. The settings window offers a dropdown list with `auto`, `zh-CN`, `en`, `ja`, `ko`, `fr`, `de`, `es`, and `ru`. `auto` translates Chinese to English and other languages to Chinese. |
| `timeout_ms` | `8000` | Timeout for one translation request, in milliseconds. |
| `proxy` | empty | Proxy address. Enter a port such as `8000` to use `127.0.0.1:8000`, or enter `host:port` such as `127.0.0.1:8000`. When empty, float-trans tries `HTTPS_PROXY`, `HTTP_PROXY`, and then the Windows system proxy. |

If another program already owns the configured hotkey, startup shows a dialog with the config file path. Pick another `hotkey` value and restart. A hotkey change in the settings window is registered immediately. When the new combination is already taken, the window shows an error and keeps the old hotkey.

## Updating

On startup and every 6 hours, float-trans checks the latest GitHub Release of the repository. When a release newer than the running version exists, a dialog shows the new version and asks whether to update now. Choose **是** to download `float-trans.exe` from the release, replace the running executable, and restart into the new version. Choose **否** to keep using the current version; the tray menu keeps **发现新版本 vX.Y.Z，点击更新** available for later.

The tray menu always offers **检查更新...** to check immediately and reports when the app is already up to date or when the check fails. The update replaces the running executable in place, so the program directory must be writable. If the new executable cannot be written or restarted, the previous executable is restored and the error is shown. The previous executable stays beside it as `float-trans.exe.old` until the restarted copy removes it.

The check follows the `https://github.com/EarthanLuo/float-trans/releases/latest` redirect and downloads the `float-trans.exe` asset attached to that release. Downloads use the configured timeout (at least 30 seconds) and proxy settings.

## Requirements

- Windows 10 version 1803 or later. float-trans uses the built-in `curl.exe` for HTTPS requests.
- Rust toolchain with a working linker. The project is tested with the GNU toolchain:

```sh
rustup toolchain install stable-x86_64-pc-windows-gnu
```

- Network access to `clients5.google.com`, `translate.googleapis.com`, `www.bing.com`, and `api.mymemory.translated.net`. Translation tries Google dict on `clients5.google.com`, Bing web translate, MyMemory, Google dict on `translate.googleapis.com`, then the older Google endpoint. Each route uses `timeout_ms`, with an overall cap of twice `timeout_ms`. When earlier routes fail, text is sent to the later providers, including MyMemory. Free endpoints can return `翻译请求过于频繁` when rate limited.

## Build

```sh
cargo test
cargo build --release
```

The executable is `target\release\float-trans.exe`. Copy this file to run float-trans on another computer. `Cargo.lock` pins the dependency versions.

## Troubleshooting

- `翻译请求过于频繁`: every translation route was rate limited. Wait and try again.
- `网络请求失败` or `翻译请求超时`: check the network connection. Set `proxy` in the config file when a system proxy is not detected.
- Startup dialog about the hotkey: another program owns the combination. Choose a different `hotkey` in the config file.
- No translation: select text first, or copy text to the clipboard before pressing the hotkey.

## CI and releases

Every push and pull request runs `cargo test --locked` and `cargo build --release --locked` on Windows through GitHub Actions. The workflow also uploads `float-trans.exe` as a build artifact.

To publish a version, update `Cargo.toml` and `CHANGELOG.md`, then push a matching tag such as `v0.2.0`. The release workflow checks that the tag matches the Cargo version, runs the tests, builds the executable, reads the release notes from `CHANGELOG.md`, and attaches `float-trans.exe` to a new GitHub Release.

See [CHANGELOG.md](CHANGELOG.md) for version history.

## License

MIT. See [LICENSE](LICENSE).

## Development flags

Run these commands with `cargo run -- <flag>`.

- `--demo`: run the translation pipeline with a mocked HTTP response. No network access, window, or clipboard access.
- `--once "text"`: translate text, print the result to stdout, and exit.
- `--preview "text" --seconds 4`: show the card with a live translation, then exit after the given number of seconds. This mode skips the single-instance check and tray icon.
- `--quit`: ask the running instance to exit cleanly and remove its tray icon.
- `--wait-for-pid <pid>`: wait for the given process to exit before starting. The built-in updater passes its own pid so the restarted copy takes over the single-instance lock and removes `float-trans.exe.old`.

Verification screenshots and local automation scripts stay in `verify/`, which is excluded from version control.
