//! Pinned store catalogue. Bitwarden and Muse require explicit permission to
//! run in regular profiles. Other entries keep their dedicated windows.
mod native;
use super::*;
pub(crate) use native::{icon, prepare_native};
pub(super) use native::{allow_home, enabled, send_native};
pub(super) use native::{disable_native, enable_saved, show_native};
use serde_json::json;
use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::{Child, Command},
    sync::mpsc,
    time::Duration,
};

struct Product {
    title: &'static str,
    id: &'static str,
    detail: &'static str,
    permissions: &'static str,
}
const PRODUCTS: [Product; 4] = [
    Product {
        title: "Bitwarden",
        id: "nngceckbapebfimnlniiiahkandclblb",
        detail: "密码管理与填充",
        permissions: "Bitwarden 可读取并修改网页和登录表单、访问剪贴板与网络请求。只在官方扩展界面登录和解锁保险库。",
    },
    Product {
        title: "Meta Muse",
        id: "jnakhhjmpmoohbjgfccbccfoifnmbdjd",
        detail: "侧栏与浏览器操控",
        permissions: "Muse 可调试网页、读取标签、操作页面和使用本机通信。请核对任务，在 Muse 中取回控制。不要让它接触密码库、支付或敏感网页。",
    },
    Product {
        title: "uBlock Origin Lite",
        id: "ddkjiahejlhfcafbddmgiahcphecmpfh",
        detail: "扩展规则过滤",
        permissions: "通过 Chromium 声明式网络规则过滤请求。更高的过滤级别可能需要读取网页。只作用于该专用窗口。",
    },
    Product {
        title: "Tampermonkey",
        id: "dhdgffkkebhmkfjojejmpbldmpobfkfo",
        detail: "用户脚本管理",
        permissions: "该窗口中安装的第三方脚本可以读取或修改网站数据。仅安装可信脚本。脚本执行仍受 Chromium 权限及版本限制。",
    },
];
const MAX: u64 = 48 * 1024 * 1024;
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn product(index: u8) -> Fallible<&'static Product> {
    PRODUCTS
        .get(index as usize)
        .ok_or_else(|| "未知扩展".into())
}
fn service_dir(root: &Path, env: Id, p: &Product) -> PathBuf {
    root.join("Services").join(env.to_string()).join(p.id)
}
fn create(dir: &Path) -> Fallible {
    zhi_data::check_local(dir).map_err(error)?;
    if !dir.try_exists().map_err(error)? {
        let parent = dir.parent().ok_or("目录无效")?;
        create(parent)?;
        let _guard = zhi_data::hold_local_directory(parent).map_err(error)?;
        match fs::create_dir(dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(error(e)),
            _ => {}
        }
    }
    zhi_data::check_local(dir).map_err(error)
}
fn version(raw: &str) -> Option<[u16; 4]> {
    let mut result = [0; 4];
    for (i, part) in raw.split('.').enumerate() {
        if i >= 4
            || part.is_empty()
            || !part.bytes().all(|b| b.is_ascii_digit())
            || part.len() > 1 && part.starts_with('0')
        {
            return None;
        }
        result[i] = part.parse().ok()?;
    }
    (result != [0; 4]).then_some(result)
}
fn active(dir: &Path) -> Fallible<Option<([u16; 4], String)>> {
    zhi_data::check_local(dir).map_err(error)?;
    if !dir.try_exists().map_err(error)? {
        return Ok(None);
    }
    let mut best = None;
    for file in fs::read_dir(dir).map_err(error)?.take(512) {
        let entry = file.map_err(error)?;
        let name = entry.file_name();
        let Some(v) = name.to_str().and_then(|s| s.strip_suffix(".crx")) else {
            continue;
        };
        let Some(n) = version(v) else { continue };
        if best.as_ref().is_none_or(|(old, _)| n > *old) {
            best = Some((n, v.to_owned()));
        }
    }
    Ok(best)
}
fn checked<'a>(bytes: &'a [u8], p: &Product) -> Fallible<(crx::Archive<'a>, Value, String)> {
    let (archive, pubkey) = crx::catalogue(bytes, p.id)?;
    let mut data: Value =
        serde_json::from_str(&archive.text("manifest.json", 1024 * 1024)?).map_err(error)?;
    if data["manifest_version"] != 3 || data.get("key").is_some_and(|key| *key != pubkey) {
        return Err("只接受身份一致的正式 Manifest V3 扩展".into());
    }
    let v = data["version"]
        .as_str()
        .filter(|x| version(x).is_some())
        .ok_or("扩展版本无效")?
        .to_string();
    data["key"] = json!(pubkey);
    Ok((archive, data, v))
}
fn verified_version(p: &Product, bytes: &[u8]) -> Fallible<String> {
    let (archive, _, v) = checked(bytes, p)?;
    for name in archive.paths() {
        archive.image(name, 20 * 1024 * 1024)?;
    }
    Ok(v)
}
fn install(dir: &Path, p: &Product, bytes: &[u8]) -> Fallible<String> {
    let v = verified_version(p, bytes)?;
    save_verified(dir, p, bytes, &v, false)?;
    Ok(v)
}
fn save_verified(dir: &Path, p: &Product, bytes: &[u8], v: &str, repair: bool) -> Fallible {
    let n = version(v).ok_or("版本不可用")?;
    create(dir)?;
    let _guard = zhi_data::hold_local_directory(dir).map_err(error)?;
    if let Some((prior, stored)) = active(dir)? {
        if n < prior {
            return Err("禁止用旧版本覆盖扩展".into());
        }
        if prior == n {
            let path = dir.join(format!("{stored}.crx"));
            let existing = read_file(&path)?;
            if bytes != existing {
                // A fresh store download may repair corrupt local bytes. A
                // different, valid CRX of the same version remains forbidden.
                if repair && stored == v && checked(&existing, p).is_err() {
                    return native::replace_file(&path, bytes);
                }
                return Err("同版本包内容已变化，保留原文件".into());
            }
            if stored != v {
                return Err("本机包文件名与已验证的版本不匹配".into());
            }
            return Ok(());
        }
    }
    zhi_data::write_local_new(&dir.join(format!("{v}.crx")), bytes).map_err(error)?;
    Ok(())
}
fn read_file(file: &Path) -> Fallible<Vec<u8>> {
    let mut bytes = Vec::new();
    zhi_data::open_local(file)
        .map_err(error)?
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > MAX {
        return Err("签名包超过 48 MiB".into());
    }
    Ok(bytes)
}
fn download(index: u8, proxy: &str) -> Fallible<Vec<u8>> {
    let p = product(index)?;
    let mut url=url::Url::parse(&format!("https://clients2.google.com/service/update2/crx?response=redirect&prodversion=158.0.8127.108&acceptformat=crx3&x=id%3D{}%26installsource%3Dondemand%26uc",p.id)).map_err(error)?;
    let mut client = reqwest::blocking::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(65));
    if !proxy.is_empty() {
        let endpoint = proxy.replacen("socks5://", "socks5h://", 1);
        client = client.proxy(reqwest::Proxy::all(endpoint).map_err(|_| "系统代理格式无效")?);
    }
    let client = client.build().map_err(error)?;
    for _ in 0..4 {
        if !matches!(
            url.host_str(),
            Some(
                "clients2.google.com"
                    | "clients2.googleusercontent.com"
                    | "storage.googleapis.com"
                    | "chromewebstore.google.com"
            )
        ) && !url
            .host_str()
            .is_some_and(|s| s.ends_with(".gvt1.com") || s.ends_with(".googleusercontent.com"))
        {
            return Err("商店返回了未许可的下载源".into());
        }
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return Err("安装源必须为安全的官方地址".into());
        }
        let response = client
            .get(url.clone())
            .send()
            .map_err(|_| "无法连接商店，已保留本机版本")?;
        if response.status().is_redirection() {
            let target = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or("商店没有返回签名包")?;
            url = url.join(target).map_err(|_| "下载地址无效")?;
            continue;
        }
        if !response.status().is_success() || response.content_length().is_some_and(|n| n > MAX) {
            return Err("官方包不可用或超过大小限制".into());
        }
        let mut bytes = Vec::new();
        response
            .take(MAX + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "下载中断，保留原版本")?;
        return Ok(bytes);
    }
    Err("商店重定向过多".into())
}

