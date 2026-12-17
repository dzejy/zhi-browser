//! Regular-profile extensions have a separate opt-in from the old window
//! catalogue. A cached CRX is never itself an authorization to run code.
use super::*;
use serde::{Deserialize, Serialize};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

const ENABLED: &str = "enabled-v1.json";
const REQUEST: &str = "pending-v1";
const SCOPE: &str = "all-persistent-environments-v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    scope: String,
    id: String,
    version: String,
    sha256: String,
}
impl Approval {
    fn parse(raw: &[u8], p: &Product) -> Fallible<Self> {
        let approval: Self = serde_json::from_slice(raw).map_err(|_| "扩展授权文件损坏")?;
        if approval.scope != SCOPE
            || approval.id != p.id
            || version(&approval.version).is_none()
            || approval.sha256.len() != 64
            || !approval.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("扩展授权与当前服务不匹配".into());
        }
        Ok(approval)
    }
}

fn location(root: &Path, index: u8) -> Fallible<PathBuf> {
    if index >= 2 {
        return Err("该服务不支持普通标签".into());
    }
    let dir = root
        .join("Services")
        .join("Native")
        .join(product(index)?.id);
    if !dir.is_absolute() || dir.to_str().is_none_or(|s| s.contains([',', '"', '\0'])) {
        return Err("扩展目录必须为完整本机路径，不能包含逗号或引号".into());
    }
    zhi_data::check_local(&dir).map_err(error)?;
    Ok(dir)
}

// Serialize publication/revocation for each service independently. Never
// sleep or wait for a second browser process on the UI thread.
fn lock(dir: &Path) -> Fallible<impl Send + use<>> {
    let pins = zhi_data::hold_local_directory(dir).map_err(error)?;
    let path = dir.join("settings.lock");
    zhi_data::check_local(&path).map_err(error)?;
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(0)
        .open(&path)
        .map_err(|_| "另一个实例正在处理扩展，或目录不可写。请稍后重试")?;
    let md = file.metadata().map_err(error)?;
    if !md.is_file() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("扩展配置锁异常".into());
    }
    Ok((pins, file))
}

fn small_file(path: &Path) -> Fallible<Vec<u8>> {
    let mut bytes = Vec::new();
    zhi_data::open_local(path)
        .map_err(error)?
        .take(4097)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > 4096 {
        return Err("扩展授权文件过大".into());
    }
    Ok(bytes)
}
fn remove(path: &Path) -> Fallible {
    zhi_data::check_local(path).map_err(error)?;
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(error(e)),
        _ => Ok(()),
    }
}
// A request is valid only while its one-time ticket is still current.
// Disabling or superseding the request invalidates unfinished downloads,
// including workers left running in a different process.
fn begin(dir: &Path) -> Fallible<[u8; 16]> {
    let mut ticket = [0; 16];
    getrandom::fill(&mut ticket).map_err(|_| "无法创建本次授权")?;
    create(dir)?;
    let _lock = lock(dir)?;
    let request = dir.join(REQUEST);
    remove(&request)?;
    zhi_data::write_local_new(&request, &ticket).map_err(error)?;
    Ok(ticket)
}

// The caller holds the directory chain and per-product settings lock.
pub(super) fn replace_file(dest: &Path, bytes: &[u8]) -> Fallible {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| "无法建立扩展配置临时文件")?;
    let staged = dest.with_extension(format!("{:032x}.tmp", u128::from_le_bytes(nonce)));
    zhi_data::write_local_new(&staged, bytes).map_err(error)?;
    let publish = || -> Fallible {
        zhi_data::check_local(dest).map_err(error)?;
        zhi_data::check_local(&staged).map_err(error)?;
        fs::rename(&staged, dest).map_err(error)
    };
    if let Err(e) = publish() {
        let _ = remove(&staged);
        return Err(e);
    }
    Ok(())
}

