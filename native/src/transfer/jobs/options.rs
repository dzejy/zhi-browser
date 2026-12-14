//! Explicit, identity-local download preferences and remembered locations.
use super::*;
use serde_json::Value;
use zhi_data::{
    ImportPlan,
    downloads::{Defaults, Destination, Organize},
};

struct Proposal {
    before: Defaults,
    after: Defaults,
    notes: Vec<String>,
    source: Option<Arc<ImportPlan>>,
}
#[derive(Default)]
pub(super) struct Presets {
    pub(super) saved: Option<Defaults>,
    pub(super) organize: Organize,
    proposal: Option<Proposal>,
    undo: Option<(Defaults, Defaults)>,
    destinations: Vec<Destination>,
    offset: usize,
    forget: Option<Vec<Destination>>,
}
impl Presets {
    pub(super) fn reset(&mut self) {
        self.proposal = None;
        self.destinations.clear();
        self.forget = None;
        self.offset = 0;
    }
    pub(super) fn limit(&self, text: &str) -> Fallible<u64> {
        if text.trim().is_empty() {
            return Ok(self.saved.unwrap_or_default().limit_kib * 1024);
        }
        parse_kib(text)
    }
}

fn mode(value: Organize) -> &'static str {
    match value {
        Organize::Flat => "直接保存",
        Organize::Type => "按格式分类",
        Organize::Site => "按站点分类",
    }
}
fn describe(value: Defaults) -> String {
    let speed = if value.limit_kib == 0 {
        "不限速".to_owned()
    } else {
        format!("{} KiB/s", value.limit_kib)
    };
    format!(
        "{} · {} 片 · 重试 {} 次 · {speed}",
        mode(value.organize),
        value.threads,
        value.retries
    )
}

impl Jobs {
    pub(in crate::transfer) fn load_defaults(&mut self, defaults: Defaults) {
        self.presets.saved = Some(defaults);
        self.presets.organize = defaults.organize;
        self.threads = defaults.threads;
        self.retries = defaults.retries;
    }

    pub(super) fn option_fields(&self, m: &mut Panel) {
        m.section("保存方式");
        m.chips(
            [Organize::Flat, Organize::Type, Organize::Site]
                .into_iter()
                .map(|p| {
                    (
                        mode(p).to_string(),
                        do_(A::Organize(p)),
                        self.presets.organize == p,
                    )
                })
                .collect(),
            3,
        );
        m.explain(
            "按格式或站点分类时，将在选定目录下新建或使用子目录。核对下载时会展示最终位置。",
            Tone::Subtle,
        );
        if let Some(p) = self.presets.saved {
            m.label(format!("此身份默认 · {}", describe(p)));
            m.explain(
                "单任务限速留空时采用默认值，填 0 取消本次限速。",
                Tone::Subtle,
            )
        }
        m.keys([
            ("另存为默认值", do_(A::ProposeDefaults), false),
            ("重载已保存的值", do_(A::LoadDefaults), false),
        ]);
    }