#[derive(Default)]
pub(super) struct Windows {
    native: [native::State; 2],
    busy: Option<(Id, u8, mpsc::Receiver<Fallible<String>>)>,
    live: HashMap<(Id, u8), Child>,
    notes: HashMap<(Id, u8), String>,
}
impl Windows {
    fn poll(&mut self) -> bool {
        let mut changed = false;
        for state in &mut self.native {
            changed |= state.poll();
        }
        if let Some((env, idx, rx)) = &self.busy {
            let value = match rx.try_recv() {
                Ok(r) => Some(r.unwrap_or_else(|e| format!("未安装 · {e}"))),
                Err(mpsc::TryRecvError::Disconnected) => Some("下载中断，请重新选择".into()),
                _ => None,
            };
            if let Some(msg) = value {
                self.notes.insert((*env, *idx), msg);
                self.busy = None;
                changed = true;
            }
        }
        self.live.retain(|k, proc| {
            let Ok(Some(status)) = proc.try_wait() else {
                return true;
            };
            self.notes.insert(
                *k,
                if status.success() {
                    "扩展窗口已关闭，登录由该窗口独立保存".into()
                } else {
                    "扩展窗口未正常启动或已中断，检查兼容性与版本后重试".into()
                },
            );
            changed = true;
            false
        });
        changed
    }
}
impl Core {
    pub(crate) fn poll_companions(&mut self) {
        if self.sites.services.poll() {
            self.repaint()
        }
    }
}
fn website(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw).ok()?;
    let name = u.domain()?;
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
        || name.len() > 253
        || !name.contains('.')
        || name.ends_with(".local")
        || name.ends_with(".localhost")
        || name.split('.').any(|s| {
            s.is_empty()
                || s.len() > 63
                || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(format!("https://{name}/"))
}
pub(super) fn close(c: &mut Core, t: Target, i: u8, pid: u32) -> Fallible {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::*,
    };
    unsafe extern "system" fn visit(window: HWND, pid: LPARAM) -> i32 {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(window, &mut owner);
            if owner == pid as u32
                && IsWindowVisible(window) != 0
                && GetWindow(window, GW_OWNER).is_null()
            {
                PostMessageW(window, WM_CLOSE, 0, 0);
            }
        }
        1
    }
    c.b.resolve(t)?;
    let k = (t.environment, i);
    let state = &mut c.sites.services;
    state.poll();
    let child = state
        .live
        .get(&k)
        .filter(|p| p.id() == pid)
        .ok_or("扩展窗口已关闭")?;
    unsafe {
        EnumWindows(Some(visit), child.id() as isize);
    }
    state
        .notes
        .insert(k, "已请求正常关闭，请在扩展窗口核对未保存内容。".into());
    c.repaint();
    Ok(())
}
pub(super) fn request(
    c: &mut Core,
    t: Target,
    i: u8,
    download: bool,
    site: Option<String>,
) -> Fallible {
    if i < 2 {
        if !download || site.is_some() {
            return Err("请从普通标签的扩展面板操作".into());
        }
        return native::enable(c, t, i, true);
    }
    let p = product(i)?;
    let tab = c.b.resolve(t)?;
    let env = c.b.env(t.environment).ok_or("原环境已移除")?;
    if tab.transient.is_some()
        || tab.act.controlled
        || tab.act.restricted
        || c.control.active(t.tab)
        || env.private
        || !matches!(
            env.binding.choice,
            crate::network::Choice::Direct | crate::network::Choice::System
        )
        || !env.ready()
        || c.b.private(t.tab)
    {
        return Err("请在非受控的普通环境使用系统线路或直连，当前身份和线路保持不变".into());
    }
    let dir = service_dir(&c.root, t.environment, p).join("Packages");
    if let Some(home) = &site
        && (download
            || tab.act.loading
            || tab.act.non_replayable
            || website(&tab.url).as_ref() != Some(home))
    {
        return Err("网站或身份发生变化，请重新核对".into());
    }
    let services = &mut c.sites.services;
    services.poll();
    let k = (t.environment, i);
    if services.live.contains_key(&k) {
        return Err("请先关闭已有扩展窗口".into());
    }
    if services.busy.is_some() {
        return Err("正在核对其他扩展，请稍候".into());
    }
    if download {
        let proxy = env.proxy.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("verified-catalogue".into())
            .spawn(move || {
                let result = self::download(i, &proxy)
                    .and_then(|bytes| install(&dir, p, &bytes))
                    .map(|v| format!("{} {v} 已验证并保存，选择打开扩展窗口", p.title));
                let _ = tx.send(result);
            })
            .map_err(error)?;
        services.busy = Some((t.environment, i, rx));
        services
            .notes
            .insert(k, "正在从官方商店获取并验证签名…".into());
    } else {
        let (_, v) = active(&dir)?.ok_or("请先获取扩展")?;
        let root = c.root.parent().ok_or("当前资料根不可用")?;
        use std::{io::Write, process::Stdio};
        let mut command = Command::new(std::env::current_exe().map_err(error)?);
        command
            .arg(format!("--profile-root={}", root.display()))
            .arg(format!("--zhi-service={i}-{}", t.environment));
        if env.binding.choice == crate::network::Choice::System {
            command.arg("--zhi-follow-system");
        }
        if site.is_some() {
            command.arg("--zhi-start-home").stdin(Stdio::piped());
        }
        let mut proc = command.spawn().map_err(error)?;
        if let Some(home) = site {
            proc.stdin
                .take()
                .ok_or("无法发送站点首页")?
                .write_all(home.as_bytes())
                .map_err(error)?;
        }
        services.live.insert(k, proc);
        services.notes.insert(
            k,
            format!("已请求启动 {} {v}，请在独立窗口核对扩展状态", p.title),
        );
    }
    c.repaint();
    Ok(())
}
pub(super) fn panel(m: &mut Panel, c: &Core, t: Target, i: u8, lumen: bool, tool: Tool) {
    let go = |task| intent(t, tool, task);
    let Ok(p) = product(i) else { return };
    m.title = p.title.into();
    if i < 2 {
        return native::panel(m, c, t, i, lumen, tool);
    }
    m.section(if lumen {
        "独立扩展窗口"
    } else {
        "01  ·  服务与权限"
    });
    m.explain(p.permissions, Tone::Warn);
    m.explain("独立窗口按当前选择跟随系统或直连，不继承此页登录、密码或 Agent 会话。关闭窗口结束浏览，站点资料在本机保留。",Tone::Subtle);
    m.explain(
        "程序已提供加载入口。侧栏、实际登录和填充能力取决于扩展及内核版本，尚待核实。",
        Tone::Subtle,
    );
    let k = (t.environment, i);
    let service = &c.sites.services;
    if let Some(note) = service.notes.get(&k) {
        m.explain(note, Tone::Accent)
    }
    let dir = service_dir(&c.root, k.0, p).join("Packages");
    m.section(if lumen {
        "本机版本"
    } else {
        "02  ·  版本与操作"
    });
    if let Ok(Some((_, v))) = active(&dir) {
        m.label(format!("已保存 · {v}"));
        if !service.live.contains_key(&k) {
            m.action("打开扩展窗口", go(Task::Service(i, false)));
            if let Ok(tab) = c.b.resolve(t)
                && !tab.act.restricted
                && !tab.act.loading
                && !tab.act.non_replayable
                && let Some(home) = website(&tab.url)
            {
                m.explain(
                    format!("可直接在独立窗口访问 {home}。只打开网站首页，不传路径、参数或登录。"),
                    Tone::Warn,
                );
                m.key("在此扩展窗口打开网站首页", go(Task::ServiceSite(i, home)));
            }
        } else if let Some(proc) = service.live.get(&k) {
            m.danger("请求关闭此扩展窗口", go(Task::StopService(i, proc.id())));
        }
    }
    if service.busy.is_none() && !service.live.contains_key(&k) {
        m.key("从官方商店获取或更新…", go(Task::Go(View::Acquire(i))));
    }
    m.explain(format!("商店标识  {}", p.id), Tone::Subtle);
}
pub(super) fn review(m: &mut Panel, i: u8, t: Target, tool: Tool, saved: bool) {
    let go = |task| intent(t, tool, task);
    if let Ok(p) = product(i) {
        m.title = "核对官方扩展".into();
        m.section(p.title);
        m.explain(p.permissions, Tone::Warn);
        if i < 2 {
            native::explain(m);
            if saved {
                m.explain(
                    "重新核验本机已保存的官方签名包。旧版独立窗口的账户和登录资料不会导入。",
                    Tone::Normal,
                );
                m.action("同意并启用本机签名包", go(Task::EnableSaved(i)));
            } else {
                m.explain("按当前线路从 Google 商店获取，商店将获知网络地址、扩展 ID 和内核版本。验签成功后启用，失败时保留原设置。", Tone::Normal);
                m.action("同意并获取签名包，启用普通标签", go(Task::Service(i, true)));
            }
            m.key("取消", go(Task::Go(View::Service(i))));
            return;
        }
        m.explain("按当前线路从 Google 商店下载并保存签名包。商店将获知网络地址、扩展 ID 和内核版本。不上传登录资料。原版本保留，下载成功后仍需单独打开。",Tone::Normal);
        m.action("同意并获取签名包", go(Task::Service(i, true)));
        m.key("取消", go(Task::Go(View::Service(i))));
    }
}
pub(super) fn menu(m: &mut Panel, tool: Tool, t: Target) {
    let go = |task| intent(t, tool, task);
    for (i, p) in PRODUCTS.iter().enumerate() {
        if tool == Tool::Extensions
            || matches!(
                (tool, i),
                (Tool::Passwords, 0) | (Tool::Filter, 2) | (Tool::Scripts, 3)
            )
        {
            m.button("↗", p.title, p.detail, go(Task::Go(View::Service(i as u8))));
        }
    }
}

