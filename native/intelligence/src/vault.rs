//! Windows DPAPI current-user protection, bound to one connection.
use crate::{Connection, Route};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub struct Credential {
    binding: String,
    key: Zeroizing<String>,
    pub(crate) plan: Option<PlanPermit>,
}

#[derive(Clone)]
pub(crate) struct PlanPermit {
    pub model: String,
    pub route: Route,
    pub expires: u64,
    pub active: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl PlanPermit {
    pub fn valid(&self, c: &Connection, r: &Route) -> bool {
        self.active.load(std::sync::atomic::Ordering::Acquire)
            && self.model == c.model
            && self.route == *r
            && std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .is_ok_and(|time| time.as_secs().saturating_add(10) < self.expires)
    }
}

impl Credential {
    pub fn new(c: &Connection, key: String) -> Result<Self, String> {
        let key = Zeroizing::new(key);
        if c.chatgpt_registration.is_some() {
            return Err("套餐授权不能使用普通 API 密钥".into());
        }
        if key.is_empty()
            || key.len() > 8192
            || !key.bytes().all(|b| b.is_ascii_graphic())
            || [&c.name, &c.base, &c.model]
                .iter()
                .any(|part| part.contains(key.as_str()))
        {
            return Err("密钥无效，或出现在非保密字段中".into());
        }
        Ok(Self {
            binding: c.binding()?,
            key,
            plan: None,
        })
    }
    pub(crate) fn subscription(
        c: &Connection,
        token: &str,
        permit: PlanPermit,
    ) -> Result<Self, String> {
        if c.chatgpt_registration.is_none()
            || token.is_empty()
            || !token.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("套餐凭据或模型无效".into());
        }
        Ok(Self {
            binding: c.binding()?,
            key: Zeroizing::new(token.to_owned()),
            plan: Some(permit),
        })
    }

    pub fn seal(&self) -> Result<String, String> {
        if self.plan.is_some() {
            return Err("套餐凭据仅允许随账号加密保存".into());
        }
        seal_bytes(&self.binding, self.key.as_bytes())
    }

    pub fn open(c: &Connection, sealed: &str) -> Result<Self, String> {
        let bytes = open_bytes(&c.binding()?, sealed)?;
        let s = std::str::from_utf8(&bytes).map_err(|_| LOCKED)?;
        Self::new(c, s.to_owned())
    }

    pub(crate) fn get(
        c: &Connection,
        key: Option<&Credential>,
    ) -> Result<Zeroizing<String>, String> {
        if let Some(k) = key {
            if k.binding != c.binding()? {
                return Err("接收方已改变，请为新服务另行授权".into());
            }
            return Ok(k.key.clone());
        }
        if !c.is_local() {
            return Err("远程模型缺少已授权的密钥".into());
        }
        Ok(Zeroizing::new(String::new()))
    }
}

const LOCKED: &str = "凭据已锁定，原件仍保留。请检查当前 Windows 用户、服务地址及保护数据";

pub(crate) fn seal_bytes(binding: &str, plain: &[u8]) -> Result<String, String> {
    let data = crypt(plain, &Sha256::digest(binding.as_bytes()), true)?;
    let sealed = format!("zhi5.dpapi.1.{}", STANDARD.encode(&*data));
    if sealed.len() > 256 * 1024 {
        return Err("凭据记录过大，无法安全保存".into());
    }
    Ok(sealed)
}

pub(crate) fn open_bytes(binding: &str, sealed: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    if sealed.len() > 256 * 1024 {
        return Err(LOCKED.into());
    }
    let data = STANDARD
        .decode(sealed.strip_prefix("zhi5.dpapi.1.").ok_or(LOCKED)?)
        .map_err(|_| LOCKED)?;
    crypt(&data, &Sha256::digest(binding.as_bytes()), false)
}