    pub(super) fn option_panel(&self, m: &mut Panel, page: P) {
        let state = &self.presets;
        match page {
            P::Defaults => {
                m.title = "核对下载偏好".into();
                let Some(p) = state.proposal.as_ref() else {
                    m.status("请重新选择下载偏好", Tone::Warn);
                    return;
                };
                m.section("原有设置");
                m.paragraph(describe(p.before));
                m.section("新设置");
                m.paragraph(describe(p.after));
                for note in &p.notes {
                    m.explain(note, Tone::Subtle)
                }
                m.explain("只影响此工作区和身份中新建的公开任务。保留正在下载的任务、全局限速与网页下载。不会打开旧目录或启用外部程序。", Tone::Warn);
                if p.after != p.before {
                    m.action("保存此身份的默认值", do_(A::SaveDefaults));
                } else {
                    m.status("与当前设置一致", Tone::Subtle);
                }
            }
            P::Folders => {
                m.title = "已记住的目录".into();
                m.label(format!("共 {} 条", state.destinations.len()));
                m.explain("仅列出在下载工具中明确记住的目录。个人规则由规则页管理。移除记忆不修改文件，不取消任务。", Tone::Subtle);
                m.key("刷新目录记忆", do_(A::Folders));
                if state.destinations.is_empty() {
                    return;
                }
                m.key("核对并移除全部", do_(A::RemoveFolder(None)));
                let page = state.offset.min((state.destinations.len() - 1) / SIZE);
                if page > 0 {
                    m.key("上一页", do_(A::FolderPage(page - 1)))
                }
                if (page + 1) * SIZE < state.destinations.len() {
                    m.key("下一页", do_(A::FolderPage(page + 1)))
                }
                for (index, v) in state
                    .destinations
                    .iter()
                    .enumerate()
                    .skip(page * SIZE)
                    .take(SIZE)
                {
                    m.section(rule_label(&v.rule));
                    m.paragraph(v.directory.display().to_string());
                    m.key("移除这条记忆", do_(A::RemoveFolder(Some(index))))
                }
            }
            P::RemoveMemory => {
                m.title = "移除目录记忆".into();
                let Some(removed) = state.forget.as_ref() else {
                    m.status("请返回重新核对", Tone::Warn);
                    return;
                };
                m.explain(format!("只移除本次选中的 {} 条目录记忆。目录和文件保留。设置已变化时停止整批移除。",removed.len()),Tone::Warn);
                for v in removed.iter().take(8) {
                    m.label(rule_label(&v.rule));
                    m.paragraph(v.directory.display().to_string());
                }
                if removed.len() > 8 {
                    m.label(format!("另有 {} 条，返回可逐页核对", removed.len() - 8))
                }
                m.action("确认移除目录记忆", do_(A::ConfirmFolders))
            }
            _ => {}
        }
    }

    pub(super) fn options_line(&self, m: &mut Panel) {
        m.section("此身份的下载偏好");
        if let Some(saved) = self.presets.saved {
            m.paragraph(describe(saved))
        }
        m.key("恢复初始选项", do_(A::ResetDefaults));
        if self.presets.undo.is_some() {
            m.key("撤销上次更改…", do_(A::UndoDefaults))
        }
        m.key("管理已记住的目录", do_(A::Folders))
    }
}

impl Shell {
    pub(in crate::transfer) fn legacy_download_options(
        &mut self,
        c: &mut Core,
        layer: &Layer,
        source: Arc<ImportPlan>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = layer.target;
        if !self.permits_target(c, t) || c.b.scope_private(owner(t)) {
            return Err("来源页面已失效".into());
        }
        let old = source.legacy().ok_or("请先核对 4.0 资料副本")?;
        self.execute(c, Intent::Tool(TOOL), layer.fallback, 2, w, cx)?;
        if !self.transfer_ui.ready(TOOL, t) {
            return Err("请在原页面重新核对".into());
        }
        let before = c.transfers.queue()?.defaults(owner(t)).map_err(detail)?;
        let (after, notes) = before.preview_legacy(old);
        self.transfer_ui.jobs.presets.proposal = Some(Proposal {
            before,
            after,
            notes,
            source: Some(source),
        });
        self.enter_transfer(TOOL, Page::Downloads(P::Defaults));
        self.for_shell(w, cx);
        Ok(())
    }

