//! Versioned, local-user-protected site policy. A failed decrypt, future
//! version or conflicting external update never falls back to writing defaults.
use super::rules::{self, Filter, Installed};
use crate::model::{Fallible, Id};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const SCHEMA: u32 = 1;
const LIMIT: usize = 8 * 1024 * 1024;
const FILE_LIMIT: usize = 12 * 1024 * 1024;

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Look {
    #[serde(default)]
    pub font: String,
    pub size: u16,
    pub width: u16,
    pub hidden: Vec<String>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Playback {
    pub volume: u8,
    pub rate: u16,
    #[serde(default)]
    pub subtitle: Option<u16>,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            volume: 100,
            rate: 100,
            subtitle: None,
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Site {
    #[serde(default)]
    pub dark: Option<bool>,
    pub deny: bool,
    pub media: Option<Playback>,
    pub auto_pip: bool,
    #[serde(default)]
    pub bookmark: Option<super::media::Mark>,
    #[serde(default)]
    pub quiet_until: u64,
    pub look: Look,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    pub(super) credentials: Vec<super::vault::Entry>,
    pub filter: Option<Filter>,
    pub previous: Option<Filter>,
    pub items: Vec<Installed>,
    pub origins: BTreeMap<String, Site>,
    pub third_party: Option<bool>,
    pub english: Option<bool>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Book {
    pub revision: u64,
    pub seq: u64,
    pub environments: BTreeMap<Id, Policy>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema: u32,
    dpapi_user: String,
}
#[derive(Clone)]
pub struct Destination {
    path: PathBuf,
    stamp: Option<String>,
}
pub fn selector(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 240
        && !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "*" | "html" | "body" | ":root"
        )
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "#._>: -()".contains(c))
}
pub fn font_name(s: &str) -> bool {
    s.chars().count() <= 64
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-'))
}
impl Book {
    pub fn dark(&self, id: Id, origin: &str) -> bool {
        self.site(id, origin)
            .and_then(|s| s.dark)
            .unwrap_or_else(|| self.policy(id).is_some_and(|s| s.dark))
    }
    pub fn policy(&self, id: Id) -> Option<&Policy> {
        self.environments.get(&id)
    }
    pub fn policy_mut(&mut self, id: Id) -> &mut Policy {
        self.environments.entry(id).or_default()
    }
    pub fn site(&self, id: Id, origin: &str) -> Option<&Site> {
        self.policy(id)?.origins.get(origin)
    }
    pub fn site_mut(&mut self, id: Id, origin: &str) -> &mut Site {
        self.policy_mut(id)
            .origins
            .entry(origin.to_owned())
            .or_default()
    }
    pub fn item(&self, env: Id, key: Id) -> Option<&Installed> {
        self.policy(env)?.items.iter().find(|v| v.id == key)
    }
    pub fn item_mut(&mut self, env: Id, key: Id) -> Fallible<&mut Installed> {
        self.policy_mut(env)
            .items
            .iter_mut()
            .find(|p| p.id == key)
            .ok_or("该项已移除，请刷新列表".into())
    }
    fn validate(&self) -> Fallible {
        let mut keys = BTreeSet::new();
        for (&id, p) in &self.environments {
            if id == 0
                || p.items.len() > rules::MAX_PACKAGES
                || p.origins.len() > 512
                || !p.filter.iter().chain(p.previous.iter()).all(Filter::valid)
            {
                return Err("站点配置格式无效或超过上限".into());
            }
            for (o, site) in &p.origins {
                if rules::origin(o).as_deref() != Some(o.as_str())
                    || site.media.is_some_and(|m| {
                        m.volume > 100
                            || !(25..=400).contains(&m.rate)
                            || m.subtitle.is_some_and(|v| v > 128)
                    })
                    || site.bookmark.is_some_and(|point| !point.valid())
                    || !font_name(&site.look.font)
                    || site.look.size > 48
                    || site.look.width > 1800
                    || site.look.hidden.len() > 32
                    || !site.look.hidden.iter().all(|s| selector(s))
                {
                    return Err("站点范围或排版数据错误".into());
                }
            }
            if p.credentials.len() > 512
                || p.credentials
                    .iter()
                    .any(|v| v.id == 0 || v.id > self.seq || !keys.insert(v.id) || !v.valid())
            {
                return Err("密码记录格式异常，已保留原件".into());
            }
            for item in &p.items {
                if item.id == 0
                    || item.id > self.seq
                    || !keys.insert(item.id)
                    || !item.active.verify()
                    || !item.previous.iter().all(|v| v.verify())
                    || item.grants.len() > 128
                    || !item
                        .grants
                        .keys()
                        .chain(item.store.keys())
                        .chain(item.previous_store.keys())
                        .all(|o| rules::origin(o).as_deref() == Some(o.as_str()))
                    || item
                        .store
                        .values()
                        .chain(item.previous_store.values())
                        .any(|v| {
                            !v.is_object()
                                || serde_json::to_vec(v)
                                    .map_or(true, |v| v.len() > rules::MAX_STORE)
                        })
                {
                    return Err("脚本内容、存储或授权校验失败".into());
                }
            }
        }
        Ok(())
    }
}

fn read_file(path: &Path) -> Fallible<Option<Vec<u8>>> {
    zhi_data::check_local(path).map_err(|_| "站点配置目录或文件位置异常，已保留原件")?;
    if !path.try_exists().map_err(|_| "无法核对站点配置位置")? {
        return Ok(None);
    }
    let file = zhi_data::open_local(path).map_err(|_| "无法读取站点配置，已保留原件")?;
    let mut bytes = Vec::new();
    file.take((FILE_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法完整读取站点配置")?;
    if bytes.is_empty() || bytes.len() > FILE_LIMIT {
        return Err("站点配置大小异常，已锁定".into());
    }
    Ok(Some(bytes))
}
pub(super) fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each mutable byte belongs to this live output buffer.
        unsafe { std::ptr::write_volatile(byte, 0) }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}
fn protect(input: &[u8], file: &Path, encrypt: bool) -> Fallible<Vec<u8>> {
    let scope = format!(
        "zhi.site/{SCHEMA}/{}",
        file.to_string_lossy().to_lowercase()
    );
    protect_scoped(input, &scope, encrypt)
}
pub(super) fn protect_scoped(input: &[u8], scope: &str, encrypt: bool) -> Fallible<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr().cast_mut(),
    };
    let source = blob(input);
    let entropy = blob(scope.as_bytes());
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: DPAPI borrows both fixed buffers for this call only. The returned
    // local allocation is read once, overwritten and freed before we return.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &source,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return Err("Windows 无法验证当前用户或资料目录，站点配置未改动".into());
        }
        let bytes = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let value = bytes.to_vec();
        wipe(bytes);
        LocalFree(out.pbData.cast());
        Ok(value)
    }
}
impl Destination {
    pub fn load(root: &Path) -> Fallible<(Self, Book)> {
        let _directory =
            zhi_data::hold_local_directory(root).map_err(|_| "站点配置目录不可用，已保留原件")?;
        let mut dest = Self {
            path: root.join("sites-v1.json"),
            stamp: None,
        };
        let Some(raw) = read_file(&dest.path)? else {
            return Ok((dest, Book::default()));
        };
        let envelope: Envelope =
            serde_json::from_slice(&raw).map_err(|_| "站点配置无法识别，保留原件")?;
        if envelope.schema != SCHEMA {
            return Err("站点配置版本不同，已锁定并保留原件".into());
        }
        let sealed = STANDARD
            .decode(envelope.dpapi_user)
            .map_err(|_| "站点配置密文损坏")?;
        let mut plain = protect(&sealed, &dest.path, false)?;
        let parsed = serde_json::from_slice::<Book>(&plain);
        wipe(&mut plain);
        let book = parsed.map_err(|_| "站点数据无法解析，原件未改变")?;
        book.validate()?;
        dest.stamp = Some(rules::digest(&raw));
        Ok((dest, book))
    }
    pub fn commit(mut self, book: Book) -> Fallible<(Self, Book)> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        // Hold a directory-chain lease through the final rename. A junction
        // or directory swap must not redirect a save or its cleanup.
        let _directory =
            zhi_data::hold_local_directory(self.path.parent().ok_or("站点配置位置异常")?)
                .map_err(|_| "站点配置目录已改变，已保留原件")?;
        book.validate()?;
        let mut bytes = serde_json::to_vec(&book).map_err(|_| "无法编码站点配置")?;
        if bytes.len() > LIMIT {
            wipe(&mut bytes);
            return Err("站点配置超过 8 MiB，请先移除不再使用的项目".into());
        }
        let sealed = protect(&bytes, &self.path, true);
        wipe(&mut bytes);
        let payload = serde_json::to_vec(&Envelope {
            schema: SCHEMA,
            dpapi_user: STANDARD.encode(sealed?),
        })
        .map_err(|_| "无法保存站点配置")?;
        if read_file(&self.path)?.as_deref().map(rules::digest) != self.stamp {
            return Err("站点配置已被其他程序修改，保留双方内容，请重启后核对".into());
        }
        let mut salt = [0; 8];
        getrandom::fill(&mut salt).map_err(|_| "无法创建临时站点配置")?;
        let staging = self
            .path
            .with_extension(format!("{:016x}.tmp", u64::from_le_bytes(salt)));
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&staging)
            .map_err(|_| "无法新建站点配置，请检查目录权限")?;
        let result = file.write_all(&payload).and_then(|_| file.sync_all());
        drop(file);
        if result.is_err()
            || !read_file(&staging).is_ok_and(|raw| raw.as_deref() == Some(payload.as_slice()))
        {
            let _ = fs::remove_file(&staging);
            return Err("站点配置临时文件无效，原设置保持不变".into());
        }
        // Re-check after the potentially slow disk flush. A changed or
        // unreadable destination must not be replaced by a stale save.
        if !read_file(&self.path).is_ok_and(|raw| raw.as_deref().map(rules::digest) == self.stamp) {
            let _ = fs::remove_file(&staging);
            return Err("站点配置在写入期间已变更，请重启核对".into());
        }
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let (from, to) = (wide(&staging), wide(&self.path));
        let flags = MOVEFILE_WRITE_THROUGH
            | if self.stamp.is_some() {
                MOVEFILE_REPLACE_EXISTING
            } else {
                0
            };
        // SAFETY: both paths are terminated local UTF-16 buffers on one volume.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
            let _ = fs::remove_file(&staging);
            return Err("未能写入站点配置，原设置保持不变".into());
        }
        self.stamp = Some(rules::digest(&payload));
        Ok((self, book))
    }
}