fn enable_package(
    dir: &Path,
    p: &Product,
    ticket: [u8; 16],
    bytes: &[u8],
    fetch: bool,
) -> Fallible<String> {
    let packages = dir.join("Packages");
    // Authenticate the same bytes that will be persisted. Nothing in this
    // directory enters Chromium unless the final approval commit succeeds.
    let v = verified_version(p, bytes)?;
    let _lock = lock(dir)?;
    let request = dir.join(REQUEST);
    if !small_file(&request).is_ok_and(|value| value == ticket) {
        return Err("授权已取消或由其他窗口更改".into());
    }
    save_verified(&packages, p, bytes, &v, fetch)?;
    let approval = Approval {
        scope: SCOPE.into(),
        id: p.id.into(),
        version: v.clone(),
        sha256: rules::digest(bytes),
    };
    let body = serde_json::to_vec(&approval).map_err(error)?;
    remove(&request)?;
    replace_file(&dir.join(ENABLED), &body)?;
    Ok(v)
}

#[derive(Clone, Default)]
struct Status {
    selected: Option<String>,
    loaded: Option<String>,
    problem: Option<String>,
}
#[derive(Default)]
pub(super) struct State {
    status: Status,
    icon: Option<std::sync::Arc<gpui::RenderImage>>,
    pending: Option<mpsc::Receiver<Fallible<String>>>,
    message: Option<String>,
}
impl State {
    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = self.pending.as_ref() else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("处理已中断，请重新核对".into()),
        };
        self.pending = None;
        match result {
            Ok(v) => {
                self.status.problem = None;
                self.message = Some(if self.status.loaded.as_ref() == Some(&v) {
                    format!("签名已核实，当前版本为 {v}")
                } else {
                    format!("{v} 已验签并授权，请完全退出智浏览器再重新打开")
                });
                self.status.selected = Some(v);
            }
            Err(e) => self.message = Some(format!("未更改授权 · {e}")),
        }
        true
    }
}

fn prepare_one(root: &Path, index: u8) -> Fallible<Option<(String, Expanded)>> {
    let dir = location(root, index)?;
    let marker = dir.join(ENABLED);
    zhi_data::check_local(&marker).map_err(error)?;
    if !marker.try_exists().map_err(error)? {
        return Ok(None);
    }
    let p = product(index)?;
    let _lock = lock(&dir)?;
    let approval = Approval::parse(&small_file(&marker)?, p)?;
    let file = dir
        .join("Packages")
        .join(format!("{}.crx", approval.version));
    let bytes = read_file(&file)?;
    let (archive, manifest, version) = checked(&bytes, p)?;
    if version != approval.version || archive.signature.image_hash != approval.sha256 {
        return Err("签名包与上次确认的版本或摘要不符".into());
    }
    Ok(Some((version, expand(&dir, &archive, &manifest)?)))
}

pub(crate) struct NativeExtensions {
    trees: [Option<Expanded>; 2],
    status: [Status; 2],
}
impl NativeExtensions {
    pub(crate) fn paths(&self) -> [Option<&Path>; 2] {
        self.trees
            .each_ref()
            .map(|x| x.as_ref().map(|v| v.dir.as_path()))
    }

    pub(crate) fn report(&self, core: &mut Core) {
        for (index, state) in core.sites.services.native.iter_mut().enumerate() {
            state.status = self.status[index].clone();
            // Read the small icon once, from this launch's already verified and pinned tree.
            state.icon = self.trees[index].as_ref().and_then(|tree| {
                let path = tree
                    .dir
                    .join(["images/icon48.png", "icons/icon48.png"][index]);
                let mut bytes = Vec::new();
                zhi_data::open_local(&path)
                    .ok()?
                    .take(65537)
                    .read_to_end(&mut bytes)
                    .ok()?;
                if bytes.len() > 65536 || bytes.get(16..24)? != [0, 0, 0, 48, 0, 0, 0, 48] {
                    return None;
                }
                let image =
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?;
                Some(crate::paint::raster(image.into_rgba8()))
            });
        }
    }
}
pub(crate) fn prepare_native(root: &Path) -> NativeExtensions {
    let mut native = NativeExtensions {
        trees: [None, None],
        status: Default::default(),
    };
    for (i, status) in native.status.iter_mut().enumerate() {
        match prepare_one(root, i as u8) {
            Ok(Some((version, files))) => {
                status.selected = Some(version.clone());
                status.loaded = Some(version);
                native.trees[i] = Some(files);
            }
            Ok(None) => {}
            Err(e) => {
                status.problem = Some(format!(
                    "启动时未载入 · {e}。请核对目录或重新从官方商店获取。"
                ))
            }
        }
    }
    native
}

