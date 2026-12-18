use crate::config::Settings;
use std::ffi::OsString;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "EarthanLuo/float-trans";
const ASSET_NAME: &str = "float-trans.exe";
const DETACHED_PROCESS: u32 = 0x0000_0008;
const MIN_EXE_LEN: u64 = 100 * 1024;
const PE_HEAD_LEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

fn parse_segment(part: &str) -> Option<u64> {
    if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

/// Accepts `0.4.0`, `v0.4.0` or `V0.4.0`. Requires exactly three numeric segments.
pub fn parse_version(raw: &str) -> Option<Version> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let mut parts = stripped.split('.');
    let major = parse_segment(parts.next()?)?;
    let minor = parse_segment(parts.next()?)?;
    let patch = parse_segment(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version {
        major,
        minor,
        patch,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub tag: String,
    pub download_url: String,
}

/// Extract the release tag from a GitHub `/releases/tag/<tag>` URL.
pub fn tag_from_release_url(url: &str) -> Option<String> {
    let after = url.split_once("/releases/tag/")?.1;
    let after = after.split(['?', '#']).next().unwrap_or("");
    let tag = after.trim_end_matches('/');
    if tag.is_empty() || tag.contains('/') {
        return None;
    }
    Some(tag.to_string())
}

pub fn asset_url(tag: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/{tag}/{ASSET_NAME}")
}

pub fn evaluate_latest(current: &str, effective_url: &str) -> Result<Option<UpdateInfo>, String> {
    let tag = tag_from_release_url(effective_url)
        .ok_or_else(|| "无法确定最新版本号".to_string())?;
    let latest =
        parse_version(&tag).ok_or_else(|| format!("无法解析远端版本号：{tag}"))?;
    let current_version =
        parse_version(current).ok_or_else(|| format!("无法解析当前版本号：{current}"))?;
    if latest <= current_version {
        return Ok(None);
    }
    Ok(Some(UpdateInfo {
        version: latest.to_string(),
        tag: tag.clone(),
        download_url: asset_url(&tag),
    }))
}

pub fn check_for_update(settings: &Settings) -> Result<Option<UpdateInfo>, String> {
    let latest_url = format!("https://github.com/{REPO}/releases/latest");
    let effective =
        crate::http::http_get_effective_url(&latest_url, settings.timeout_ms, &settings.proxy)?;
    evaluate_latest(CURRENT_VERSION, &effective)
}

pub fn is_valid_pe(head: &[u8]) -> bool {
    if head.len() < 64 || &head[..2] != b"MZ" {
        return false;
    }
    let offset = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as usize;
    let Some(end) = offset.checked_add(4) else {
        return false;
    };
    if end > head.len() {
        return false;
    }
    &head[offset..end] == b"PE\0\0"
}

fn validate_exe_file(path: &Path) -> Result<(), String> {
    let invalid = || "下载的更新文件无效".to_string();
    let meta = std::fs::metadata(path).map_err(|_| invalid())?;
    if meta.len() < MIN_EXE_LEN {
        return Err(invalid());
    }
    let mut file = std::fs::File::open(path).map_err(|_| invalid())?;
    let mut head = vec![0u8; PE_HEAD_LEN];
    let read = file.read(&mut head).map_err(|_| invalid())?;
    if !is_valid_pe(&head[..read]) {
        return Err(invalid());
    }
    Ok(())
}

fn backup_path(exe: &Path) -> PathBuf {
    let mut os: OsString = exe.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

/// Swap the running exe for `downloaded`, keeping the previous binary at `<current_exe>.old`.
pub fn apply_update_with(
    current_exe: &Path,
    downloaded: &Path,
    old_pid: u32,
    spawn: impl FnOnce(&Path, u32) -> Result<(), String>,
) -> Result<(), String> {
    let backup = backup_path(current_exe);
    let _ = std::fs::remove_file(&backup);
    std::fs::rename(current_exe, &backup)
        .map_err(|e| format!("无法替换程序文件 {}：{e}", current_exe.display()))?;
    if let Err(e) = std::fs::copy(downloaded, current_exe) {
        let _ = std::fs::rename(&backup, current_exe);
        return Err(format!("无法写入新版本程序 {}：{e}", current_exe.display()));
    }
    if let Err(e) = spawn(current_exe, old_pid) {
        let _ = std::fs::remove_file(current_exe);
        let _ = std::fs::rename(&backup, current_exe);
        return Err(e);
    }
    Ok(())
}

pub fn spawn_restart(exe: &Path, old_pid: u32) -> Result<(), String> {
    Command::new(exe)
        .arg("--wait-for-pid")
        .arg(old_pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("无法启动新版本程序：{e}"))
}

pub fn install_update(info: &UpdateInfo, settings: &Settings) -> Result<(), String> {
    let dir = match crate::config::default_config_path().parent() {
        Some(parent) => parent.join("updates"),
        None => std::env::temp_dir().join("float-trans-updates"),
    };
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("无法创建更新目录 {}：{e}", dir.display()))?;
    let dest = dir.join(ASSET_NAME);
    let _ = std::fs::remove_file(&dest);
    let result = (|| {
        let timeout = settings.timeout_ms.max(30_000);
        crate::http::http_download(&info.download_url, &dest, timeout, &settings.proxy)?;
        validate_exe_file(&dest)?;
        let current =
            std::env::current_exe().map_err(|e| format!("无法定位当前程序：{e}"))?;
        apply_update_with(&current, &dest, std::process::id(), spawn_restart)
    })();
    let _ = std::fs::remove_file(&dest);
    result
}

/// Block until `pid` exits (30s cap). The restarted process waits on its predecessor
/// so it can take over the single-instance mutex and delete the backup exe.
pub fn wait_for_process_exit(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, 30_000);
            let _ = CloseHandle(handle);
        }
    }
}

pub fn cleanup_backup() {
    if let Ok(current) = std::env::current_exe() {
        let _ = std::fs::remove_file(backup_path(&current));
    }
}
