//! Session boundaries apply even while the last GPUI window is hidden. The
//! process never creates a general background task on login or changes system
//! policy. A tray icon is paired with real work and a successful hide.
use crate::{
    configuration::Receipt,
    model::*,
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{Core, Notice},
    shell::{Cx, Shell},
    ui::{Confirm, Intent, Sheet},
};
use gpui::Window;
use std::time::{Duration, Instant};
mod windows;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Lock,
    Unlock,
    Sleep,
    Wake,
    Battery,
    End,
    Restore,
    Menu,
    Pause,
    Tasks,
    Downloads,
    Exit,
    Restart,
    IdleExit,
}
impl Signal {
    fn fence(self) -> bool {
        matches!(self, Self::Lock | Self::Sleep | Self::End)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Tray(bool),
    Delay(u32),
    WhenLocked(bool),
    Pause,
    Quit,
}
pub struct LifeCycle {
    watcher: windows::Watcher,
    hidden: Option<Id>,
    idle: Option<Instant>,
    idle_request: bool,
    locked: bool,
    sleep: bool,
    paused: bool,
    offline: bool,
    last_check: Instant,
    tip: String,
    pub low_power: bool,
    pub ending: Option<(Id, u64, Instant)>,
}
impl Default for LifeCycle {
    fn default() -> Self {
        Self {
            watcher: windows::Watcher::new(),
            hidden: None,
            idle: None,
            idle_request: false,
            locked: false,
            sleep: false,
            paused: false,
            offline: false,
            last_check: Instant::now(),
            tip: String::new(),
            low_power: windows::low_power(),
            ending: None,
        }
    }
}
impl LifeCycle {
    pub fn interactive(&self) -> bool {
        !self.blocked() && self.hidden.is_none() && self.ending.is_none()
    }
    pub fn automatic(&self) -> bool {
        self.interactive() && !self.paused
    }
    pub fn blocked(&self) -> bool {
        self.sleep || self.locked
    }
    pub fn hidden(&self, id: Id) -> bool {
        self.hidden == Some(id)
    }
    pub fn offline(&self) -> bool {
        self.offline
    }
    fn title(&self, work: usize) -> String {
        if self.blocked() {
            "智浏览器 · 系统会话已暂停".into()
        } else if self.paused {
            "智浏览器 · 已暂停计划，点击查看".into()
        } else if work == 0 {
            "智浏览器 · 工作完成，即将退出".into()
        } else {
            format!("智浏览器 · 后台工作 {work} 项 · 单击打开")
        }
    }
    fn icon(&mut self, work: usize) -> Fallible {
        let tip = self.title(work);
        if tip != self.tip {
            self.watcher.show(&tip)?;
            self.tip = tip;
        }
        Ok(())
    }
    fn reset(&mut self) {
        self.watcher.remove();
        self.tip.clear();
        self.idle = None;
        self.idle_request = false;
        self.hidden = None
    }
    #[cfg(feature = "qa")]
    pub fn trace(&self) -> serde_json::Value {
        serde_json::json!({"watch":self.watcher.id(),"registered":self.watcher.registered,"locked":self.locked,
            "sleep":self.sleep,"paused":self.paused,"hidden":self.hidden,"low_power":self.low_power,
            "offline":self.offline,"ending":self.ending.is_some(),"interactive":self.interactive()})
    }
}
impl Core {
    pub fn ongoing(&self) -> usize {
        self.lab_busy() + self.transfer_busy()
    }
    fn background_ok(&self) -> bool {
        !self.b.tabs.iter().any(|t| {
            self.b.private(t.id)
                || t.transient.is_some()
                || t.act.dirty
                || !t.act.memo_owners.is_empty()
                || t.act.controlled
                || t.act.streaming
                || t.act.captures > 0
                || t.act.playing
                || t.act.pip
        }) && self.lab_can_background()
            && self.boxes.len() == 1
            && !self.skin.saving()
            && self.b.prefs.tray
    }
    pub fn allow_tray(&mut self, id: Id, handle: isize) -> Fallible<bool> {
        if !self.background_ok() || !self.life.interactive() || self.ongoing() == 0 {
            return Ok(false);
        }
        if self.hosts.handles.get(&id) != Some(&handle) {
            return Err("主窗口标识已更改，请重新打开菜单".into());
        }
        self.changed();
        self.flush()?;
        // Show before hiding: there must always be a reachable window or icon.
        self.life.icon(self.ongoing())?;
        if let Err(e) = windows::visible(handle, false, false) {
            self.life.reset();
            return Err(e);
        }
        self.life.hidden = Some(id);
        self.stop_control();
        self.hotkeys.stop();
        self.hotkeys.retry = true;
        if let Err(e) = self.place(id, handle, 1., &[], &[], true, None) {
            self.restore_tray(false)?;
            return Err(e);
        }
        self.repaint();
        Ok(true)
    }
    pub fn restore_tray(&mut self, activate: bool) -> Fallible {
        if self.life.blocked() {
            return Err("系统会话暂停中，未打开外部内容".into());
        }
        let Some(id) = self.life.hidden else {
            return Ok(());
        };
        let handle = self
            .hosts
            .handles
            .get(&id)
            .copied()
            .ok_or("主窗口无法恢复")?;
        windows::visible(handle, true, activate)?;
        self.life.reset();
        self.repaint();
        Ok(())
    }
    fn suspend_session(&mut self, signal: Signal) {
        let keep = signal == Signal::Lock
            && !self.life.sleep
            && self.b.prefs.continue_downloads_on_lock
            && !self.b.tabs.iter().any(|t| self.b.private(t.id));
        if signal == Signal::Sleep {
            self.life.sleep = true
        } else {
            self.life.locked = true
        }
        self.hotkeys.stop();
        self.hotkeys.retry = true;
        self.stop_control();
        self.lab_pause_all();
        if !self.life.offline || !keep {
            self.life.offline = true;
            let approved = self.transfer_lock(keep);
            self.sleep_routes(&approved);
        }
        for q in self.boxes.values_mut() {
            q.push_back(Notice::Session(signal))
        }
        self.repaint();
        if !self.skin.saving() {
            let _ = self.flush();
        }
    }
    fn return_session(&mut self, signal: Signal) {
        let was = self.life.blocked();
        if signal == Signal::Wake {
            self.life.sleep = false
        } else {
            self.life.locked = false
        }
        if !was {
            return;
        }
        if self.life.blocked() {
            self.repaint();
            return;
        }
        if self.life.offline {
            self.transfer_unlock();
            self.life.offline = false;
            self.wake_routes();
        }
        for q in self.boxes.values_mut() {
            q.push_back(Notice::Session(signal))
        }
        self.repaint()
    }
    pub fn pause_tasks(&mut self) {
        self.life.paused = !self.life.paused;
        if self.life.paused {
            self.stop_control();
            self.lab_pause_all();
            self.transfer_pause_all()
        }
        self.repaint();
    }
    pub fn poll_lifetime(&mut self) {
        use Signal::*;
        for mut event in self.life.watcher.drain() {
            if event == Menu && !self.life.blocked() && self.life.hidden.is_some() {
                let Some(selected) = self.life.watcher.menu(self.life.paused) else {
                    continue;
                };
                event = selected;
            }
            match event {
                Lock | Sleep | End => self.suspend_session(event),
                Unlock | Wake => self.return_session(event),
                Restart => {
                    self.life.watcher.reset();
                    self.life.tip.clear()
                }
                Battery => {
                    self.life.low_power = windows::low_power();
                    self.repaint()
                }
                Restore | Tasks | Downloads | Pause | Exit
                    if !self.life.blocked() && self.life.hidden.is_some() =>
                {
                    let id = self.life.hidden.unwrap();
                    if event == Pause {
                        self.pause_tasks();
                        continue;
                    }
                    if let Err(e) = self.restore_tray(true) {
                        self.error(id, e);
                        continue;
                    }
                    self.notify(id, Notice::Session(event))
                }
                _ => {}
            }
        }
        if self.life.last_check.elapsed() < Duration::from_millis(900) {
            return;
        }
        self.life.last_check = Instant::now();
        self.life.watcher.retry();
        if let Some((id, _, when)) = self.life.ending
            && when.elapsed().as_secs() >= 15
        {
            self.life.ending = None;
            let _ = self.restore_tray(false);
            self.error(id, "退出前保存尚未确认。窗口和输入仍保留，请稍后重试")
        }
        if let Some(id) = self.life.hidden {
            let work = self.ongoing();
            if let Err(msg) = self.life.icon(work) {
                let _ = self.restore_tray(false);
                self.error(id, msg);
                return;
            }
            if self.life.ending.is_some() || self.life.blocked() || self.life.idle_request {
                return;
            }
            if !self.background_ok() {
                let _ = self.restore_tray(false);
                return;
            }
            if work != 0 {
                self.life.idle = None;
                return;
            }
            let when = self.life.idle.get_or_insert_with(Instant::now);
            if when.elapsed().as_secs() >= u64::from(self.b.prefs.idle_exit_secs.clamp(15, 3600)) {
                self.life.idle_request = true;
                self.notify(id, Notice::Session(IdleExit))
            }
        }
    }
    pub fn close_risk(&self, id: Id) -> bool {
        self.boxes.len() <= 1 && self.ongoing() > 0
            || self
                .b
                .tabs
                .iter()
                .filter(|t| self.b.space(t.workspace).is_some_and(|s| s.window == id))
                .any(|t| t.act.dirty || t.act.transferring || t.act.controlled || t.act.streaming)
    }
}

impl Shell {
    pub fn life_settings(&self, c: &Core, m: &mut Panel) {
        let p = &c.b.prefs;
        m.section("关闭与后台");
        m.toggle(
            "仍有任务时收至托盘",
            p.tray,
            Intent::Life(Op::Tray(!p.tray)),
        );
        if p.tray {
            if !c.life.watcher.registered {
                m.status("系统会话通知未连接，将保留主窗口", Tone::Warn)
            }
            m.label("后台空闲后退出");
            m.chips(
                [(15, "15 秒"), (60, "1 分钟"), (300, "5 分钟")]
                    .into_iter()
                    .map(|(s, title)| {
                        (
                            title.to_owned(),
                            Intent::Life(Op::Delay(s)),
                            p.idle_exit_secs == s,
                        )
                    })
                    .collect(),
                3,
            );
        }
        m.toggle(
            "锁屏时保留已授权的普通下载",
            p.continue_downloads_on_lock,
            Intent::Life(Op::WhenLocked(!p.continue_downloads_on_lock)),
        );
        m.explain("锁屏会暂停网页联网、系统保存和模型请求，并撤回控制。只允许已在下载中心传输的普通任务沿已核对的固定线路继续。有无痕页面、临时线路或系统睡眠时也会暂停相关下载。解锁后核对线路再继续。",Tone::Subtle);
        m.button(
            "Ⅱ",
            if c.life.paused {
                "解除计划暂停"
            } else {
                "暂停任务与下载"
            },
            format!("{} 项处理中", c.ongoing()),
            Intent::Life(Op::Pause),
        );
        if c.life.paused {
            m.explain(
                "解除暂停只允许后续计划运行。已停止的下载、模型请求或网页操作需在各自工具中处理。",
                Tone::Subtle,
            )
        }
        m.key("关闭当前窗口并停止后台保留", Intent::Life(Op::Quit))
    }
    pub fn life_action(&mut self, c: &mut Core, op: Op, w: &mut Window, cx: &mut Cx) -> Fallible {
        match op {
            Op::Pause => {
                c.pause_tasks();
                self.say(if c.life.paused {
                    "已暂停计划并请求停止任务和下载"
                } else {
                    "已允许后续计划运行，暂停的下载请单独恢复"
                });
                Ok(())
            }
            Op::Quit => {
                if !self.surfaces.form.main() || self.portal.active {
                    return Err("请从主窗口关闭".into());
                }
                if self.portal.occupied() {
                    return Err("请先收回独立工具".into());
                }
                if !self.can_leave_design() || self.confirm_notes(c, Intent::Life(op), w, cx) {
                    return Ok(());
                }
                if c.close_risk(self.id) {
                    let id = Intent::Life(op);
                    return self.show(
                        c,
                        Sheet::Confirm(Confirm::Exit),
                        id.clone(),
                        self.anchor(&id),
                        0,
                        w,
                        cx,
                    );
                }
                self.request_exit(c, w, cx)
            }
            _ => c.configure(
                self.id,
                Receipt {
                    label: "已保存后台策略",
                    ..Default::default()
                },
                move |b| {
                    match op {
                        Op::Tray(v) => b.prefs.tray = v,
                        Op::WhenLocked(v) => b.prefs.continue_downloads_on_lock = v,
                        Op::Delay(s @ (15 | 60 | 300)) => b.prefs.idle_exit_secs = s,
                        _ => return Err("请选择列出的后台空闲时长".into()),
                    }
                    Ok(())
                },
            ),
        }
    }
    pub fn session_signal(&mut self, event: Signal, w: &mut Window, cx: &mut Cx) -> Fallible {
        use Signal::*;
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        match event {
            Lock | Sleep | End => {
                self.pressed = None;
                self.keyboard = None;
                self.to_page = None;
                self.notice = None;
                self.mods = Default::default();
                self.web_focus = false;
                self.for_shell(w, cx);
            }
            Unlock | Wake => self.say("已返回。线路将重新核对，页面控制需重新授权"),
            IdleExit => {
                c.life.idle_request = false;
                if c.life.hidden(self.id)
                    && !c.life.blocked()
                    && c.ongoing() == 0
                    && c.background_ok()
                    && let Err(e) = self.request_exit(&mut c, w, cx)
                {
                    let _ = c.restore_tray(false);
                    return Err(e);
                }
            }
            Tasks | Downloads | Exit if c.life.interactive() => {
                let id = if event == Exit {
                    Intent::Life(Op::Quit)
                } else if event == Tasks {
                    Intent::Tool(Tool::Tasks)
                } else {
                    Intent::Tool(Tool::Downloads)
                };
                self.execute(&mut c, id.clone(), self.anchor(&id), 0, w, cx)?
            }
            _ => {}
        }
        cx.notify();
        Ok(())
    }
    pub fn exit_saved(
        &mut self,
        c: &mut Core,
        version: Id,
        ok: bool,
        w: &mut Window,
    ) -> Fallible<bool> {
        if !c
            .life
            .ending
            .is_some_and(|(id, v, _)| id == self.id && v == version)
        {
            return Ok(false);
        }
        c.life.ending = None;
        if !ok {
            let _ = c.restore_tray(false);
            return Err("退出前写入失败，窗口和会话已保留，可处理磁盘问题后重试".into());
        }
        if c.boxes.len() != 1 {
            let _ = c.restore_tray(false);
            return Err("窗口数量已改变，保留当前会话".into());
        }
        c.life.reset();
        self.close_ok = true;
        w.remove_window();
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority_signals() {
        assert!(Signal::Lock.fence() && Signal::Sleep.fence() && Signal::End.fence());
        assert!(!Signal::Restore.fence() && !Signal::Exit.fence() && !Signal::Unlock.fence())
    }
}