struct Expanded {
    dir: PathBuf,
    files: Vec<PathBuf>,
    readers: Vec<fs::File>,
    dirs: std::collections::BTreeMap<PathBuf, Box<dyn Send>>,
    _base: Box<dyn Send>,
}
impl Drop for Expanded {
    fn drop(&mut self) {
        self.readers.clear();
        for f in &self.files {
            if zhi_data::check_local(f).is_ok() {
                let _ = fs::remove_file(f);
            }
        }
        // Release children before parents. Never recurse into unknown entries.
        while let Some((d, lease)) = self.dirs.pop_last() {
            drop(lease);
            if zhi_data::check_local(&d).is_ok() {
                let _ = fs::remove_dir(&d);
            }
        }
    }
}
impl Expanded {
    fn pin_child(&mut self, dir: &Path) -> Fallible {
        if !self.dirs.contains_key(dir) {
            zhi_data::check_local(dir).map_err(error)?;
            if !dir.starts_with(&self.dir) {
                return Err("扩展目录越界".into());
            }
            if dir != self.dir {
                self.pin_child(dir.parent().ok_or("扩展目录无效")?)?;
            }
            fs::create_dir(dir).map_err(error)?;
            let guard = zhi_data::hold_local_directory(dir).map_err(error)?;
            self.dirs.insert(dir.to_path_buf(), Box::new(guard));
        }
        Ok(())
    }
    fn publish(&mut self, path: PathBuf, bytes: &[u8]) -> Fallible {
        use std::io::Write;
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        self.pin_child(path.parent().ok_or("扩展目录缺失")?)?;
        zhi_data::check_local(&path).map_err(error)?;
        // These are ephemeral runtime files. Never truncate, replace or
        // follow an entry. Keep verified read-only handles through shutdown.
        let mut file = fs::File::options()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(error)?;
        self.files.push(path.clone());
        file.write_all(bytes).map_err(error)?;
        drop(file);
        let mut reader = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(error)?;
        let metadata = reader.metadata().map_err(error)?;
        if !metadata.is_file()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || metadata.len() != bytes.len() as u64
        {
            return Err("扩展运行文件属性异常".into());
        }
        let mut buf = [0u8; 16384];
        for chunk in bytes.chunks(buf.len()) {
            let slice = &mut buf[..chunk.len()];
            reader.read_exact(slice).map_err(error)?;
            if slice != chunk {
                return Err("扩展运行文件复核失败".into());
            }
        }
        self.readers.push(reader);
        Ok(())
    }
}
fn expand(base: &Path, a: &crx::Archive<'_>, data: &Value) -> Fallible<Expanded> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| "无法为扩展建立独立运行目录")?;
    let dir = base.join(format!("Files-{:032x}", u128::from_le_bytes(nonce)));
    let guard = zhi_data::hold_local_directory(base).map_err(error)?;
    let mut out = Expanded {
        dir: dir.clone(),
        files: Vec::new(),
        readers: Vec::new(),
        dirs: Default::default(),
        _base: Box::new(guard),
    };
    out.pin_child(&dir)?;
    for name in a.paths() {
        if name.starts_with("_metadata/") {
            continue;
        }
        let path = out.dir.join(name);
        if !path.starts_with(&out.dir) || !name.split('/').all(rules::ordinary_name) {
            return Err("扩展路径异常".into());
        }
        let bytes = if name == "manifest.json" {
            serde_json::to_vec(data).map_err(error)?
        } else {
            a.image(name, 20 * 1024 * 1024)?
        };
        out.publish(path, &bytes)?;
    }
    Ok(out)
}
pub(crate) unsafe fn enter(api: *const zhi_engine::Api, root: &Path, mode: &str) -> Fallible {
    let (index, env) = mode.split_once('-').ok_or("扩展窗口参数不完整")?;
    let index = index.parse::<u8>().map_err(error)?;
    if index < 2 {
        return Err("该扩展已改用普通标签，请先在扩展页核对并授权".into());
    }
    let p = product(index)?;
    let env = env.parse::<u64>().map_err(error)?;
    if env == 0 {
        return Err("缺少原环境".into());
    }
    let base = service_dir(root, env, p);
    let _guard = zhi_data::hold_local_directory(&base).map_err(error)?;
    let dir = base.join("Packages");
    let (_, v) = active(&dir)?.ok_or("请先在扩展面板确认并下载官方扩展")?;
    let bytes = read_file(&dir.join(format!("{v}.crx")))?;
    let (archive, data, actual) = checked(&bytes, p)?;
    if v != actual {
        return Err("版本不匹配".into());
    }
    let expanded = expand(&base, &archive, &data)?;
    let offline = cfg!(feature = "qa")
        && std::env::args()
            .take_while(|s| s != "--")
            .any(|s| s == "--offline-companion");
    let home = base.join(if offline { "OfflineQA" } else { "Chrome" });
    create(&home)?;
    let mut start = String::new();
    if std::env::args_os()
        .take_while(|a| a != "--")
        .any(|a| a == "--zhi-start-home")
    {
        std::io::stdin()
            .take(320)
            .read_to_string(&mut start)
            .map_err(error)?;
        if website(&start).as_ref() != Some(&start) {
            return Err("无效的扩展窗口首页".into());
        }
    }
    unsafe { zhi_engine::companion(api, &home, &expanded.dir, index as u32, offline, &start) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_sends_only_the_https_homepage() {
        assert_eq!(
            website("https://example.com/member/432?key=123#part").as_deref(),
            Some("https://example.com/")
        );
        for s in [
            "https://user@example.com",
            "https://localhost",
            "https://127.0.0.1/a",
            "https://internal.local",
            "file:///C:/test",
            "https://example.com:8443",
            "http://example.com",
        ] {
            assert_eq!(website(s), None)
        }
    }
    #[test]
    fn catalogue_is_pinned_and_versions_do_not_sort_as_text() {
        assert_eq!(PRODUCTS.len(), 4);
        assert!(version("2.1.87") > version("2.1.9"));
        assert!(version("2.1.09").is_none());
        assert!(version("../2").is_none());
        assert!(product(4).is_err())
    }
}