#[cfg(windows)]
fn crypt(input: &[u8], entropy: &[u8], encrypt: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    use zeroize::Zeroize;
    if input.is_empty() || input.len() > if encrypt { 160 * 1024 } else { 192 * 1024 } {
        return Err(LOCKED.into());
    }
    let blob = |bytes: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let source = blob(input);
    let context = blob(entropy);
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: DPAPI borrows immutable buffers synchronously and allocates the
    // output via LocalAlloc. Copy out, wipe and free exactly once on success.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &source,
                null(),
                &context,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                &context,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(LOCKED.into());
        }
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(not(windows))]
fn crypt(_: &[u8], _: &[u8], _: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    Err("此构建缺少系统凭据保护，不保存密钥".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::Protocol;
    #[test]
    fn dpapi_is_scoped_to_one_endpoint_and_identity() {
        let c = Connection::new(27, "模型", Protocol::Chat, "https://one.invalid", "demo");
        let key = "synthetic-key-0000001";
        let sealed = Credential::new(&c, key.to_owned()).unwrap().seal().unwrap();
        assert!(!sealed.contains(key));
        let opened = Credential::open(&c, &sealed).unwrap();
        assert_eq!(Credential::get(&c, Some(&opened)).unwrap().as_str(), key);
        for other in [
            Connection {
                base: "https://other.invalid".into(),
                ..c.clone()
            },
            Connection { id: 4, ..c.clone() },
            Connection {
                protocol: Protocol::Responses,
                ..c.clone()
            },
        ] {
            assert!(Credential::get(&other, Some(&opened)).is_err());
            assert!(Credential::open(&other, &sealed).is_err());
        }
        assert!(Credential::open(&c, &sealed[..sealed.len() - 4]).is_err());
        assert!(Credential::open(&c, &sealed).is_ok());
    }
}

/// Read-only metadata about a previously enumerated API. This snapshot
/// conveys no rights to a model and cannot restore a capability proof.
/// Authenticate the encrypted key envelope itself (no key decryption).
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelDirectory {
    pub refreshed_ms: u64,
    pub models: Vec<String>,
}
impl ModelDirectory {
    fn binding(
        c: &Connection,
        t: crate::Target,
        revision: u64,
        encrypted_key: Option<&str>,
    ) -> Result<String, String> {
        if t.environment == 0
            || t.workspace == 0
            || c.chatgpt_registration.is_some()
            || (encrypted_key.is_none() && !c.is_local())
            || encrypted_key.is_some_and(|v| v.is_empty() || v.len() > 256 * 1024)
        {
            return Err("此连接的模型目录须重新读取".into());
        }
        let digest = Sha256::digest(encrypted_key.unwrap_or_default().as_bytes());
        Ok(format!(
            "Zhi5/Catalog/1/{}/{}/{}/{:x}/{}",
            t.workspace,
            t.environment,
            revision,
            digest,
            c.binding()?
        ))
    }
    fn validate(&self) -> Result<(), String> {
        if self.refreshed_ms == 0
            || self.models.is_empty()
            || self.models.len() > 512
            || self
                .models
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 512 || s.chars().any(char::is_control))
        {
            return Err("模型目录为空或过大，请重新获取".into());
        }
        Ok(())
    }
    pub fn seal(
        &self,
        c: &Connection,
        t: crate::Target,
        revision: u64,
        encrypted_key: Option<&str>,
    ) -> Result<String, String> {
        self.validate()?;
        let binding = Self::binding(c, t, revision, encrypted_key)?;
        let bytes = Zeroizing::new(serde_json::to_vec(self).map_err(|_| "模型目录编码失败")?);
        if bytes.len() > 128 * 1024 {
            return Err("模型目录超过本机缓存上限".into());
        }
        seal_bytes(&binding, &bytes)
    }
    pub fn open(
        c: &Connection,
        t: crate::Target,
        revision: u64,
        encrypted_key: Option<&str>,
        sealed: &str,
    ) -> Result<Self, String> {
        let binding = Self::binding(c, t, revision, encrypted_key)?;
        let bytes = open_bytes(&binding, sealed)
            .map_err(|_| "目录所属账号、项目或线路有变动，请重新获取")?;
        let directory: Self = serde_json::from_slice(&bytes).map_err(|_| "本机模型目录无法读取")?;
        directory.validate()?;
        Ok(directory)
    }
}

#[cfg(all(windows, test))]
mod model_directory_tests {
    use super::*;
    use crate::{Protocol, Target};
    #[test]
    fn encrypted_metadata_is_not_an_authorization_and_cannot_cross_profiles() {
        let mut c = Connection::new(
            2,
            "example",
            Protocol::Chat,
            Protocol::Chat.default_base(),
            "model",
        );
        let target = Target {
            workspace: 5,
            environment: 7,
            tab: 13,
            document: 27,
        };
        let directory = ModelDirectory {
            models: vec!["a-model".into(), "another-model".into()],
            refreshed_ms: 99,
        };
        let sealed = directory
            .seal(&c, target, 11, Some("test-generation-A"))
            .unwrap();
        let read = |c: &Connection, t, r, key| ModelDirectory::open(c, t, r, key, &sealed);
        c.model = "another-model".into();
        let ok = read(
            &c,
            Target {
                tab: 99,
                document: 1,
                ..target
            },
            11,
            Some("test-generation-A"),
        )
        .unwrap();
        assert_eq!(ok.models, directory.models);
        assert_eq!(ok.refreshed_ms, 99);
        assert!(read(&c, target, 11, None).is_err());
        assert!(read(&c, target, 11, Some("test-generation-B")).is_err());
        assert!(read(&c, target, 12, Some("test-generation-A")).is_err());
        assert!(
            read(
                &c,
                Target {
                    workspace: 10,
                    ..target
                },
                11,
                Some("test-generation-A")
            )
            .is_err()
        );
        assert!(
            read(
                &c,
                Target {
                    environment: 1,
                    ..target
                },
                11,
                Some("test-generation-A")
            )
            .is_err()
        );
        c.base = "https://example.com/v1".into();
        assert!(read(&c, target, 11, Some("test-generation-A")).is_err());
    }
}
