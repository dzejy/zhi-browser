//! Optional, strictly aggregate diagnostics. There is no free text, URL,
//! workspace, timestamp, document identifier or account field.
use super::*;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Totals {
    actions: u64,
    clicks: u64,
    dispatch_us: u64,
    failures: u64,
    slow: u64,
    peak_private_mib: u64,
}
impl Totals {
    pub fn note(&mut self, clicked: bool, start: Instant, error: bool, mem: u64) {
        let us = start.elapsed().as_micros().min(u64::MAX as u128) as u64;
        self.actions = self.actions.saturating_add(1);
        self.clicks = self.clicks.saturating_add(clicked as u64);
        self.failures = self.failures.saturating_add(error as u64);
        self.slow = self.slow.saturating_add((us > 50_000) as u64);
        self.dispatch_us = self.dispatch_us.saturating_add(us);
        self.peak_private_mib = self.peak_private_mib.max(mem)
    }
}
pub fn license_folder(w: &Window) -> Fallible {
    let exe = std::env::current_exe().map_err(|_| "无法定位当前程序")?;
    let dir = exe.parent().ok_or("程序目录缺失")?.join("licenses");
    zhi_data::check_local(&dir).map_err(|_| "许可目录不是独立的本地目录")?;
    if !dir.is_dir() {
        return Err("当前目录缺少随包许可，请核对完整本地包".into());
    }
    #[cfg(not(feature = "qa"))]
    {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: fixed local sibling of our own program. No arguments or
        // command strings, both path and OS handle are valid for this call.
        let result = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                crate::shell::hwnd(w) as _,
                std::ptr::null(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if (result as isize) <= 32 {
            return Err("无法打开许可目录，请核对安装".into());
        }
    }
    let _ = w;
    Ok(())
}
fn report(b: &Browser, errors: usize) -> serde_json::Value {
    let totals = b.prefs.local_stats.then_some(b.totals);
    serde_json::json!({
        "product":crate::PRODUCT,"version":crate::VERSION,"platform":"Windows x64","cef":"158","gpui":"0.3.0",
        "errors_in_memory":errors,"local_aggregate":totals,
    })
}
impl Shell {
    pub fn count_action(&self, c: &mut Core, click: bool, start: Instant, result: &Fallible) {
        if !c.b.prefs.local_stats
            || self.context_tab(&c.b).is_none_or(|t| c.b.private(t.id))
            || self.finder.window
            || self.pinned_image()
        {
            return;
        }
        if c.b.tabs.iter().any(|t| c.b.private(t.id)) {
            return;
        }
        c.b.totals
            .note(click, start, result.is_err(), c.monitor.current_mib());
        c.changed()
    }
    pub fn save_report(&mut self, c: &mut Core) -> Fallible {
        if self.center.status.is_some() {
            return Err("正在保存上一份报告".into());
        }
        if self.context_tab(&c.b).is_none_or(|t| c.b.private(t.id)) {
            return Err("无痕页不导出诊断".into());
        }
        let document = report(&c.b, c.errors.len());
        let root = c.root.join("Diagnostics");
        let path = root.join(format!("zhi-{}-{}.json", now(), c.ticket()));
        let (tx, rx) = std::sync::mpsc::channel();
        c.tasks.spawn_blocking(move || {
            let save = || -> Fallible<String> {
                zhi_data::check_local(&root).map_err(|_| "无法核对本地诊断目录")?;
                std::fs::create_dir_all(&root).map_err(|_| "诊断目录无法写入")?;
                let bytes = serde_json::to_vec_pretty(&document).map_err(|_| "报告无法编码")?;
                zhi_data::write_local_new(&path, &bytes)
                    .map_err(|_| "无法写入新报告，未替换旧文件")?;
                Ok(format!("已写入  {}", path.display()))
            };
            let _ = tx.send(save());
        });
        self.center.status = Some(rx);
        self.center.diagnostic = "正在写入本机…".into();
        Ok(())
    }
    pub fn report_ready(&mut self, cx: &mut Cx) {
        if let Some(rx) = &self.center.status {
            let status = match rx.try_recv() {
                Ok(Ok(text)) | Ok(Err(text)) => text,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => "保存未完成，可重试".into(),
            };
            self.center.diagnostic = status;
            self.center.status = None;
            cx.notify()
        }
    }
    pub fn about(&self, c: &Core, l: &Layer, m: &mut Panel, view: View) {
        let b = &c.b;
        match view {
            View::Statistics => {
                let v = b.totals;
                m.toggle(
                    "仅在此电脑汇总操作",
                    b.prefs.local_stats,
                    Intent::Flip(Flag::Stats),
                );
                m.explain("默认关闭。有无痕页面时暂停。只记录浏览器界面操作的次数、同步处理耗时和已有的完整内存采样峰值。暂停后保留已有计数。",Tone::Subtle);
                if b.private(l.target.tab) {
                    m.label("无痕环境不展示个人统计");
                    return;
                }
                m.section("自上次清空以来");
                m.label(format!(
                    "操作 {}  ·  其中鼠标 {}  ·  同步失败 {}",
                    v.actions, v.clicks, v.failures
                ));
                if v.actions > 0 {
                    m.label(format!(
                        "平均处理 {:.2} ms  ·  超过 50 ms 共 {} 次",
                        v.dispatch_us as f64 / 1000. / v.actions as f64,
                        v.slow
                    ));
                }
                if v.peak_private_mib > 0 {
                    m.label(format!("进程树私有提交峰值 {} MiB", v.peak_private_mib))
                }
                m.explain("不收集网址、标题、输入、正文或身份信息。仅本机保存，无自动上传。此处时间不含网络、异步写入和绘制。",Tone::Subtle);
                m.danger("清空本机统计…", entry(Op::StatsReset))
            }
            View::Diagnostics => {
                m.section(format!("{}    {}", crate::PRODUCT, crate::VERSION));
                m.label("Windows x64   ·   CEF 158   ·   GPUI 0.3.0");
                m.explain(
                    "请配套保留安装文件和校验值，更新前先导出资料并保留相容版本。",
                    Tone::Subtle,
                );
                m.tool(Tool::Import);
                if b.private(l.target.tab) {
                    m.label("无痕环境不生成诊断报告");
                    return;
                }
                update::panel(c, m);
                m.section("本次运行");
                m.label(format!("内存中去重后的错误提示   {} 条", c.errors.len()));
                m.label(if c.skin.saving() {
                    "正在写入偏好"
                } else if c.durable < c.persist {
                    "正在等待本机资料回执"
                } else {
                    "最近提交的本机资料写入已结束"
                });
                m.tool(Tool::Performance);
                m.section("诊断报告预览");
                m.paragraph(
                    serde_json::to_string_pretty(&report(b, c.errors.len())).unwrap_or_default(),
                );
                if !self.center.diagnostic.is_empty() {
                    m.explain(&self.center.diagnostic, Tone::Subtle)
                }
                m.key("保存一份本机报告", entry(Op::Diagnostic));
                button(m, "§", "组件与许可", "", View::Licenses)
            }
            View::Licenses => {
                m.section("浏览器与界面");
                m.explain("网页由 Chromium Embedded Framework 呈现。原生界面使用 GPUI，输入组件包含经修改的上游示例。",Tone::Normal);
                m.section("本地数据与可选组件");
                m.explain("本地数据库使用 SQLite。可选网络服务采用 mihomo。外部模型和本机客户端分别遵循各自的授权与服务条款。",Tone::Normal);
                m.explain(
                    "本地构建不含公开分发授权。许可原文和依赖清单随包保留。",
                    Tone::Subtle,
                );
                m.key("打开随包许可目录", entry(Op::Licenses))
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_export_free_text() {
        let mut b = Browser::default();
        b.workspaces[0].name = "NOT-AN-ACCOUNT".into();
        b.tabs[0].url = "https://example.org/?code=secret".into();
        assert!(report(&b, 2)["local_aggregate"].is_null());
        b.prefs.local_stats = true;
        b.totals.note(true, Instant::now(), false, 123);
        let v = report(&b, 2);
        assert_eq!(v["local_aggregate"]["actions"], 1);
        let s = v.to_string();
        assert!(!s.contains("NOT-AN-ACCOUNT") && !s.contains("example.org"));
    }
}
