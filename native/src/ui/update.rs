use crate::devices::hid::wide;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{self, Command},
    ptr::{null, null_mut},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{core::HSTRING, Data::Json::JsonObject};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, WAIT_OBJECT_0},
    Networking::WinHttp::*,
    Storage::FileSystem::ReplaceFileW,
    System::Threading::{
        CreateEventW, OpenEventW, OpenProcess, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
        PROCESS_SYNCHRONIZE,
    },
    UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK},
};

const REPO: &str = "Cherishia/PeriLink";
const EXE: &str = "PeriLink.exe";
const LIMIT: usize = 32 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Release {
    pub tag: String,
    digest: String,
    size: usize,
}

fn version(tag: &str) -> Option<[u32; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut next = || {
        let part = parts.next()?;
        (!part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let result = [next()?, next()?, next()?];
    parts.next().is_none().then_some(result)
}

fn digest_value(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn check() -> Result<Option<Release>, String> {
    let bytes = get(
        "api.github.com",
        &format!("/repos/{REPO}/releases/latest"),
        512 * 1024,
    )?;
    parse_release(&bytes, version(env!("CARGO_PKG_VERSION")).unwrap())
}

fn parse_release(bytes: &[u8], current: [u32; 3]) -> Result<Option<Release>, String> {
    let body = std::str::from_utf8(bytes).map_err(|_| "发布信息不是 UTF-8")?;
    let release = JsonObject::Parse(&HSTRING::from(body)).map_err(|_| "无法读取发布信息")?;
    let tag = release
        .GetNamedString(&HSTRING::from("tag_name"))
        .map_err(|_| "发布信息缺少版本号")?
        .to_string_lossy();
    let latest = version(&tag).ok_or("发布版本号无法识别")?;
    if latest <= current {
        return Ok(None);
    }
    let assets = release
        .GetNamedArray(&HSTRING::from("assets"))
        .map_err(|_| "发布信息缺少下载文件")?;
    for index in 0..assets.Size().unwrap_or_default() {
        let Ok(asset) = assets.GetObjectAt(index) else {
            continue;
        };
        if asset
            .GetNamedString(&HSTRING::from("name"))
            .is_ok_and(|name| name == EXE)
        {
            let hash = asset
                .GetNamedString(&HSTRING::from("digest"))
                .map_err(|_| "该发布缺少 SHA-256 校验值")?
                .to_string_lossy();
            let digest = hash
                .strip_prefix("sha256:")
                .filter(|value| digest_value(value))
                .ok_or("该发布的 SHA-256 校验值无效")?
                .to_ascii_lowercase();
            let size = asset
                .GetNamedNumber(&HSTRING::from("size"))
                .unwrap_or_default();
            if !(1024.0..=LIMIT as f64).contains(&size) || size.fract() != 0.0 {
                return Err("发布文件大小无效".into());
            }
            return Ok(Some(Release {
                tag,
                digest,
                size: size as usize,
            }));
        }
    }
    Err("该版本未提供 PeriLink.exe".into())
}

struct Internet(*mut c_void);
impl Internet {
    fn new(handle: *mut c_void) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Internet {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn ok(value: i32) -> io::Result<()> {
    if value != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn get(host: &str, path: &str, max: usize) -> Result<Vec<u8>, String> {
    request(host, path, max, host == "github.com").map_err(|e| format!("GitHub 请求失败 · {e}"))
}

fn request(host: &str, path: &str, max: usize, redirect: bool) -> io::Result<Vec<u8>> {
    unsafe {
        let session = Internet::new(WinHttpOpen(
            wide("PeriLink").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        ok(WinHttpSetTimeouts(session.0, 6000, 6000, 6000, 12000))?;
        let connection = Internet::new(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0))?;
        let request = Internet::new(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        ok(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&policy as *const u32).cast(),
            4,
        ))?;
        ok(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        ok(WinHttpReceiveResponse(request.0, null_mut()))?;
        let mut status = 0u32;
        let mut size = 4;
        ok(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            null_mut(),
        ))?;
        if redirect && matches!(status, 301 | 302 | 303 | 307 | 308) {
            let mut buffer = [0u16; 8192];
            let mut len = (buffer.len() * 2) as u32;
            ok(WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_LOCATION,
                null(),
                buffer.as_mut_ptr().cast(),
                &mut len,
                null_mut(),
            ))?;
            let value = String::from_utf16_lossy(&buffer[..(len as usize / 2).min(buffer.len())]);
            let url = value.trim_end_matches('\0');
            let (host, path) = url
                .strip_prefix("https://")
                .and_then(|s| s.split_once('/'))
                .filter(|(host, _)| {
                    matches!(
                        *host,
                        "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
                    )
                })
                .ok_or_else(|| io::Error::other("发布文件重定向地址无效"))?;
            return self::request(host, &format!("/{path}"), max, false);
        }
        if status != 200 {
            return Err(io::Error::other(format!("HTTP {status}")));
        }
        let mut body = Vec::new();
        let mut buffer = [0u8; 16384];
        loop {
            let mut n = 0;
            ok(WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut n,
            ))?;
            if n == 0 {
                return Ok(body);
            }
            if body.len() + n as usize > max {
                return Err(io::Error::other("下载长度超出发布大小"));
            }
            body.extend_from_slice(&buffer[..n as usize]);
        }
    }
}

fn native_exe(bytes: &[u8]) -> bool {
    let u16_at = |n: usize| {
        bytes
            .get(n..n + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |n: usize| {
        bytes
            .get(n..n + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let Some(pe) = u32_at(0x3c)
        .map(|n| n as usize)
        .filter(|p| *p >= 64 && *p <= 1024 * 1024)
    else {
        return false;
    };
    bytes.starts_with(b"MZ")
        && bytes.get(pe..pe + 4) == Some(b"PE\0\0")
        && u16_at(pe + 4) == Some(0x8664)
        && u16_at(pe + 24) == Some(0x20b)
        && u16_at(pe + 20).is_some_and(|n| n >= 240)
        && u32_at(pe + 24 + 112 + 14 * 8) == Some(0)
        && u32_at(pe + 24 + 112 + 14 * 8 + 4) == Some(0)
}

fn verify(bytes: &[u8], digest: &str, size: usize) -> Result<(), String> {
    if bytes.len() != size || format!("{:x}", Sha256::digest(bytes)) != digest {
        return Err("发布文件 SHA-256 校验失败".into());
    }
    if !native_exe(bytes) {
        return Err("该发布不是兼容的 PeriLink x64 原生版本".into());
    }
    Ok(())
}

pub(super) fn download(release: Release) -> Result<(), String> {
    let data = get(
        "github.com",
        &format!("/{REPO}/releases/download/{}/{EXE}", release.tag),
        release.size,
    )?;
    verify(&data, &release.digest, release.size)?;
    stage(&data, &release).map_err(|error| format!("无法准备更新 · {error}"))
}

fn stage(bytes: &[u8], release: &Release) -> io::Result<()> {
    let target = std::env::current_exe()?;
    if target.file_name().and_then(|n| n.to_str()) != Some(EXE) {
        return Err(io::Error::other("请从 PeriLink.exe 启动应用"));
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let token = format!("{}-{nonce}", process::id());
    let area = target.with_file_name(format!("PeriLink.update-{token}"));
    fs::create_dir(&area)?;
    let result = (|| {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(area.join("new.exe"))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        let helper = area.join("Updater.exe");
        fs::copy(&target, &helper)?;
        Command::new(helper)
            .arg("--apply-update")
            .arg(&token)
            .arg(&release.digest)
            .arg(release.size.to_string())
            .current_dir(&area)
            .spawn()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(area.join("new.exe"));
        let _ = fs::remove_file(area.join("Updater.exe"));
        let _ = fs::remove_dir(&area);
    }
    result
}

fn token_pid(token: &str) -> Option<u32> {
    let (pid, nonce) = token.split_once('-')?;
    if pid.is_empty()
        || nonce.is_empty()
        || nonce.len() > 39
        || !nonce.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    pid.parse::<u32>().ok().filter(|value| *value != 0)
}

fn paths(token: &str) -> Option<(PathBuf, PathBuf)> {
    let own = std::env::current_exe().ok()?;
    let area = own.parent()?;
    if own.file_name()?.to_str()? != "Updater.exe"
        || area.file_name()?.to_str()? != format!("PeriLink.update-{token}")
    {
        return None;
    }
    Some((area.to_owned(), area.parent()?.join(EXE)))
}

fn path_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn event_name(token: &str) -> Vec<u16> {
    wide(&format!("Local\\PeriLink.Ready.{token}"))
}

pub(super) fn apply(args: &[String]) -> bool {
    if args.get(1).map(String::as_str) != Some("--apply-update") {
        return false;
    }
    let result = (|| {
        let token = args.get(2).ok_or("缺少更新标识")?;
        let pid = token_pid(token).ok_or("更新标识无效")?;
        let digest = args
            .get(3)
            .filter(|d| digest_value(d))
            .ok_or("更新校验值无效")?;
        let size = args
            .get(4)
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| (1024..=LIMIT).contains(n))
            .ok_or("更新文件大小无效")?;
        let (area, target) = paths(token).ok_or("更新目录无效")?;
        let next = area.join("new.exe");
        let backup = area.join("previous.exe");
        let bytes = fs::read(&next).map_err(|e| e.to_string())?;
        verify(&bytes, digest, size)?;
        unsafe {
            let old = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !old.is_null() {
                let result = WaitForSingleObject(old, 20000);
                CloseHandle(old);
                if result != WAIT_OBJECT_0 {
                    return Err("正在运行的 PeriLink 未退出".into());
                }
            }
            let ready = CreateEventW(null(), 1, 0, event_name(token).as_ptr());
            if ready.is_null() {
                return Err("无法确认更新启动状态".into());
            }
            let collision = GetLastError() == ERROR_ALREADY_EXISTS;
            let result = (|| {
                if collision {
                    return Err("更新标识已在使用".into());
                }
                if let Err(error) = ok(ReplaceFileW(
                    path_wide(&target).as_ptr(),
                    path_wide(&next).as_ptr(),
                    path_wide(&backup).as_ptr(),
                    0,
                    null_mut(),
                    null_mut(),
                )) {
                    let _ = Command::new(&target).spawn();
                    return Err(format!("无法替换 PeriLink.exe · {error}"));
                }
                let launched = match Command::new(&target)
                    .arg("--update-ready")
                    .arg(token)
                    .spawn()
                {
                    Ok(mut child) => {
                        let started = WaitForSingleObject(ready, 12000) == WAIT_OBJECT_0;
                        if !started {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                        started
                    }
                    Err(_) => false,
                };
                if launched {
                    let _ = fs::remove_file(&backup);
                    return Ok(());
                }
                ok(ReplaceFileW(
                    path_wide(&target).as_ptr(),
                    path_wide(&backup).as_ptr(),
                    null(),
                    0,
                    null_mut(),
                    null_mut(),
                ))
                .map_err(|e| format!("新版未能启动，备份位于 {} · {e}", backup.display()))?;
                let _ = Command::new(&target).spawn();
                Err("新版未能启动，已恢复原版本".into())
            })();
            CloseHandle(ready);
            result
        }
    })();
    if let Err(error) = result {
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(&error).as_ptr(),
                wide("PeriLink · 更新").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    true
}

pub(super) fn ready(args: &[String]) {
    let Some(token) = args
        .windows(2)
        .find(|pair| pair[0] == "--update-ready")
        .map(|pair| &pair[1])
    else {
        return;
    };
    if token_pid(token).is_none() {
        return;
    }
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, event_name(token).as_ptr());
        if !event.is_null() {
            SetEvent(event);
            CloseHandle(event);
            if let Ok(exe) = std::env::current_exe() {
                let area = exe.with_file_name(format!("PeriLink.update-{token}"));
                std::thread::spawn(move || {
                    for _ in 0..25 {
                        std::thread::sleep(std::time::Duration::from_millis(120));
                        if fs::remove_file(area.join("Updater.exe")).is_ok() {
                            let _ = fs::remove_dir(&area);
                            break;
                        }
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_and_asset_validation() {
        let _com = crate::audio::Apartment::enter().unwrap();
        let hash = "a".repeat(64);
        let response = format!(
            r#"{{"tag_name":"v0.21.2","assets":[{{"name":"PeriLink.exe","size":1234,"digest":"sha256:{hash}"}}]}}"#
        );
        assert_eq!(
            parse_release(response.as_bytes(), [0, 20, 1])
                .unwrap()
                .unwrap()
                .digest,
            hash
        );
        assert!(parse_release(response.as_bytes(), [0, 21, 2])
            .unwrap()
            .is_none());
        assert!(parse_release(response.replace("1234", "40").as_bytes(), [0, 20, 1]).is_err());
        assert!(verify(&[0; 1024], &hash, 1024).is_err());
        assert!(version("v0.20.1-beta").is_none());
        assert!(token_pid("3-17").is_some());
        assert!(token_pid("3-..").is_none());
    }
}