    pub(super) fn option_action(
        &mut self,
        c: &mut Core,
        t: Target,
        a: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.transfer_ui.pending.is_some() {
            return Err("请等待上一项操作完成".into());
        }
        let current = self.transfer_ui.page(TOOL);
        let scope = owner(t);
        let queue = c.transfers.queue()?.clone();
        match a {
            A::Organize(value) if current == Page::Downloads(P::New) => {
                self.transfer_ui.jobs.presets.organize = value
            }
            A::LoadDefaults if current == Page::Downloads(P::New) => {
                let saved = queue.defaults(scope).map_err(detail)?;
                self.transfer_ui.jobs.load_defaults(saved);
                self.set(field(17), "", w, cx);
                self.transfer_ui
                    .set(TOOL, Tone::Good, "已恢复保存的分片、重试、分类与限速选项");
            }
            A::ProposeDefaults | A::ResetDefaults | A::UndoDefaults => {
                let state = &self.transfer_ui.jobs;
                let before = queue.defaults(scope).map_err(detail)?;
                let after = match a {
                    A::ProposeDefaults if current == Page::Downloads(P::New) => Defaults {
                        organize: state.presets.organize,
                        threads: state.threads,
                        retries: state.retries,
                        limit_kib: state.presets.limit(&self.text(field(17), cx))? / 1024,
                    },
                    A::ResetDefaults if current == Page::Downloads(P::Settings) => {
                        Defaults::default()
                    }
                    A::UndoDefaults if current == Page::Downloads(P::Settings) => {
                        let (old, applied) = state.presets.undo.ok_or("没有可撤销的设置")?;
                        if before != applied {
                            return Err("另一窗口已更改下载偏好，请先重载".into());
                        }
                        old
                    }
                    _ => return Err("下载偏好操作已失效".into()),
                }
                .validate()
                .map_err(detail)?;
                self.transfer_ui.jobs.presets.proposal = Some(Proposal {
                    before,
                    after,
                    notes: vec![],
                    source: None,
                });
                self.enter_transfer(TOOL, Page::Downloads(P::Defaults))
            }
            A::SaveDefaults if current == Page::Downloads(P::Defaults) => {
                let p = self
                    .transfer_ui
                    .jobs
                    .presets
                    .proposal
                    .as_ref()
                    .ok_or("请重新核对下载偏好")?;
                let (before, after, plan) = (p.before, p.after, p.source.clone());
                if before == after {
                    return Err("没有变化".into());
                }
                self.transfer_work(c, TOOL, t, move |_| {
                    if let Some(plan) = plan {
                        plan.verify().map_err(detail)?;
                    }
                    queue.set_defaults(scope, before, after).map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"did":"defaults","before":before,"after":after}),
                    ))
                })?
            }
            A::Folders => self.transfer_work(c, TOOL, t, move |_| {
                let data = queue.remembered(scope).map_err(detail)?;
                Ok(Update::Transfer(json!({"did":"folders","rows":data})))
            })?,
            A::FolderPage(offset) if current == Page::Downloads(P::Folders) => {
                self.transfer_ui.jobs.presets.offset = offset;
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::RemoveFolder(which) if current == Page::Downloads(P::Folders) => {
                let items = &self.transfer_ui.jobs.presets.destinations;
                let selected = if let Some(i) = which {
                    vec![items.get(i).cloned().ok_or("请刷新目录列表")?]
                } else {
                    items.clone()
                };
                if selected.is_empty() {
                    return Err("没有待移除的目录记忆".into());
                }
                self.transfer_ui.jobs.presets.forget = Some(selected);
                self.enter_transfer(TOOL, Page::Downloads(P::RemoveMemory));
            }
            A::ConfirmFolders if current == Page::Downloads(P::RemoveMemory) => {
                let selected = self
                    .transfer_ui
                    .jobs
                    .presets
                    .forget
                    .clone()
                    .ok_or("请重新核对目录记忆")?;
                self.transfer_work(c, TOOL, t, move |_| {
                    queue.remove_remembered(scope, &selected).map_err(detail)?;
                    let rows = queue
                        .remembered(scope)
                        .map_err(|e| format!("目录记忆已移除，刷新失败 · {e}"))?;
                    Ok(Update::Transfer(
                        json!({"did":"folders","rows":rows,"removed":selected.len()}),
                    ))
                })?
            }
            _ => return Err("下载选项已失效，请返回核对".into()),
        }
        self.for_shell(w, cx);
        Ok(())
    }

    pub(super) fn option_result(&mut self, data: &Value) -> Fallible<String> {
        if data["did"] == "defaults" {
            let before: Defaults =
                serde_json::from_value(data["before"].clone()).map_err(detail)?;
            let after: Defaults = serde_json::from_value(data["after"].clone()).map_err(detail)?;
            let jobs = &mut self.transfer_ui.jobs;
            jobs.presets.proposal = None;
            jobs.presets.undo = Some((before, after));
            jobs.load_defaults(after);
            self.leave_transfer(TOOL);
            return Ok("已保存。可在限速与并发页撤销这次更改。".into());
        }
        let rows = serde_json::from_value(data["rows"].clone()).map_err(detail)?;
        self.transfer_ui.jobs.presets.destinations = rows;
        self.transfer_ui.jobs.presets.forget = None;
        self.transfer_ui.jobs.presets.offset = 0;
        if self.transfer_ui.page(TOOL) == Page::Downloads(P::RemoveMemory) {
            self.leave_transfer(TOOL);
        }
        self.enter_transfer(TOOL, Page::Downloads(P::Folders));
        self.reset_transfer_scroll(TOOL, 0.);
        Ok(data["removed"].as_u64().map_or_else(
            || "目录记忆已更新".into(),
            |n| format!("已移除 {n} 条目录记忆，文件保留"),
        ))
    }
}