fn ordinary(c: &Core, t: Target) -> Fallible {
    let tab = c.b.resolve(t)?;
    normal(c, t.environment)?;
    if tab.transient.is_some()
        || tab.act.controlled
        || tab.act.restricted
        || c.control.active(t.tab)
    {
        return Err("请先切到未受控的普通标签".into());
    }
    Ok(())
}
fn current(c: &Core, t: Target) -> Fallible {
    ordinary(c, t)?;
    let tab = c.b.resolve(t)?;
    if t.document == 0 || tab.act.loading || c.b.current(t.workspace).is_none_or(|v| v.id != t.tab)
    {
        return Err("请等当前普通网页加载完成".into());
    }
    web_origin(c, t)?;
    Ok(())
}

pub(super) fn enable(c: &mut Core, t: Target, index: u8, fetch: bool) -> Fallible {
    ordinary(c, t)?;
    let dir = location(&c.root, index)?;
    let p = product(index)?;
    let env = c.b.env(t.environment).ok_or("原环境已移除")?;
    if fetch
        && (!env.ready()
            || !matches!(
                env.binding.choice,
                crate::network::Choice::Direct | crate::network::Choice::System
            ))
    {
        return Err("请在已就绪的系统线路或直连环境获取扩展".into());
    }
    let proxy = env.proxy.clone();
    let state = &mut c.sites.services.native[index as usize];
    if state.pending.is_some() {
        return Err("正在核验该扩展，请稍候".into());
    }
    let old = service_dir(&c.root, t.environment, p).join("Packages");
    let ticket = begin(&dir)?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("native-extension-install".into())
        .spawn(move || {
            let job = || -> Fallible<String> {
                let bytes = if fetch {
                    download(index, &proxy)?
                } else {
                    let packages = dir.join("Packages");
                    let saved = if let Some((_, v)) = active(&packages)? {
                        packages.join(format!("{v}.crx"))
                    } else {
                        let (_, v) = active(&old)?.ok_or("本机没有可用的官方签名包")?;
                        old.join(format!("{v}.crx"))
                    };
                    read_file(&saved)?
                };
                enable_package(&dir, p, ticket, &bytes, fetch)
            };
            let _ = tx.send(job());
        })
        .map_err(error)?;
    state.pending = Some(rx);
    state.message = Some(if fetch {
        "正在从官方商店获取并核实签名…".into()
    } else {
        "正在重新核验本机签名包…".into()
    });
    c.repaint();
    Ok(())
}

pub(in crate::site) fn enable_saved(c: &mut Core, t: Target, index: u8) -> Fallible {
    enable(c, t, index, false)
}
pub(crate) fn icon(c: &Core, index: u8) -> Option<&std::sync::Arc<gpui::RenderImage>> {
    c.sites.services.native.get(index as usize)?.icon.as_ref()
}

pub(in crate::site) fn enabled(c: &Core, index: u8) -> bool {
    c.sites
        .services
        .native
        .get(index as usize)
        .is_some_and(|s| s.status.loaded.is_some() && s.status.selected.is_some())
}

pub(in crate::site) fn allow_home(c: &Core, t: Target) -> Fallible {
    ordinary(c, t)
}

pub(in crate::site) fn show_native(c: &mut Core, t: Target, index: u8, show: bool) -> Fallible {
    send_native(c, t, index, show, false)
}

