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
pub struct Version { pub major: u64, pub minor: u64, pub patch: u64 }
impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}.{}.{}", self.major, self.minor, self.patch) }
}
pub fn parse_version(raw: &str) -> Option<Version> {
    let s = raw.trim();
    let s = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
    let seg = |p: &str| if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) { None } else { p.parse().ok() };
    let mut it = s.split('.');
    let v = Version { major: seg(it.next()?)?, minor: seg(it.next()?)?, patch: seg(it.next()?)? };
    it.next().is_none().then_some(v)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo { pub version: String, pub tag: String, pub download_url: String }
pub fn tag_from_release_url(url: &str) -> Option<String> {
    let after = url.split_once("/releases/tag/")?.1.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    (after.is_empty() || after.contains('/')).then_some(()).map_or_else(|| Some(after.to_string()), |_| None)
}
pub fn asset_url(tag: &str) -> String { format!("https://github.com/{REPO}/releases/download/{tag}/{ASSET_NAME}") }
pub fn evaluate_latest(current: &str, effective_url: &str) -> Result<Option<UpdateInfo>, String> {
    let tag = tag_from_release_url(effective_url).ok_or_else(|| "无法确定最新版本号".to_string())?;
    let latest = parse_version(&tag).ok_or_else(|| format!("无法解析远端版本号：{tag}"))?;
    let cur = parse_version(current).ok_or_else(|| format!("无法解析当前版本号：{current}"))?;
    if latest <= cur { return Ok(None); }
    Ok(Some(UpdateInfo { version: latest.to_string(), tag: tag.clone(), download_url: asset_url(&tag) }))
}
pub fn check_for_update(settings: &Settings) -> Result<Option<UpdateInfo>, String> {
    let url = format!("https://github.com/{REPO}/releases/latest");
    evaluate_latest(CURRENT_VERSION, &crate::http::http_get_effective_url(&url, settings.timeout_ms, &settings.proxy)?)
}
pub fn is_valid_pe(head: &[u8]) -> bool {
    if head.len() < 64 || &head[..2] != b"MZ" { return false; }
    let off = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as usize;
    off.checked_add(4).is_some_and(|e| e <= head.len() && &head[off..e] == b"PE\0\0")
}
fn validate_exe_file(path: &Path) -> Result<(), String> {
    let invalid = || "下载的更新文件无效".to_string();
    if std::fs::metadata(path).map_err(|_| invalid())?.len() < MIN_EXE_LEN { return Err(invalid()); }
    let mut head = vec![0u8; PE_HEAD_LEN];
    let read = std::fs::File::open(path).map_err(|_| invalid())?.read(&mut head).map_err(|_| invalid())?;
    if is_valid_pe(&head[..read]) { Ok(()) } else { Err(invalid()) }
}
fn backup_path(exe: &Path) -> PathBuf {
    let mut os: OsString = exe.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}
pub fn apply_update_with(current: &Path, downloaded: &Path, old_pid: u32, spawn: impl FnOnce(&Path, u32) -> Result<(), String>) -> Result<(), String> {
    let backup = backup_path(current);
    let _ = std::fs::remove_file(&backup);
    std::fs::rename(current, &backup).map_err(|e| format!("无法替换程序文件 {}：{e}", current.display()))?;
    if let Err(e) = std::fs::copy(downloaded, current) {
        let _ = std::fs::rename(&backup, current);
        return Err(format!("无法写入新版本程序 {}：{e}", current.display()));
    }
    if let Err(e) = spawn(current, old_pid) {
        let _ = std::fs::remove_file(current);
        let _ = std::fs::rename(&backup, current);
        return Err(e);
    }
    Ok(())
}
pub fn spawn_restart(exe: &Path, old_pid: u32) -> Result<(), String> {
    Command::new(exe).arg("--wait-for-pid").arg(old_pid.to_string())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS).spawn().map(|_| ()).map_err(|e| format!("无法启动新版本程序：{e}"))
}
pub fn install_update(info: &UpdateInfo, settings: &Settings) -> Result<(), String> {
    let dir = crate::config::default_config_path().parent().map(|p| p.join("updates")).unwrap_or_else(|| std::env::temp_dir().join("float-trans-updates"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建更新目录 {}：{e}", dir.display()))?;
    let dest = dir.join(ASSET_NAME);
    let _ = std::fs::remove_file(&dest);
    let result = (|| {
        crate::http::http_download(&info.download_url, &dest, settings.timeout_ms.max(30_000), &settings.proxy)?;
        validate_exe_file(&dest)?;
        let current = std::env::current_exe().map_err(|e| format!("无法定位当前程序：{e}"))?;
        apply_update_with(&current, &dest, std::process::id(), spawn_restart)
    })();
    let _ = std::fs::remove_file(&dest);
    result
}
pub fn wait_for_process_exit(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, 30_000);
            let _ = CloseHandle(h);
        }
    }
}
pub fn cleanup_backup() {
    if let Ok(current) = std::env::current_exe() { let _ = std::fs::remove_file(backup_path(&current)); }
}
