//! An explicit model package belongs to this profile and project. The
//! browser never launches or controls an unrelated Ollama service process.
use super::*;
use zhi_intelligence::packages::{
    self as api, FileStamp, Operation, Outcome, Package, Shelf, Stage,
};

// The light package passed the complete lifecycle in the personal build.
// The other catalog entries stay inspectable without granting writes.
fn writable(package: Package) -> bool {
    package == Package::Light
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Fetch,
    Verify,
    Import(Id),
    Inventory(Id),
    Remove,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Review(Package, Choice),
    Confirm(Id),
    Cancel(Id),
    Refresh,
}
fn item(v: Action) -> Intent {
    cmd(A::Package(v))
}
pub(super) fn open() -> Intent {
    item(Action::Open)
}
fn title(v: Choice) -> &'static str {
    match v {
        Choice::Fetch => "下载模型包",
        Choice::Verify => "本机校验",
        Choice::Import(_) => "导入指定 Ollama",
        Choice::Remove => "卸载本机文件",
        Choice::Inventory(_) => "核对本机服务目录",
    }
}
fn stage(v: Stage) -> &'static str {
    match v {
        Stage::Starting => "准备中",
        Stage::Reading => "读取并校验文件",
        Stage::Transferring => "正在下载",
        Stage::Verifying => "核对 SHA-256",
        Stage::Importing => "复制到本机服务",
        Stage::Registering => "等待模型注册结果",
        Stage::Removing => "正在移除指定文件",
    }
}
fn size(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", n as f64 / 1073741824.)
    } else {
        format!("{:.1} MiB", n as f64 / 1048576.)
    }
}
fn amount(n: Option<u64>) -> String {
    n.map_or_else(|| "未知".into(), size)
}
pub(super) struct Approval {
    id: Id,
    key: Key,
    package: Package,
    stamp: Option<FileStamp>,
    choice: Choice,
    operation: Operation,
    requested: Instant,
    revision: u64,
}
struct Pending {
    approval: Approval,
    job: api::Job,
    cancelled: bool,
    painted: Instant,
}
struct Adapter {
    name: String,
    dedicated: u64,
    shared: u64,
    count: usize,
}
// Query local adapter descriptions only in response to the user opening
// the package panel. No device, GPU context, model or renderer is created.
fn devices() -> Vec<Adapter> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_REMOTE, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };
    // SAFETY: Factory and adapter COM handles are created and released
    // within this worker. Only owned strings and sizes cross threads.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return vec![];
    };
    let mut result: Vec<Adapter> = Vec::new();
    let mut adapters = HashSet::new();
    for i in 0..16 {
        // SAFETY: EnumAdapters1 returns an error at end of enumeration.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
            break;
        };
        // SAFETY: the interface is live and the wrapper owns the output.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & (DXGI_ADAPTER_FLAG_REMOTE.0 | DXGI_ADAPTER_FLAG_SOFTWARE.0) as u32 != 0 {
            continue;
        }
        if !adapters.insert((desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart)) {
            continue;
        }
        let end = desc
            .Description
            .iter()
            .position(|&v| v == 0)
            .unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..end]);
        let name = short(name.trim(), 36);
        if let Some(same) = result.iter_mut().find(|prior| {
            prior.name == name
                && prior.dedicated == desc.DedicatedVideoMemory as u64
                && prior.shared == desc.SharedSystemMemory as u64
        }) {
            same.count += 1;
            continue;
        }
        result.push(Adapter {
            name,
            dedicated: desc.DedicatedVideoMemory as u64,
            shared: desc.SharedSystemMemory as u64,
            count: 1,
        });
    }
    result
}
#[derive(Default)]
pub(super) struct State {
    active: Option<Pending>,
    shelves: HashMap<Scope, Shelf>,
    reports: HashMap<Scope, (Tone, String)>,
    inventory: HashMap<Scope, (Connection, Vec<api::Model>)>,
    adapters: Vec<Adapter>,
    checked: Option<Instant>,
    reading: Option<mpsc::Receiver<Vec<Adapter>>>,
}
impl State {
    pub(super) fn pause(&mut self) {
        if let Some(active) = &mut self.active {
            active.cancelled = true;
            active.job.cancel();
        }
    }
    pub(super) fn workspace_removed(&mut self, workspace: Id) {
        if let Some(active) = &mut self.active
            && active.approval.key.target.workspace == workspace
        {
            active.cancelled = true;
            active.job.cancel();
        }
        self.retain(|s| s.workspace != workspace);
    }
    pub(super) fn busy(&self) -> usize {
        usize::from(self.active.is_some())
    }
    pub(super) fn stop(&mut self) {
        self.active = None;
    }
    pub(super) fn retain(&mut self, keep: impl Fn(Scope) -> bool) {
        self.shelves.retain(|s, _| keep(*s));
        self.reports.retain(|s, _| keep(*s));
        self.inventory.retain(|s, _| keep(*s));
    }
    fn running(&self, s: Scope) -> Option<&Pending> {
        self.active.as_ref().filter(|v| v.approval.key.scope() == s)
    }
}
fn local_service(c: &Core, id: Id) -> Fallible<Connection> {
    let record = c.lab_provider(id)?;
    if record.protocol != Protocol::Ollama
        || !record.is_local()
        || !record.local_only
        || c.lab.profiles.get(&id).is_some_and(|p| p.has_key)
    {
        return Err("请先配置限本机使用、无需密钥的 Ollama 端点".into());
    }
    Ok(record.clone())
}
fn request(c: &Core, k: Key, p: Package, v: Choice) -> Fallible<(Operation, u64)> {
    let s = k.scope();
    if c.b.scope_private(s) || c.shutting_down {
        return Err("此身份或工作区已关闭".into());
    }
    let env = c.b.env(s.environment).ok_or("原环境不可用")?;
    if !writable(p) && matches!(v, Choice::Fetch | Choice::Remove | Choice::Import(_)) {
        return Err("当前版本未开放此模型包的写入权限".into());
    }
    let op = match v {
        Choice::Verify => Operation::Verify,
        Choice::Remove => Operation::Remove,
        Choice::Fetch => {
            if !env.ready() {
                return Err("原线路未确认，不下载模型".into());
            }
            let route = if env.proxy.is_empty() {
                Route::Direct
            } else {
                Route::Proxy(env.proxy.clone())
            };
            route.label()?;
            Operation::Fetch(route)
        }
        Choice::Import(id) => Operation::Import(local_service(c, id)?),
        Choice::Inventory(id) => Operation::Inventory(local_service(c, id)?),
    };
    Ok((op, env.revision))
}
impl Approval {
    fn current(&self, c: &Core) -> bool {
        request(c, self.key, self.package, self.choice)
            .is_ok_and(|(op, rev)| op == self.operation && rev == self.revision)
    }
}
impl Core {
    pub fn lab_revoke_environment(&mut self, env: Id) {
        self.lab
            .indexes
            .retain(|_, v| v.key.scope().environment != env);
        self.research.revoke_environment(env);
        self.lab_cancel_env_accounts(env);
        let mut stale = HashSet::new();
        self.lab.discovery.retain(|_, d| {
            if d.target.environment == env {
                stale.insert(d.provider);
                false
            } else {
                true
            }
        });
        self.lab.tests.retain(|_, d| {
            if d.target.environment == env {
                stale.insert(d.provider);
                false
            } else {
                true
            }
        });
        for id in stale {
            if let Some(p) = self.lab.profiles.get_mut(&id) {
                p.status = "原线路已变化，已放弃本次回执".into();
            }
        }
        self.lab
            .packages
            .inventory
            .retain(|s, _| s.environment != env);
        for state in self.lab.profiles.values_mut() {
            if state
                .catalog_owner
                .is_some_and(|(s, _)| s.environment == env)
            {
                state.models.clear();
                state.catalog_owner = None;
                state.catalog_epoch = 0;
                state.refreshed = 0;
            }
        }
        if let Some(active) = &mut self.lab.packages.active
            && active.approval.key.target.environment == env
            && !matches!(active.approval.choice, Choice::Remove | Choice::Verify)
        {
            active.cancelled = true;
            active.job.cancel();
        }
    }
    pub(super) fn lab_revoke_provider(&mut self, id: Id) {
        self.research.revoke_connection(id);
        self.lab.tests.retain(|_, r| r.provider != id);
        self.lab.discovery.retain(|_, r| r.provider != id);
        if let Some(active) = &mut self.lab.packages.active
            && matches!(active.approval.choice,Choice::Import(v)|Choice::Inventory(v) if v==id)
        {
            active.cancelled = true;
            active.job.cancel();
        }
        self.lab.packages.inventory.retain(|_, (p, _)| p.id != id);
    }
    fn lab_refresh_packages(&mut self, k: Key) -> Fallible {
        if self.b.scope_private(k.scope()) {
            return Err("原项目不可用".into());
        }
        if self.lab.packages.running(k.scope()).is_some() {
            return Ok(());
        }
        self.lab.packages.shelves.remove(&k.scope());
        let shelf = api::inspect(&self.root, k.target)?;
        self.lab.packages.shelves.insert(k.scope(), shelf);
        Ok(())
    }
    pub(super) fn lab_poll_packages(&mut self) {
        if let Some(reader) = &self.lab.packages.reading {
            let value = match reader.try_recv() {
                Ok(rows) => Some(rows),
                Err(mpsc::TryRecvError::Disconnected) => Some(Vec::new()),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(rows) = value {
                self.lab.packages.adapters = rows;
                self.lab.packages.reading = None;
                self.repaint();
            }
        }
        let Some(running) = self.lab.packages.active.as_ref() else {
            return;
        };
        let current = running.approval.current(self);
        let Some(running) = self.lab.packages.active.as_mut() else {
            return;
        };
        if !current && !running.cancelled {
            running.cancelled = true;
            running.job.cancel();
        }
        let Some(outcome) = running.job.poll() else {
            if running.painted.elapsed() >= Duration::from_millis(300) {
                running.painted = Instant::now();
                self.repaint();
            }
            return;
        };
        let Some(finished) = self.lab.packages.active.take() else {
            return;
        };
        let k = finished.approval.key;
        let s = k.scope();
        if self.b.scope_private(s) {
            return;
        }
        let (tone, result) = match outcome {
            Ok(Outcome::Installed) => (
                Tone::Good,
                "已保存文件，大小与官方 SHA-256 一致。未加载或启动模型".to_string(),
            ),
            Ok(Outcome::Removed) => (
                Tone::Good,
                "已移除本项目的指定文件，未改动服务端副本".into(),
            ),
            Ok(Outcome::Verified) => (Tone::Good, "文件字节数和 SHA-256 校验通过".into()),
            Ok(Outcome::Imported(name)) => (
                Tone::Good,
                format!("本机服务已确认 {name}。可刷新该服务的模型目录后手动选用"),
            ),
            Ok(Outcome::Inventory(rows)) if current && !finished.cancelled => {
                let n = rows.len();
                if let Operation::Inventory(c) = finished.approval.operation {
                    self.lab_catalog(
                        k.target,
                        c.id,
                        rows.iter().map(|r| r.name.clone()).collect(),
                        format!("本机服务报告 {n} 个模型"),
                    );
                    self.lab.packages.inventory.insert(s, (c, rows));
                }
                (
                    Tone::Good,
                    format!("本机服务报告 {n} 个模型。具体能力需单独测试"),
                )
            }
            Ok(Outcome::Inventory(_)) => (Tone::Warn, "配置已变化，丢弃过期模型目录".into()),
            Err(_)
                if finished.cancelled && matches!(finished.approval.choice, Choice::Import(_)) =>
            {
                (
                    Tone::Warn,
                    "已停止等待。导入可能已送达本机服务，请先核对目录，避免重复操作".into(),
                )
            }
            Err(_) if finished.cancelled => (
                Tone::Warn,
                "已经停止，已下载的部分保留在本机，不自动续传".into(),
            ),
            Err(e) => (Tone::Warn, e),
        };
        self.lab.packages.reports.insert(s, (tone, result));
        if let Err(e) = self.lab_refresh_packages(k) {
            self.lab.msg(k, e, Tone::Warn);
        }
        self.repaint();
    }
}
fn progress(r: &Pending, m: &mut Panel) {
    let p = r.approval.package;
    let (phase, bytes) = r.job.progress();
    m.status(
        format!(
            "{} · {} 秒",
            if r.cancelled {
                "正在停止"
            } else {
                stage(phase)
            },
            r.approval.requested.elapsed().as_secs()
        ),
        Tone::Accent,
    );
    if matches!(
        phase,
        Stage::Reading | Stage::Transferring | Stage::Verifying
    ) {
        m.label(format!("{} / {}", size(bytes), size(p.spec().bytes)));
        m.progress((bytes as f32 / p.spec().bytes as f32).min(1.), Tone::Accent);
    }
    if !r.cancelled && !matches!(r.approval.choice, Choice::Remove) {
        m.key(
            if phase == Stage::Transferring {
                "暂停下载"
            } else {
                "停止等待"
            },
            item(Action::Cancel(r.approval.id)),
        );
    }
}
pub(super) fn tasks(c: &Core, s: Scope, group: u8, m: &mut Panel) -> usize {
    if let Some(r) = c.lab.packages.running(s) {
        if group == 2 {
            m.button("◇", title(r.approval.choice), "本机组件", open());
            progress(r, m);
            return 1;
        }
    } else if let Some((tone, text)) = c.lab.packages.reports.get(&s)
        && group == (if *tone == Tone::Good { 3 } else { 1 })
    {
        m.button("◇", "本机模型", "查看", open());
        m.explain(text, *tone);
        return 1;
    }
    0
}

impl Shell {
    pub(super) fn lab_package_action(&mut self, c: &mut Core, k: Key, a: Action) -> Fallible {
        let s = k.scope();
        match a {
            Action::Open | Action::Refresh => {
                self.lab_ui.package_review = None;
                self.lab_go(Section::Packages);
                c.lab_refresh_packages(k)?;
                let resources = &mut c.lab.packages;
                if resources.reading.is_none()
                    && resources
                        .checked
                        .is_none_or(|i| i.elapsed() >= Duration::from_secs(60))
                {
                    let (tx, rx) = mpsc::channel();
                    resources.reading = Some(rx);
                    resources.checked = Some(Instant::now());
                    c.tasks.spawn_blocking(move || {
                        let _ = tx.send(devices());
                    });
                }
            }
            Action::Review(p, v) => {
                if c.lab.packages.active.is_some() {
                    return Err("请先等待另一个模型组件任务结束".into());
                }
                c.lab_refresh_packages(k)?;
                let stamp = c.lab.packages.shelves.get(&s).and_then(|r| r.stamp(p));
                match v {
                    Choice::Verify | Choice::Import(_)
                        if !stamp.is_some_and(|m| !m.partial && m.bytes == p.spec().bytes) =>
                    {
                        return Err("请先准备完整文件".into());
                    }
                    Choice::Remove if stamp.is_none() => return Err("没有可卸载的本机文件".into()),
                    Choice::Fetch if stamp.is_some_and(|m| !m.partial) => {
                        return Err("本机已存在同名文件".into());
                    }
                    _ => {}
                }
                let (operation, revision) = request(c, k, p, v)?;
                let id = c.ticket();
                self.lab_ui.package_review = Some(Approval {
                    id,
                    key: k,
                    package: p,
                    stamp,
                    choice: v,
                    operation,
                    revision,
                    requested: Instant::now(),
                });
                self.lab_go(Section::PackageReview(id));
            }
            Action::Confirm(id) => {
                let mut review = self
                    .lab_ui
                    .package_review
                    .take()
                    .filter(|v| {
                        v.id == id
                            && v.key == k
                            && v.requested.elapsed() < Duration::from_secs(120)
                            && v.current(c)
                    })
                    .ok_or("原文件、服务或线路已变化，请重新核对")?;
                if self.lab_ui.section != Section::PackageReview(id)
                    || c.lab.packages.active.is_some()
                {
                    return Err("本次操作已失效或已有其他任务".into());
                }
                let job = api::Job::start(
                    &c.root,
                    k.target,
                    review.package,
                    review.stamp,
                    review.operation.clone(),
                )?;
                review.requested = Instant::now();
                c.lab.packages.active = Some(Pending {
                    approval: review,
                    job,
                    cancelled: false,
                    painted: Instant::now(),
                });
                c.lab.packages.reports.remove(&s);
                self.lab_reset(Section::Packages);
            }
            Action::Cancel(id) => {
                let Some(v) = c
                    .lab
                    .packages
                    .active
                    .as_mut()
                    .filter(|p| p.approval.id == id && p.approval.key.scope() == s)
                else {
                    return Err("该组件任务已结束".into());
                };
                if v.approval.choice == Choice::Remove {
                    return Err("正在等待本机文件回执".into());
                }
                v.cancelled = true;
                v.job.cancel();
            }
        }
        Ok(())
    }
}

fn summary(p: Package, m: &mut Panel) {
    let s = p.spec();
    m.section(s.name);
    m.label(format!("GGUF · Q4_K_M · Apache 2.0 · {} 字节", s.bytes));
    m.paragraph(s.origin());
    m.paragraph(s.file);
    m.label("文件 SHA-256");
    m.paragraph(s.sha256);
}
fn installed(path: &Shelf, p: Package) -> String {
    match path.stamp(p) {
        None => size(p.spec().bytes),
        Some(file) if file.partial => format!("未完成 {}", size(file.bytes)),
        Some(file) if file.bytes != p.spec().bytes => "大小异常".into(),
        Some(_) => "本机已有".into(),
    }
}
fn endpoints(c: &Core) -> impl Iterator<Item = &Connection> {
    c.b.providers
        .iter()
        .map(|v| &v.config)
        .filter(|v| local_service(c, v.id).is_ok())
}
impl Shell {
    pub(super) fn lab_package_panel(&self, c: &Core, k: Key, page: Section, m: &mut Panel) {
        let s = k.scope();
        let state = &c.lab.packages;
        m.title = "本机模型".into();
        if let Some(r) = state.running(s) {
            m.section(title(r.approval.choice));
            progress(r, m);
        } else if let Some((tone, text)) = state.reports.get(&s) {
            m.explain(text, *tone);
        }
        let Some(shelf) = state.shelves.get(&s) else {
            m.key("核对本机资源", item(Action::Refresh));
            return;
        };
        let device = &shelf.device;
        match page {
            Section::Packages => {
                m.section("本机资源");
                m.label(format!(
                    "{} · {} 个逻辑处理器{}",
                    device.architecture,
                    device.threads,
                    if device.avx2 { " · AVX2" } else { "" }
                ));
                m.label(format!(
                    "可用内存 {} / {}",
                    amount(device.available),
                    amount(device.physical)
                ));
                m.label(format!("可用磁盘 {}", amount(device.disk)));
                if state.adapters.is_empty() {
                    m.label(if state.reading.is_some() {
                        "正在核对本机显卡"
                    } else {
                        "显卡容量未知"
                    });
                }
                for card in &state.adapters {
                    if card.count > 1 {
                        m.label(format!("{} · {} 个同规格适配器", card.name, card.count))
                    } else {
                        m.label(&card.name);
                    }
                    m.label(format!(
                        "每个专用显存 {} · 共享上限 {}",
                        size(card.dedicated),
                        size(card.shared)
                    ));
                }
                if !state.adapters.is_empty() {
                    m.explain("上限由系统报告，不代表空闲容量。共享部分占用系统内存，各显卡数值不能直接相加。",Tone::Subtle);
                }
                m.explain("文件体积不能代表运行时占用。推理服务的目录会显示它报告的显存用量。没有自动加载、下载或发送资料。",Tone::Subtle);
                for p in Package::ALL {
                    m.button(
                        "◇",
                        p.spec().name,
                        installed(shelf, p),
                        cmd(A::Go(Section::PackageDetails(p))),
                    );
                }
                {
                    m.label("轻量版可选下载。标准与高性能候选仅支持核对已准备的文件。");
                }
                m.key("重新检查本机文件", item(Action::Refresh));
                m.section("已连接的本机服务");
                let mut count = 0;
                for cfg in endpoints(c) {
                    count += 1;
                    m.button(
                        "›",
                        short(&cfg.name, 30),
                        "查看目录与显存",
                        item(Action::Review(Package::Light, Choice::Inventory(cfg.id))),
                    );
                }
                if count == 0 {
                    m.explain("可以连接本机已有的 Ollama 服务。目录检查只支持不需凭据且已勾选本机限定的连接。",Tone::Subtle);
                }
                m.key(
                    "连接 Ollama",
                    services::service(services::ProviderAction::Preset(0)),
                );
                if let Some((cfg, list)) = state.inventory.get(&s) {
                    m.section(format!("{} · {}", cfg.name, cfg.host().unwrap_or_default()));
                    for model in list.iter().take(32) {
                        m.label(format!(
                            "{} · {}",
                            short(&model.name, 40),
                            size(model.bytes)
                        ));
                        m.label(format!(
                            "{} · {} · 当前显存 {}",
                            model.parameters,
                            model.quantization,
                            amount(model.vram)
                        ));
                        if let Some(n) = model.context {
                            m.label(format!("当前上下文 {n} 令牌"));
                        }
                        m.paragraph(format!("服务清单摘要 {}", model.sha256));
                    }
                    if list.len() > 32 {
                        m.label("这里只列前 32 项，完整列表在对应连接中");
                    }
                    m.key("打开此连接", cmd(A::Go(Section::Service(cfg.id))));
                }
                m.key("连接与模型", cmd(A::Go(Section::Services)));
                m.key("任务中心", cmd(A::Go(Section::Tasks)));
            }
            Section::PackageDetails(p) => {
                summary(p, m);
                let spec = p.spec();
                m.label("本项目模型目录");
                m.paragraph(shelf.directory.display().to_string());
                let stamp = shelf.stamp(p);
                if let Some(file) = stamp {
                    m.label(format!(
                        "{} · 本机 {} 字节",
                        if file.partial {
                            "未完成"
                        } else {
                            "已有文件"
                        },
                        file.bytes
                    ));
                }
                if device.available.is_some_and(|n| n <= spec.bytes) {
                    m.explain(
                        "当前可用内存小于或等于文件大小，运行时还需上下文和推理空间。",
                        Tone::Warn,
                    );
                }
                if stamp.is_some_and(|f| !f.partial && f.bytes == spec.bytes) {
                    m.key(
                        "核对整份文件的 SHA-256",
                        item(Action::Review(p, Choice::Verify)),
                    );
                    if writable(p) {
                        if endpoints(c).next().is_none() {
                            m.explain(
                                "需要运行时，请先连接信任的本机 Ollama 并选择限本机处理。",
                                Tone::Subtle,
                            );
                            m.key(
                                "添加本机 Ollama",
                                services::service(services::ProviderAction::Preset(0)),
                            );
                        }
                        for cfg in endpoints(c) {
                            m.button(
                                "›",
                                format!("导入 {}", short(&cfg.name, 22)),
                                "先看范围",
                                item(Action::Review(p, Choice::Import(cfg.id))),
                            );
                        }
                    }
                } else if stamp.is_some_and(|f| !f.partial || f.bytes > spec.bytes) {
                    m.explain("本机大小不符，不会覆盖或使用这个文件。", Tone::Warn);
                } else if writable(p) {
                    m.key(
                        if stamp.is_some() {
                            "核对后继续下载"
                        } else {
                            "查看下载范围"
                        },
                        item(Action::Review(p, Choice::Fetch)),
                    );
                }
                if !writable(p) {
                    m.explain(
                        "此项仅供查看来源或核对已有文件。当前版本不会为它下载、导入或卸载。",
                        Tone::Subtle,
                    );
                }
                if writable(p) && stamp.is_some() {
                    m.key("查看卸载范围", item(Action::Review(p, Choice::Remove)));
                }
                m.key("返回本机模型", open());
            }
            Section::PackageReview(id) => {
                let Some(review) = self
                    .lab_ui
                    .package_review
                    .as_ref()
                    .filter(|v| v.key == k && v.id == id)
                else {
                    m.status("这次核对已结束", Tone::Subtle);
                    return;
                };
                let p = review.package;
                if !matches!(review.choice, Choice::Inventory(_)) {
                    summary(p, m);
                    m.paragraph(shelf.directory.display().to_string());
                }
                m.section(title(review.choice));
                match &review.operation {
                    Operation::Fetch(route) => {
                        m.label(route.label().unwrap_or_default());
                        m.label(format!(
                            "剩余 {} 字节",
                            p.spec()
                                .bytes
                                .saturating_sub(review.stamp.map_or(0, |v| v.bytes))
                        ));
                        m.label(format!("本机可用磁盘 {}", amount(shelf.device.disk)));
                        m.explain(format!("从 Qwen 在 ModelScope 的官方仓库和其 HTTPS 分发服务获取此文件，读取限速约 {} MiB/秒。仅请求模型，不发送网页内容或账号。完成后核对 SHA-256。按需暂停，重启后仍需主动续传。",api::MAX_MIB_PER_SECOND),Tone::Warn);
                    }
                    Operation::Verify => m.explain(
                        "只读取此文件，核对字节数和完整 SHA-256。大文件需要一些时间。",
                        Tone::Subtle,
                    ),
                    Operation::Import(cfg) => {
                        m.label(format!("{} · {}", cfg.name, cfg.host().unwrap_or_default()));
                        m.paragraph(p.ollama_name());
                        m.explain("先在本机校验完整文件，再通过回环地址将模型复制到所选 Ollama 并注册以上名称。服务可能另占用同等磁盘空间。不会执行推理或改动已有连接。若服务已存在同名模型，将停止。",Tone::Warn);
                    }
                    Operation::Inventory(cfg) => {
                        m.label(format!("{} · {}", cfg.name, cfg.host().unwrap_or_default()));
                        m.explain("只通过回环地址读取此服务的模型目录和已加载模型的资源用量。不会调用推理。",Tone::Subtle);
                    }
                    Operation::Remove => {
                        m.explain("永久移除以下本项目文件。只处理本应用创建的文件，其他项目和已导入外部服务的副本独立保留。",Tone::Warn);
                        let file = review.stamp.filter(|s| s.partial).map_or_else(
                            || p.spec().file.to_owned(),
                            |_| format!("{}.zhi-part", p.spec().file),
                        );
                        m.paragraph(shelf.directory.join(file).display().to_string());
                    }
                }
                m.key("取消", cmd(A::Back));
                if review.choice == Choice::Remove {
                    m.danger("确认永久移除此文件", item(Action::Confirm(id)));
                } else {
                    m.key(title(review.choice), item(Action::Confirm(id)));
                }
            }
            _ => {}
        }
    }
}