pub(in crate::site) fn send_native(
    c: &Core,
    t: Target,
    index: u8,
    show: bool,
    toggle: bool,
) -> Fallible {
    c.b.resolve(t)?;
    let state = c
        .sites
        .services
        .native
        .get(index as usize)
        .ok_or("未知普通标签扩展")?;
    if show {
        current(c, t)?;
        if state.status.loaded.is_none() || state.status.selected.is_none() {
            return Err("该扩展尚未授权或需要完全退出并重启".into());
        }
    }
    c.host.send(zhi_engine::Command::NativePanel {
        tab: t.tab,
        env: t.environment,
        index,
        show,
        toggle,
        doc: t.document,
    })
}
pub(in crate::site) fn disable_native(c: &mut Core, t: Target, index: u8) -> Fallible {
    ordinary(c, t)?;
    let dir = location(&c.root, index)?;
    revoke(&dir)?;
    let state = &mut c.sites.services.native[index as usize];
    state.pending = None;
    state.status.selected = None;
    state.status.problem = None;
    state.message = Some("已撤销授权。完全退出并重启后停止加载，扩展资料保留。".into());
    if state.status.loaded.is_some() && show_native(c, t, index, false).is_err() {
        c.sites.services.native[index as usize].message =
            Some("已撤销授权。当前面板未能关闭，请立即完全退出智浏览器。".into());
    }
    c.repaint();
    Ok(())
}

fn revoke(dir: &Path) -> Fallible {
    if !dir.try_exists().map_err(error)? {
        return Ok(());
    }
    let _lock = lock(dir)?;
    remove(&dir.join(REQUEST))?;
    remove(&dir.join(ENABLED))
}

pub(super) fn explain(m: &mut Panel) {
    m.explain("授权覆盖本档案内所有持久普通环境，包括沿用普通环境的临时查阅。各环境分别登录，不共享扩展账号。无痕环境不加载。启用、更新或禁用后，请完全退出智浏览器再重新打开。", Tone::Warn);
}

