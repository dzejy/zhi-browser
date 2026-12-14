//! Process measurements are optional, read only and demand driven. A sample
//! can outlive the view requesting it, but never revives a page or job.
use crate::{
    model::*,
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::Core,
    shell::Shell,
    spaces::{GroupOp, Op, TabSection},
    ui::*,
};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
    time::{Duration, Instant},
};
mod windows;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Browser,
    Shared,
    Service(Id),
    Bridge,
}
#[derive(Clone, Debug)]
struct Process {
    pid: u32,
    start: u64,
    role: Role,
    private: Option<u64>,
    rss: Option<u64>,
    ticks: u64,
    cpu: Option<f64>,
    handles: Option<u32>,
    gpu: Option<u64>,
}
impl Process {
    fn compare(&mut self, other: &Process, seconds: f64, cores: f64) {
        if seconds > 0.1
            && self.start == other.start
            && self.pid == other.pid
            && other.ticks <= self.ticks
        {
            self.cpu = Some(
                ((self.ticks - other.ticks) as f64 / 100_000. / seconds / cores.max(1.)).min(100.),
            )
        }
    }
}
#[derive(Debug)]
struct Sample {
    time: Instant,
    items: HashMap<u32, Process>,
    missed: usize,
    gpu_ok: bool,
    ram: Option<(u64, u32)>,
}
fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / 1_048_576.)
}
fn mem(bytes: Option<u64>) -> String {
    bytes.map(mib).unwrap_or_else(|| "暂无数据".into())
}
impl Sample {
    fn total(&self) -> u64 {
        self.items.values().filter_map(|p| p.private).sum()
    }
    fn gap(&self) -> usize {
        self.missed + self.items.values().filter(|p| p.private.is_none()).count()
    }
    fn compare(&mut self, last: &Self) {
        let seconds = self.time.saturating_duration_since(last.time).as_secs_f64();
        let cores = std::thread::available_parallelism().map_or(1, usize::from) as f64;
        for (pid, p) in &mut self.items {
            if let Some(old) = last.items.get(pid) {
                p.compare(old, seconds, cores)
            }
        }
    }
}
#[derive(Default)]
pub struct Monitor {
    sample: Option<Sample>,
    receiver: Option<mpsc::Receiver<Fallible<Sample>>>,
    requested: Option<Instant>,
    failed: Option<(Instant, String)>,
    before: Option<(u64, Instant)>,
    retry: Option<Instant>,
    gpu: bool,
    pressure_check: Option<Instant>,
    pub pressure: bool,
    high_samples: u8,
}
impl Monitor {
    pub fn current_mib(&self) -> u64 {
        self.sample
            .as_ref()
            .filter(|s| s.gap() == 0 && s.time.elapsed().as_secs() < 10)
            .map_or(0, |s| s.total() / 1_048_576)
    }
    pub fn request(&mut self, gpu: bool) {
        self.requested = Some(Instant::now());
        self.gpu |= gpu
    }
    pub fn take_baseline(&mut self) {
        if self
            .before
            .is_none_or(|(_, t)| t.elapsed() > Duration::from_secs(12))
            && let Some(v) = &self.sample
            && v.time.elapsed() < Duration::from_secs(5)
            && v.gap() == 0
        {
            self.before = Some((v.total(), Instant::now()))
        }
    }
    fn pressure(&mut self) {
        if self
            .pressure_check
            .is_some_and(|v| v.elapsed() < Duration::from_secs(12))
        {
            return;
        }
        self.pressure_check = Some(Instant::now());
        let Some((available, load)) = windows::available() else {
            return;
        };
        if available < 1_200 * 1_048_576 || load >= 92 {
            self.high_samples = self.high_samples.saturating_add(1);
            self.pressure = self.high_samples >= 2
        } else if available > 2_000 * 1_048_576 && load < 84 {
            self.high_samples = 0;
            self.pressure = false
        }
    }
}
impl Core {
    pub fn performance_poll(&mut self) {
        let monitor = &mut self.monitor;
        monitor.pressure();
        if let Some(r) = monitor.receiver.as_ref() {
            let response = match r.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Disconnected) => Err("本次进程采样中止".into()),
                Err(mpsc::TryRecvError::Empty) => return,
            };
            monitor.receiver = None;
            match response {
                Ok(mut data) => {
                    if let Some(v) = &monitor.sample {
                        data.compare(v)
                    }
                    monitor.sample = Some(data);
                    monitor.failed = None
                }
                Err(msg) => monitor.failed = Some((Instant::now(), msg)),
            }
            self.repaint();
            return;
        }
        if monitor.requested.is_none_or(|v| v.elapsed().as_secs() >= 4)
            || monitor
                .retry
                .is_some_and(|v| v.elapsed() < Duration::from_millis(1750))
        {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        monitor.receiver = Some(rx);
        monitor.retry = Some(Instant::now());
        let gpu = std::mem::take(&mut monitor.gpu);
        let services = self.net.managed_processes();
        self.tasks.spawn_blocking(move || {
            let _ = tx.send(windows::snapshot(services, gpu));
        });
    }
    /// The native engine ID is a hint. Only current, re-confirmed descendants
    /// can contribute. Shared renderers are counted once in the process view.
    fn renderer(&self, t: &Tab) -> Option<&Process> {
        let data = self.monitor.sample.as_ref()?;
        let (pid, linked) = t.act.renderer?;
        if t.act.life != Life::Live || t.act.doc == 0 || linked > data.time {
            return None;
        }
        data.items.get(&pid).filter(|p| p.role == Role::Shared)
    }
    pub fn workspace_memory(&self, ws: Id) -> String {
        let Some(data) = &self.monitor.sample else {
            return "正在读取本机进程用量".into();
        };
        if data.time.elapsed().as_secs() > 7 {
            return "更新进程用量中…".into();
        }
        let mut pids = HashSet::new();
        let mut shared = HashSet::new();
        let mut total = 0;
        for t in self.b.tabs.iter().filter(|t| t.workspace == ws) {
            let Some(process) = self.renderer(t) else {
                continue;
            };
            if self.b.tabs.iter().any(|v| {
                v.workspace != ws && self.renderer(v).is_some_and(|p| p.pid == process.pid)
            }) {
                shared.insert(process.pid);
                continue;
            }
            if let Some(bytes) = process.private
                && pids.insert(process.pid)
            {
                total += bytes
            }
        }
        if pids.is_empty() {
            return format!("无单独可计的渲染进程 · 跨区共享 {}", shared.len());
        }
        format!("渲染估算 {} · {} 个跨区共享另计", mib(total), shared.len())
    }
    pub fn idle_candidates(&self, clock: Id) -> Vec<Id> {
        let mut candidates = self
            .b
            .tabs
            .iter()
            .filter(|t| {
                let period = self
                    .b
                    .space(t.workspace)
                    .and_then(|s| s.idle_minutes)
                    .unwrap_or(self.b.prefs.idle_minutes) as u64
                    * 60_000;
                if period == 0 {
                    return false;
                }
                let delay = if self.monitor.pressure && self.b.prefs.pressure_sleep {
                    period.min(5 * 60_000)
                } else {
                    period
                };
                clock.saturating_sub(t.last_used) >= delay
                    && !self.lab_holds(t.id)
                    && !self.discarding(t.id)
                    && self.b.safe_to_sleep(t.id).is_ok()
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|v| {
            (
                v.last_used / 60_000,
                std::cmp::Reverse(self.renderer(v).and_then(|p| p.private).unwrap_or(0)),
            )
        });
        candidates
            .into_iter()
            .take(if self.monitor.pressure { 2 } else { 1 })
            .map(|v| v.id)
            .collect()
    }
}
impl Shell {
    pub fn performance_panel(&self, c: &Core, l: &Layer, m: &mut Panel) {
        let b = &c.b;
        let monitor = &c.monitor;
        let loading = b
            .tabs
            .iter()
            .filter(|t| t.act.life == Life::Opening)
            .count();
        let active = b.tabs.iter().filter(|t| t.act.life == Life::Live).count();
        let sleeping = b
            .tabs
            .iter()
            .filter(|t| t.act.life == Life::Sleeping)
            .count();
        let delayed = b
            .tabs
            .iter()
            .filter(|t| t.act.life == Life::Lazy && !t.internal())
            .count();
        m.label(format!(
            "{} 个标签 · {active} 运行 · {loading} 打开中",
            b.tabs.len()
        ));
        m.label(format!("{sleeping} 休眠 · {delayed} 延迟加载 · 未启用冻结"));
        m.chips(
            ["概况", "进程", "工作区", "标签", "任务", "显存"]
                .iter()
                .enumerate()
                .map(|(i, s)| (s.to_string(), Intent::Mode(i), l.mode == i))
                .collect(),
            3,
        );
        if let Some((_, e)) = &monitor.failed {
            m.status(e, Tone::Warn)
        }
        if let Some(v) = &monitor.sample {
            let gap = v.gap();
            let private = v.total();
            let total_handles = v.items.values().filter_map(|p| p.handles).sum::<u32>();
            m.section(format!(
                "{} 私有提交 · {} 个进程",
                mib(private),
                v.items.len()
            ));
            if gap > 0 {
                m.status(format!("另有 {gap} 个进程不可读或已退出"), Tone::Warn)
            }
            if let Some((prior, start)) = monitor.before
                && v.time > start
            {
                m.label(format!(
                    "回收操作前后 · {} → {}，{:+.1} MiB",
                    mib(prior),
                    mib(private),
                    (private as i64 - prior as i64) as f64 / 1_048_576.
                ))
            }
            if v.items.values().any(|p| p.cpu.is_some()) {
                m.label(format!(
                    "CPU {:.1}% · {total_handles} 个句柄 · {} 秒前采集",
                    v.items.values().filter_map(|p| p.cpu).sum::<f64>(),
                    v.time.elapsed().as_secs()
                ))
            } else {
                m.label("第二次采样后显示 CPU 使用率")
            }
            if l.mode == 0 {
                if let Some((ram, pct)) = v.ram {
                    m.label(format!("系统内存已用 {pct}% · 可用 {}", mib(ram)))
                }
                if monitor.pressure {
                    m.status("连续两次内存压力偏高", Tone::Warn)
                }
                let services = v
                    .items
                    .values()
                    .filter(|p| matches!(p.role, Role::Service(_)))
                    .filter_map(|v| v.private)
                    .sum::<u64>();
                let browser = v
                    .items
                    .get(&std::process::id())
                    .and_then(|p| p.private)
                    .unwrap_or_default();
                m.label(format!(
                    "主进程 {} · 内置代理 {}",
                    mib(browser),
                    mib(services)
                ));
                m.label(format!(
                    "其余子进程 {}",
                    mib(private.saturating_sub(browser + services))
                ));
                m.explain("按本次启动的进程树去重，外部模型、其他应用和显存均不计入私有提交。CPU 按全机逻辑处理器数折算。",Tone::Subtle);
                m.section("前台动效");
                m.label(self.frames.description());
                if let Some(info) = self.frames.summary() {
                    m.explain(info, Tone::Subtle);
                    m.explain("本窗连续动效准备间隔 P50 / P95。包含调度时间，未测网页或显卡呈现。压力解除后恢复原偏好。",Tone::Subtle)
                } else {
                    m.label("持续绘制时开始统计")
                }
            }
            if matches!(l.mode, 1 | 5) {
                let gpu = l.mode == 5;
                if gpu && !v.gpu_ok {
                    m.explain("等待 Windows 专用显存计数器，不可用时留空。", Tone::Warn)
                } else if gpu {
                    m.label(format!(
                        "可归属专用显存 {}",
                        mib(v.items.values().filter_map(|v| v.gpu).sum())
                    ));
                    m.explain(
                        "按驱动报告的 PID 与设备相加，不包括共享内存，可能包含进程间共享纹理。",
                        Tone::Subtle,
                    )
                }
                let mut rows = v.items.values().collect::<Vec<_>>();
                rows.sort_by_key(|p| std::cmp::Reverse(if gpu { p.gpu } else { p.private }));
                for p in rows {
                    let tabs = b
                        .tabs
                        .iter()
                        .filter(|t| c.renderer(t).is_some_and(|v| v.pid == p.pid))
                        .collect::<Vec<_>>();
                    let label = match p.role {
                        Role::Service(id) => {
                            format!("线路 · {}", b.env(id).map_or("服务", |e| e.name.as_str()))
                        }
                        Role::Bridge => "本机通信桥".to_owned(),
                        Role::Browser => "主进程".to_owned(),
                        Role::Shared => match tabs.len() {
                            0 => "共享或辅助进程".to_owned(),
                            1 => "网页渲染".to_owned(),
                            n => format!("共享渲染 · {n} 页"),
                        },
                    };
                    m.section(format!("{label} · PID {}", p.pid));
                    if gpu {
                        m.label(mem(p.gpu))
                    } else {
                        m.label(format!("私有 {} · 驻留 {}", mem(p.private), mem(p.rss)));
                        if let (Some(cpu), Some(handles)) = (p.cpu, p.handles) {
                            m.label(format!("CPU {cpu:.1}% · {handles} 个句柄"))
                        }
                    }
                    for t in tabs
                        .into_iter()
                        .filter(|t| !b.private(t.id) && t.transient.is_none())
                    {
                        m.button(
                            "↗",
                            t.display(),
                            b.space(t.workspace).map_or("", |s| s.name.as_str()),
                            Intent::SpaceOp(Op::Group(GroupOp::Jump(t.id))),
                        )
                    }
                }
            }
        } else {
            m.label("首次采样中…")
        }
        match l.mode {
            0 => {
                m.button(
                    "◴",
                    "默认空闲后休眠",
                    if b.prefs.idle_minutes == 0 {
                        "关闭".into()
                    } else {
                        format!("{} 分钟", b.prefs.idle_minutes)
                    },
                    Intent::Flip(Flag::Idle),
                );
                m.toggle(
                    "内存紧张时允许提前到 5 分钟",
                    b.prefs.pressure_sleep,
                    Intent::Flip(Flag::Pressure),
                );
                m.key(
                    "调整本区休眠与归档",
                    Intent::Show(Sheet::Collections(TabSection::Archive)),
                );
                m.key("休眠本区空闲标签", Intent::SpaceOp(Op::Hibernate(self.ws)));
                m.explain("保留正在使用、未提交、媒体、传输、会话授权和未确认的页面。内存紧张时也需先启用休眠。",Tone::Subtle);
            }
            2 => {
                for s in &b.workspaces {
                    if b.env(s.environment).is_some_and(|v| v.private) {
                        continue;
                    }
                    m.button(
                        &s.icon,
                        &s.name,
                        format!("{} 个标签", b.in_space(s.id).count()),
                        Intent::Switch(s.id),
                    );
                    m.label(c.workspace_memory(s.id));
                    m.key("休眠本区空闲项", Intent::SpaceOp(Op::Hibernate(s.id)));
                }
            }
            3 => {
                for t in b.in_space(self.ws) {
                    if b.private(t.id) {
                        continue;
                    }
                    let reason = if c.lab_holds(t.id) {
                        "任务正在使用".into()
                    } else {
                        b.safe_to_sleep(t.id)
                            .err()
                            .unwrap_or_else(|| "可休眠".into())
                    };
                    m.button(
                        "↗",
                        t.display(),
                        reason,
                        Intent::SpaceOp(Op::Group(GroupOp::Jump(t.id))),
                    );
                    if let Some(p) = c.renderer(t) {
                        m.label(format!(
                            "渲染进程 {} · {} · 可能共享",
                            p.pid,
                            mem(p.private)
                        ))
                    }
                    m.keys([
                        ("休眠", Intent::Tab(t.id, TabAction::Sleep), false),
                        (
                            if t.protected {
                                "解除保护"
                            } else {
                                "保护"
                            },
                            Intent::Tab(t.id, TabAction::Protect),
                            t.protected,
                        ),
                    ]);
                }
            }
            4 => {
                m.section(format!(
                    "{} 项后台任务 · {} 个受控页面",
                    c.lab_busy(),
                    c.control.count()
                ));
                m.label(format!(
                    "{} 页正在传输",
                    b.tabs.iter().filter(|t| t.act.transferring).count()
                ));
                m.explain(
                    "在各自管理页中查看与停止。脚本及扩展可共用渲染进程，未拆分独立消耗。",
                    Tone::Subtle,
                );
                for t in [
                    Tool::Tasks,
                    Tool::Agent,
                    Tool::Ai,
                    Tool::Downloads,
                    Tool::Proxy,
                    Tool::Scripts,
                    Tool::Extensions,
                ] {
                    m.tool(t)
                }
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_relative_to_all_processors_and_pid_reuse() {
        let mut p = Process {
            pid: 1,
            role: Role::Browser,
            start: 1,
            ticks: 1,
            cpu: None,
            handles: None,
            gpu: None,
            rss: None,
            private: None,
        };
        let old = p.clone();
        p.ticks += 10_000_000;
        p.compare(&old, 2., 4.);
        assert_eq!(p.cpu, Some(12.5));
        p.cpu = None;
        p.start = 2;
        p.compare(&old, 2., 4.);
        assert!(p.cpu.is_none())
    }
}
