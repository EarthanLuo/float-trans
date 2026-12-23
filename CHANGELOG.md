# Changelog

All notable changes to float-trans are documented in this file.

## [0.7.0] - 2026-12-23

### Added

- The floating card and the settings window follow the Windows light/dark app theme and switch live when the theme changes.
- The card has rounded corners, a drop shadow, pill copy/close buttons with hover states, and a boxed source region.
- The settings window has themed colors, custom field borders with focus highlight, owner-draw Save/Cancel buttons, and a themed target-language dropdown.

### Changed

- Setting `FLOAT_TRANS_THEME=dark|light` overrides the detected system theme for testing.
- The release executable is about 0.7 MB.

### Fixed

- Global hotkeys are released while the settings window is open, so recording a combination that is already registered no longer opens the card and leaves the hotkey field unresponsive.
- The window class and title strings now include the terminating null, so `FindWindow` and `--quit` work reliably.

## [0.6.0] - 2026-12-18

### Added

- The executable now carries the application icon at 16 to 256 px, so Explorer, the taskbar and Alt+Tab show it instead of the default executable icon.
- Windows version information (file description, product name, file and product version, original filename, copyright) is embedded and shown in Explorer's file properties.
- A dependency-free `build.rs` embeds the icon and version resource without `windres` or `rc.exe`, matching the minimal GNU toolchain used by CI.

### Changed

- The tray icon is picked from the multi-resolution icon set, preferring the 32x32 image.

## [0.5.0] - 2026-12-18

### Changed

- Halved the Rust source size by consolidating duplicated UI, clipboard, HTTP, and update code paths.
- Improved translation pipeline and response parsing speed with a bounded parse-result cache.
- Release builds now use LTO, a single codegen unit, stripped symbols, and abort-on-panic, reducing the executable from about 1.8 MB to about 0.6 MB.
- Reduced steady-state memory usage compared with 0.4.0.

## [0.4.0] - 2026-12-18

### Changed

- Maintenance release with the same features as 0.3.0. It exercises the built-in updater from an installed 0.3.0 build.

## [0.3.0] - 2026-12-18

### Added

- Automatic check of the latest GitHub Release on startup (after a short delay) and every 6 hours.
- Update prompt with one-click download of the release `float-trans.exe`, in-place executable replacement, and automatic restart into the new version. The previous executable is restored if writing or restarting fails.
- Tray menu entries **检查更新...** and **发现新版本 vX.Y.Z，点击更新** when a newer release is available.
- `--wait-for-pid <pid>` startup flag used by the restarted process to wait for its predecessor.

## [0.2.0] - 2026-12-16

### Added

- Replace hotkey (`Ctrl+Alt+G` by default) to replace the original selection in the source input with the translation.
- Automatic fallback across translation routes: Google dict on `clients5.google.com`, Bing web translate, MyMemory, Google dict on `translate.googleapis.com`, and the older Google endpoint.
- Full clipboard snapshot and restore across text, image, and file-list formats.
- Second hotkey field in the settings window with duplicate-hotkey validation.
- Card footer hint for the replace hotkey and transient success or failure feedback.

### Changed

- Replacement verification keeps the raw selection text, so selections with surrounding whitespace or trailing newlines remain replaceable.
- Bing web translation caches its session and reuses it for 25 minutes.
- Per-route timeouts use `timeout_ms` with an overall cap of twice `timeout_ms`.

### Fixed

- Google translate requests returning HTTP 429 on the legacy endpoint no longer block translation.
- Selections copied from browser contenteditable inputs with trailing newlines can now be replaced.
- Non-text clipboard contents are preserved after selection capture and replacement.

### Limitations

- Replacement targets browser and Electron plain-text inputs using `Ctrl+V`. Terminal and TUI applications are not supported.
- Each translation result can replace the selection once and only when the source selection is at most 5000 characters.

## [0.1.0]

- Initial standalone Win32 translation popup with a global hotkey, tray icon, settings window, proxy support, and clipboard copy.