pub(super) fn panel(m: &mut Panel, c: &Core, t: Target, i: u8, lumen: bool, tool: Tool) {
    let go = |task| intent(t, tool, task);
    let state = &c.sites.services.native[i as usize];
    let p = &PRODUCTS[i as usize];
    let Status {
        selected,
        loaded,
        problem,
    } = &state.status;
    m.section(if lumen {
        "普通标签扩展"
    } else {
        "01  ·  普通标签与权限"
    });
    if let Some(e) = problem {
        m.explain(e, Tone::Warn);
    }
    if let Some(v) = loaded {
        m.label(format!("本次启动已验签并准备 · {v}"));
        if selected.is_some() {
            if current(c, t).is_ok() {
                let title = if i == 0 {
                    "在当前标签打开 Bitwarden"
                } else {
                    "在当前标签打开 Muse"
                };
                m.action(title, go(Task::NativePanel(i, true)));
                m.key("关闭当前标签的扩展面板", go(Task::NativePanel(i, false)));
            } else {
                m.explain("请在未受控的普通网页加载完成后打开扩展面板。", Tone::Subtle);
            }
        } else {
            m.explain(
                "已禁用，当前进程仍可能运行扩展，请完全退出后重启。",
                Tone::Warn,
            );
        }
    } else if selected.is_none() && problem.is_none() {
        m.label("普通标签未启用");
    }
    if let Some(v) = selected
        && selected != loaded
    {
        m.label(format!("下次启动已授权 · {v}"));
    }
    if let Some(note) = &state.message {
        m.explain(note, Tone::Accent);
    }
    m.explain(p.permissions, Tone::Warn);
    explain(m);
    m.section(if lumen {
        "本机版本与授权"
    } else {
        "02  ·  版本与操作"
    });
    if state.pending.is_none() {
        m.key("从官方商店获取或更新…", go(Task::Go(View::Acquire(i))));
        if selected.is_none() {
            let packages = location(&c.root, i).map(|p| p.join("Packages"));
            let old = service_dir(&c.root, t.environment, p).join("Packages");
            if let Some((_, version)) = packages
                .and_then(|d| active(&d))
                .ok()
                .flatten()
                .or_else(|| active(&old).ok().flatten())
            {
                m.key(
                    &format!("核验并启用本机包 {version}…"),
                    go(Task::Go(View::EnableSaved(i))),
                );
            }
        }
    }
    if state.pending.is_some() || selected.is_some() || problem.is_some() {
        m.danger("禁用普通标签扩展并撤销授权", go(Task::DisableNative(i)));
    }
    m.explain(format!("商店标识  {}", p.id), Tone::Subtle);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::fixture;

    fn example(p: &Product) -> Approval {
        Approval {
            scope: SCOPE.into(),
            id: p.id.into(),
            version: "2.1.86".into(),
            sha256: rules::digest(b"invalid crx"),
        }
    }

    #[test]
    fn regular_extensions_bind_scope_version_and_product() {
        let p = &PRODUCTS[0];
        let mut item = example(p);
        let raw = serde_json::to_vec(&item).unwrap();
        assert!(Approval::parse(&raw, p).is_ok());
        assert!(Approval::parse(&raw, &PRODUCTS[1]).is_err());
        item.scope = "dedicated-window".into();
        assert!(Approval::parse(&serde_json::to_vec(&item).unwrap(), p).is_err());
        item.scope = SCOPE.into();
        item.version = "../legacy".into();
        assert!(Approval::parse(&serde_json::to_vec(&item).unwrap(), p).is_err());
        let base = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(location(&base.join("a,b"), 0).is_err());
        assert!(location(&base.join("a\"b"), 1).is_err());
        assert!(location(Path::new("relative"), 1).is_err());
        assert!(location(base, 2).is_err());
    }

    #[test]
    fn cached_or_legacy_packages_never_imply_consent_and_bad_crx_is_isolated() {
        let root = fixture();
        let p = &PRODUCTS[0];
        let native = location(&root, 0).unwrap();
        let old = service_dir(&root, 1, p);
        let raw = serde_json::to_vec(&example(p)).unwrap();
        for dir in [&old, &native] {
            create(&dir.join("Packages")).unwrap();
            zhi_data::write_local_new(&dir.join("Packages/2.1.86.crx"), b"invalid crx").unwrap();
        }
        zhi_data::write_local_new(&old.join(ENABLED), &raw).unwrap();
        let disabled = prepare_native(&root);
        assert_eq!(disabled.paths(), [None, None]);
        assert!(disabled.status.iter().all(|s| s.problem.is_none()));
        zhi_data::write_local_new(&native.join(ENABLED), &raw).unwrap();
        let blocked = prepare_native(&root);
        assert_eq!(blocked.paths(), [None, None]);
        assert!(blocked.status[0].problem.is_some());
        assert!(blocked.status[1].problem.is_none());
        revoke(&native).unwrap();
        assert!(prepare_native(&root).status[0].problem.is_none());
        assert!(native.join("Packages/2.1.86.crx").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn revocation_cancels_outstanding_grants_without_touching_other_products() {
        let root = fixture();
        let dir = location(&root, 0).unwrap();
        let other = location(&root, 1).unwrap();
        let first = begin(&dir).unwrap();
        let second = begin(&dir).unwrap();
        assert_ne!(first, second);
        assert_eq!(small_file(&dir.join(REQUEST)).unwrap(), second);
        let independent = begin(&other).unwrap();
        {
            let _lease = lock(&dir).unwrap();
            assert!(lock(&dir).is_err());
            replace_file(&dir.join(ENABLED), b"unreadable").unwrap();
            replace_file(&dir.join(ENABLED), b"replaced").unwrap();
        }
        revoke(&dir).unwrap();
        assert!(!dir.join(ENABLED).exists());
        assert!(!dir.join(REQUEST).exists());
        assert_eq!(small_file(&other.join(REQUEST)).unwrap(), independent);
        fs::remove_dir_all(root).unwrap();
    }
}
