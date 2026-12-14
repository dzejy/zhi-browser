//! Signed installer feed. No runtime override for the trust anchor, no credentials,
//! redirects, automatic execution, or downgrades. All network requests are opt-in.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use url::Url;
#[derive(Clone, Copy)]
struct Trust {
    base: &'static str,
    key: [u8; 32],
    generation: u64,
}
// Provisioned in the reviewed release build only. A downloaded manifest
// cannot bootstrap or silently replace this root.
const TRUST: Option<Trust> = None;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    body: String,
    signature: String,
    next_signature: Option<String>,
}
#[derive(serde::Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Release {
    product: String,
    channel: String,
    platform: String,
    source: String,
    generation: u64,
    version: String,
    issued: i64,
    expires: i64,
    bytes: u64,
    required: u64,
    sha256: String,
    next: Option<String>,
}
#[derive(Clone)]
struct Offer {
    entry: Release,
    saved: Option<PathBuf>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn decode<const N: usize>(s: &str) -> Fallible<[u8; N]> {
    STANDARD
        .decode(s)
        .map_err(|_| "签名编码无效")?
        .try_into()
        .map_err(|_| "签名长度无效".into())
}
fn verify(trust: Trust, input: &[u8], now: i64, current: &str) -> Fallible<Release> {
    let envelope: Envelope = serde_json::from_slice(input).map_err(|_| "更新清单格式不匹配")?;
    let signed = format!("ZhiBrowser/windows-x64/stable/v1\n{}", envelope.body);
    let check = |key: &[u8; 32], sig: &str| -> Fallible {
        VerifyingKey::from_bytes(key)
            .map_err(|_| "更新公钥错误")?
            .verify_strict(signed.as_bytes(), &Signature::from_bytes(&decode(sig)?))
            .map_err(|_| "更新签名无法验证".into())
    };
    check(&trust.key, &envelope.signature)?;
    let r: Release = serde_json::from_str(&envelope.body).map_err(|_| "无法识别此更新版本")?;
    match (&r.next, &envelope.next_signature) {
        (None, None) if r.generation == trust.generation => {}
        (Some(next), Some(sig)) if Some(r.generation) == trust.generation.checked_add(1) => {
            let key = decode(next)?;
            if key == trust.key {
                return Err("轮换公钥不能重复".into());
            }
            check(&key, sig)?;
        }
        _ => return Err("密钥代次或双签名不完整".into()),
    }
    if r.channel != "stable"
        || r.product != "zhi-browser"
        || r.platform != "windows-x64"
        || r.source != trust.base
        || r.issued > now
        || r.expires <= now
        || r.expires.saturating_sub(r.issued) > 14 * 86400
        || !(1..=512 * 1024 * 1024).contains(&r.bytes)
        || r.required < r.bytes
        || r.sha256.len() != 64
        || !r
            .sha256
            .bytes()
            .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
    {
        return Err("更新来源、时效或文件约束不符合要求".into());
    }
    let version = Version::parse(&r.version).map_err(err)?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || version <= Version::parse(current).map_err(err)?
    {
        return Err("没有可安装的更高稳定版本".into());
    }
    Ok(r)
}
fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}
fn get(trust: Trust, file: &str, limit: u64) -> Fallible<reqwest::blocking::Response> {
    let base = Url::parse(trust.base).map_err(err)?;
    let url = base.join(file).map_err(err)?;
    if base.scheme() != "https"
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
        || !base.path().ends_with('/')
        || base.origin() != url.origin()
    {
        return Err("未配置受信更新源".into());
    }
    let res = reqwest::blocking::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(if limit > 65536 { 600 } else { 25 }))
        .build()
        .map_err(err)?
        .get(url)
        .send()
        .map_err(|_| "更新源暂不可用")?;
    if res.status() != 200 || res.content_length().is_some_and(|v| v > limit) {
        return Err("无法获取完整的可信文件".into());
    }
    Ok(res)
}
fn stream(mut input: impl Read, mut out: impl Write, r: &Release, cancel: &AtomicBool) -> Fallible {
    let mut hasher = Sha256::new();
    let mut bytes = 0;
    let mut buf = vec![0; 128 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) || r.expires <= now() {
            return Err("操作已取消或清单过期".into());
        }
        let n = input.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > r.bytes {
            return Err("更新文件超过声明大小".into());
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(err)?;
    }
    if bytes != r.bytes || format!("{:x}", hasher.finalize()) != r.sha256 {
        return Err("更新包长度或摘要错误".into());
    }
    Ok(())
}
fn fetch(root: &Path, trust: Trust, prior: Option<Offer>, cancel: &AtomicBool) -> Fallible<Offer> {
    let mut manifest = Vec::new();
    get(trust, "release.json", 65536)?
        .take(65537)
        .read_to_end(&mut manifest)
        .map_err(err)?;
    if manifest.len() > 65536 || cancel.load(Ordering::Acquire) {
        return Err("清单已取消或过大".into());
    }
    let r = verify(trust, &manifest, now(), crate::VERSION)?;
    let Some(old) = prior else {
        return Ok(Offer {
            entry: r,
            saved: None,
        });
    };
    if r.sha256 != old.entry.sha256
        || r.version != old.entry.version
        || r.required != old.entry.required
        || r.bytes != old.entry.bytes
        || r.next != old.entry.next
    {
        return Err("清单有变，请重新检查版本".into());
    }
    let dir = root.join("Updates");
    zhi_data::check_local(&dir).map_err(err)?;
    std::fs::create_dir_all(&dir).map_err(err)?;
    let _guard = zhi_data::hold_local_directory(&dir).map_err(err)?;
    let dest = dir.join(format!("智浏览器-{}-x64-Setup.exe", r.version));
    zhi_data::check_local(&dest).map_err(err)?;
    if !dest.try_exists().map_err(err)? {
        let resp = get(
            trust,
            &format!("智浏览器-{}-x64-Setup.exe", r.version),
            r.bytes,
        )?;
        let tmp = dir.join(format!("{}.part", getrandom::u64().map_err(err)?));
        let mut f = std::fs::File::create_new(&tmp).map_err(err)?;
        let task = stream(resp, &mut f, &r, cancel).and_then(|_| f.sync_all().map_err(err));
        drop(f);
        let task = task.and_then(|_| std::fs::hard_link(&tmp, &dest).map_err(err));
        let _ = std::fs::remove_file(&tmp);
        task?;
    }
    stream(
        zhi_data::open_local(&dest).map_err(err)?,
        std::io::sink(),
        &r,
        cancel,
    )?;
    Ok(Offer {
        entry: r,
        saved: Some(dest),
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Check,
    Periodic,
    Download,
    Install,
    Cancel,
}
#[derive(Default)]
pub(crate) struct Updates {
    receiver: Option<mpsc::Receiver<Fallible<Offer>>>,
    cancel: Arc<AtomicBool>,
    message: String,
    offer: Option<Offer>,
    periodic: Option<(Target, Instant)>,
}
impl Drop for Updates {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}
impl Core {
    fn update_allowed(&self, t: Target) -> bool {
        self.life.interactive()
            && self
                .b
                .resolve(t)
                .is_ok_and(|v| !v.act.controlled && !v.act.restricted && v.transient.is_none())
            && !self.b.private(t.tab)
            && self
                .b
                .env(t.environment)
                .is_some_and(|e| !e.private && !e.binding.needs_check() && e.ready())
    }
    pub(super) fn update_action(&mut self, t: Target, a: Action) -> Fallible {
        let trust = TRUST.ok_or("本次构建没有生产更新源和公钥")?;
        if a == Action::Cancel {
            self.updates.cancel.store(true, Ordering::Release);
            self.updates = Updates::default();
            return Ok(());
        }
        if !self.update_allowed(t) {
            return Err("请回到普通直连环境再检查".into());
        }
        let state = &mut self.updates;
        if state.receiver.is_some() {
            return Err("正在核对更新".into());
        }
        if a == Action::Periodic && state.periodic.take().is_some() {
            return Ok(());
        }
        if a == Action::Install {
            let offer = state.offer.as_ref().ok_or("请重新检查")?;
            let path = offer.saved.as_ref().ok_or("请先获取更新")?;
            let _dir =
                zhi_data::hold_local_directory(path.parent().ok_or("目录无效")?).map_err(err)?;
            use std::os::windows::fs::OpenOptionsExt;
            zhi_data::check_local(path).map_err(err)?;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .custom_flags(0x00200000)
                .open(path)
                .map_err(err)?;
            if !file.metadata().map_err(err)?.is_file() {
                return Err("安装文件无效".into());
            }
            stream(
                &file,
                std::io::sink(),
                &offer.entry,
                &AtomicBool::new(false),
            )?;
            std::process::Command::new(path)
                .current_dir(path.parent().unwrap())
                .spawn()
                .map_err(err)?;
            state.message = "已打开安装向导，请先保存任务并正常退出".into();
            state.periodic = None;
            state.offer = None;
            return Ok(());
        }
        let old = if a == Action::Download {
            Some(state.offer.clone().ok_or("需要重新核对版本")?)
        } else {
            None
        };
        let root = self.root.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        state.cancel = cancel.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("release-feed".into())
            .spawn(move || {
                let _ = tx.send(fetch(&root, trust, old, &cancel));
            })
            .map_err(err)?;
        state.receiver = Some(rx);
        state.message = "正在验证更新…".into();
        if a == Action::Periodic || state.periodic.is_some() {
            state.periodic = Some((t, Instant::now()))
        }
        Ok(())
    }
    pub(crate) fn poll_updates(&mut self) {
        if TRUST.is_none() {
            return;
        }
        let s = &mut self.updates;
        if let Some(rx) = &s.receiver {
            let r = match rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("更新中断".into()),
            };
            s.receiver = None;
            match r {
                Ok(v) => {
                    s.offer = Some(v);
                    s.message = "已核对签名".into()
                }
                Err(e) => {
                    s.message = e;
                    s.offer = None
                }
            }
            self.repaint()
        } else if let Some((t, last)) = s.periodic
            && last.elapsed().as_secs() >= 21600
            && s.offer.is_none()
        {
            self.updates.periodic = None;
            let _ = self.update_action(t, Action::Periodic);
            self.repaint()
        }
    }
}
pub(super) fn panel(c: &Core, m: &mut Panel) {
    let Some(trust) = TRUST else {
        m.explain(
            "离线安装 · 本次构建未绑定正式更新源与发行公钥，联网检查和自动安装关闭。",
            Tone::Subtle,
        );
        return;
    };
    let s = &c.updates;
    let op = |a| entry(Op::Update(a));
    m.section("稳定通道 · 直连");
    m.label(trust.base);
    m.label(&s.message);
    if s.receiver.is_none() {
        m.key("检查签名更新", op(Action::Check));
        m.key(
            if s.periodic.is_some() {
                "停止定时检查"
            } else {
                "本次运行每六小时检查"
            },
            op(Action::Periodic),
        );
        if let Some(v) = &s.offer {
            m.label(format!(
                "{} · 下载 {} MiB · 需 {} MiB 空间",
                v.entry.version,
                v.entry.bytes.div_ceil(1048576),
                v.entry.required.div_ceil(1048576)
            ));
            m.label(format!("SHA-256  {}", v.entry.sha256));
            if v.saved.is_some() {
                m.key("再次校验并打开安装向导", op(Action::Install))
            } else {
                m.key("获取并核验安装程序", op(Action::Download))
            }
        }
    }
    if s.receiver.is_some() || s.offer.is_some() || s.periodic.is_some() {
        m.key("取消并停止检查", op(Action::Cancel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn offline_build_requires_a_provisioned_root_and_dual_proof() {
        assert!(TRUST.is_none());
        let old = SigningKey::from_bytes(&[37; 32]);
        let new = SigningKey::from_bytes(&[52; 32]);
        let t = Trust {
            base: "https://release.invalid/",
            key: old.verifying_key().to_bytes(),
            generation: 1,
        };
        let clock = now();
        let body=serde_json::json!({"product":"zhi-browser","channel":"stable","platform":"windows-x64","source":t.base,
      "generation":2,"version":"5.0.1","issued":clock-1,"expires":clock+1200,"bytes":3,"required":4096,"sha256":format!("{:x}",Sha256::digest(b"abc")),"next":STANDARD.encode(new.verifying_key().to_bytes())}).to_string();
        let sign = |k: &SigningKey| {
            STANDARD.encode(
                k.sign(format!("ZhiBrowser/windows-x64/stable/v1\n{body}").as_bytes())
                    .to_bytes(),
            )
        };
        let make = |k: &SigningKey| {
            serde_json::to_vec(
                &serde_json::json!({"body":body,"signature":sign(&old),"next_signature":sign(k)}),
            )
            .unwrap()
        };
        let data = make(&new);
        let r = verify(t, &data, clock, "5.0.0").unwrap();
        assert!(verify(t, &make(&old), clock, "5.0.0").is_err());
        assert!(verify(t, &data, clock + 1201, "5.0.0").is_err());
        assert!(verify(t, &data, clock, "5.0.1").is_err());
        assert!(
            verify(
                Trust {
                    base: "https://other.invalid/",
                    ..t
                },
                &data,
                clock,
                "5.0.0"
            )
            .is_err()
        );
        for (content, ok) in [(b"abc", true), (b"abd", false)] {
            assert_eq!(
                stream(&content[..], std::io::sink(), &r, &AtomicBool::new(false)).is_ok(),
                ok
            );
        }
    }
}
