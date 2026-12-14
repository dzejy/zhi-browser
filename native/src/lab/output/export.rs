//! Explicit finished-round exports and Hermes publication. No uploader,
//! browser renderer, credentials or remote resources are involved.
use super::*;
use render::Block;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

const STALE: &str = "研究记录或复核状态已变化，请重新预览";
const TOO_LARGE: &str = "文件超过 8 MiB，请分项保存";
const NAME: Field = Field::Lab(41);

pub struct Proof {
    token: Id,
    study: Id,
    kind: FileKind,
    digest: [u8; 32],
    size: usize,
}

impl FileKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Workbook => "xlsx",
            Self::Html => "html",
            Self::Markdown => "md",
            Self::References => "json",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Workbook => "Excel",
            Self::Html => "静态 HTML",
            Self::Markdown => "Markdown",
            Self::References => "引用清单",
        }
    }
    fn filename(self, id: Id) -> String {
        let name = if self == Self::References {
            "引用清单"
        } else {
            "研究报告"
        };
        format!("{name}-{id}.{}", self.extension())
    }
}

// This is a map of approved excerpts, never a dump of Material, Study or a
// provider connection. Byte offsets use the original frozen UTF-8 source.
fn references(r: &Run) -> Fallible<String> {
    let sources = r
        .study
        .materials()
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let digest =
                (v.kind != Kind::Image).then(|| format!("{:x}", Sha256::digest(v.body.as_bytes())));
            json!({
                "number":i+1,"version":v.version.to_string(),"title":v.title,
                "url":v.url,"kind":v.kind.label(),"truncated":v.truncated,"text_sha256":digest
            })
        })
        .collect::<Vec<_>>();
    let answers = r
        .study
        .columns()
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let index = r.study.citation_index(i);
            let cites = index
                .iter()
                .enumerate()
                .map(|(j, c)| {
                    let outcome = r
                        .verdicts
                        .get(&(i, j))
                        .copied()
                        .unwrap_or(Verdict::Unverified);
                    json!({
                        "number":c.number,
                        "version":c.version.map(|v|v.to_string()),
                        "answer_line":c.conclusion_line+1,
                        "excerpt_line":c.source_line.map(|line|line+1),
                        "start":c.start,"end":c.end,"location":location(c.location),
                        "verdict":verdict(outcome)
                    })
                })
                .collect::<Vec<_>>();
            let supplied = col.event.as_ref().map(|e| &e.citations);
            json!({"answer":i+1,"state":col.state().label(),"citations":cites,
               "local_text_check":r.text_check(i).map(|v|v.label()),
               "index_limit_reached":index.len()>=512,"provider_links":supplied})
        })
        .collect::<Vec<_>>();
    let file = json!({
        "schema":"zhi.references.v1","task":r.study.id().to_string(),
        "started_unix_ms":r.started, "lines":"1-based",
        "offsets":"half-open UTF-8 bytes in frozen excerpt",
        "notice":"引文索引只表示定位结果。事实和服务提供的网址需另行核对。",
        "sources":sources,"answers":answers
    });
    serde_json::to_string_pretty(&file).map_err(err)
}

fn document(r: &Run, kind: FileKind) -> Fallible<Vec<u8>> {
    if !r.finished {
        return Err("请等待本轮结束后再导出".into());
    }
    if kind == FileKind::References {
        let text = references(r)?;
        if text.len() > 8 * 1024 * 1024 {
            return Err(TOO_LARGE.into());
        }
        return Ok(text.into_bytes());
    }
    let translations = r
        .study
        .columns()
        .iter()
        .map(|c| r.translation_pair(c))
        .collect::<Vec<_>>();
    let mut parts = vec![Block {
        heading: "本轮问题",
        meta: format!(
            "{} · 任务 {} · {} 份回答 · {} 份资料",
            r.title,
            r.study.id(),
            r.study.columns().len(),
            r.study.materials().len()
        ),
        text: r.study.question(),
    }];
    for (i, c) in r.study.columns().iter().enumerate() {
        let mut meta = format!(
            "{} · {} · {}\n{}",
            sender(c),
            c.state().label(),
            delivery(c),
            usage(c)
        );
        if let Some(message) = c.error() {
            let _ = write!(meta, "\n提示  {message}");
        }
        parts.push(Block {
            heading: "回答",
            meta,
            text: translations[i].as_deref().unwrap_or_else(|| c.text()),
        });
        let mut checks = String::new();
        if let Some(check) = r.text_check(i) {
            let _ = writeln!(checks, "本机复核  {}", check.label());
        }
        for (j, cite) in r.study.citation_index(i).iter().enumerate() {
            let status = r
                .verdicts
                .get(&(i, j))
                .copied()
                .unwrap_or(Verdict::Unverified);
            let _ = writeln!(
                checks,
                "结论第 {} 行 · 来源 [{}] · {} · {}",
                cite.conclusion_line + 1,
                cite.number,
                location(cite.location),
                verdict(status)
            );
        }
        if r.study.citation_index(i).len() >= 512 {
            checks.push_str("本列仅展示前 512 处引文，请以原回答为准。\n");
        }
        if let Some(e) = &c.event {
            for url in &e.citations {
                let _ = writeln!(checks, "服务提供的出处  {url}");
            }
        }
        if !checks.is_empty() {
            parts.push(Block {
                heading: "引文核对",
                meta: checks,
                text: "",
            });
        }
    }
    for (i, v) in r.study.materials().iter().enumerate() {
        let cut = if v.truncated { " · 已截短" } else { "" };
        let meta = format!(
            "[{}] {} · {} · 版本 {}{cut}\n{}",
            i + 1,
            v.title,
            v.kind.label(),
            v.version,
            v.url
        );
        let text = if v.kind == Kind::Image {
            "图像内容未导出。"
        } else {
            &v.body
        };
        parts.push(Block {
            heading: "本轮来源",
            meta,
            text,
        });
    }
    match kind {
        FileKind::Pdf => portable::pdf(&parts),
        FileKind::Workbook => portable::xlsx(&parts),
        FileKind::Html => render::html(&parts).map(String::into_bytes),
        FileKind::Markdown => render::markdown(&parts).map(String::into_bytes),
        FileKind::References => unreachable!(),
    }
}

// Two independent lifetimes. A source revocation drops the run. Detaching
// the owning window, locking or exiting drops the pending publication.
// Only a publication which has entered the commit step may finish.
fn submit(
    c: &mut Core,
    k: Key,
    id: Id,
    write: impl FnOnce() -> Fallible<String> + Send + 'static,
) -> Fallible {
    let s = k.scope();
    if !c.life.interactive() || c.b.scope_private(s) {
        return Err(STALE.into());
    }
    if c.lab.storage.values().any(
        |job| matches!(job,Persistence::Publish(other,study,_) if other.scope()==s && *study==id),
    ) {
        return Err("这份成果仍在写入，请等待结果".into());
    }
    let r = c.lab.run(k, id)?;
    let stamps = r.stamps.clone();
    let sites = r.origins.clone();
    let run = Arc::downgrade(&r.retained);
    let permit = Arc::new(());
    let pending = Arc::downgrade(&permit);
    let ticket = c.ticket();
    c.store.run(k.window, ticket, move |db| {
        local::recheck(db, s, &stamps, &sites)?;
        let _run = run.upgrade().ok_or(STALE)?;
        let _pending = pending.upgrade().ok_or(STALE)?;
        let message = write()?;
        Ok(Update::Lab(json!({"published":id,"destination":message})))
    })?;
    c.lab.storage.insert(
        ticket,
        Persistence::Publish(
            k,
            id,
            Publication {
                _permission: permit,
            },
        ),
    );
    c.lab.msg(k, "正在核对来源和本机保存位置", Tone::Subtle);
    Ok(())
}

pub(super) fn handoff(c: &mut Core, k: Key, id: Id, brief: Handoff) -> Fallible {
    let root = c.root.clone();
    submit(c, k, id, move || {
        let path = brief.save(&root)?;
        Ok(format!("已在本机保存两份文件 · {}", path.display()))
    })
}

impl Shell {
    fn proof(&self, id: Id, token: Id) -> Fallible<&Proof> {
        self.lab_ui
            .publishing
            .as_ref()
            .filter(|p| {
                p.token == token && p.study == id && self.lab_ui.section == Section::Publish(id)
            })
            .ok_or_else(|| STALE.into())
    }

    pub(super) fn lab_prepare_file(
        &mut self,
        c: &mut Core,
        k: Key,
        id: Id,
        kind: FileKind,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !matches!(self.lab_ui.section,Section::Answer(n,_)|Section::Publish(n) if n==id) {
            return Err("请先打开这份研究成果".into());
        }
        let contents = document(c.lab.run(k, id)?, kind)?;
        let token = c.ticket();
        self.lab_ui.publishing = Some(Proof {
            token,
            study: id,
            kind,
            digest: Sha256::digest(&contents).into(),
            size: contents.len(),
        });
        let file = c.root.join("Exports").join(kind.filename(id));
        self.set(NAME, file.to_string_lossy().into_owned(), w, cx);
        if self.lab_ui.section != Section::Publish(id) {
            self.lab_go(Section::Publish(id));
        }
        Ok(())
    }

    pub(super) fn lab_pick_file(
        &mut self,
        c: &Core,
        k: Key,
        id: Id,
        token: Id,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let kind = self.proof(id, token)?.kind;
        c.lab.run(k, id)?;
        let stamp = self.visible_layer().ok_or(STALE)?.stamp;
        let before = self.text(NAME, cx);
        let surface = w.window_handle();
        let dir = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| c.root.clone());
        let rx = cx.prompt_for_new_path(&dir, Some(&kind.filename(id)));
        cx.spawn_in(w, async move |this, cx| {
            let result = rx.await.map_err(err).and_then(|r| r.map_err(err));
            let _ = surface.update(cx, |_, w, cx| {
                this.update(cx, |s, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        if s.lab_ui.key != Some(k)
                            || s.proof(id, token).is_err()
                            || s.visible_layer()
                                .is_none_or(|l| l.stamp != stamp || l.target != k.target)
                            || s.text(NAME, cx) != before
                            || !s.shared.try_borrow().is_ok_and(|c| {
                                c.life.interactive()
                                    && !c.b.scope_private(k.scope())
                                    && c.lab.run(k, id).is_ok()
                            })
                        {
                            return;
                        }
                        match result {
                            Ok(Some(path)) => {
                                s.set(NAME, path.to_string_lossy().into_owned(), w, cx)
                            }
                            Ok(None) => return,
                            Err(_) => s.say("无法选择位置，也可以输入完整本机路径"),
                        }
                        s.ui_dirty = true;
                        cx.notify();
                    })
                })
            });
        })
        .detach();
        Ok(())
    }

    pub(super) fn lab_write_file(
        &mut self,
        c: &mut Core,
        k: Key,
        id: Id,
        token: Id,
        cx: &Cx,
    ) -> Fallible {
        let proof = self.proof(id, token)?;
        let path = PathBuf::from(self.text(NAME, cx).trim());
        let kind = proof.kind;
        if !path.is_absolute()
            || path
                .extension()
                .and_then(|v| v.to_str())
                .is_none_or(|v| !v.eq_ignore_ascii_case(kind.extension()))
        {
            return Err(format!("请输入完整的本机 .{} 文件路径", kind.extension()));
        }
        let contents = document(c.lab.run(k, id)?, kind)?;
        let digest: [u8; 32] = Sha256::digest(&contents).into();
        if proof.digest != digest || proof.size != contents.len() {
            return Err(STALE.into());
        }
        let default = c.root.join("Exports");
        submit(c, k, id, move || {
            if path.parent() == Some(default.as_path()) {
                zhi_data::check_local(&default).map_err(err)?;
                if !default.try_exists().map_err(err)? {
                    std::fs::create_dir(&default).map_err(err)?;
                }
            }
            zhi_data::write_local_new(&path, &contents).map_err(err)?;
            Ok(format!(
                "已写入并核对 {} · {}",
                kind.label(),
                path.display()
            ))
        })
    }

    pub(super) fn lab_publish_panel(&self, c: &Core, r: &Run, m: &mut Panel) {
        let id = r.study.id();
        let Some(p) = self.lab_ui.publishing.as_ref().filter(|v| v.study == id) else {
            m.status("请回到回答重新核对", Tone::Warn);
            return;
        };
        m.section("另存研究成果");
        m.chips(
            [
                FileKind::Html,
                FileKind::Markdown,
                FileKind::References,
                FileKind::Pdf,
                FileKind::Workbook,
            ]
            .into_iter()
            .map(|v| (v.label().into(), out(O::PrepareFile(id, v)), p.kind == v))
            .collect(),
            3,
        );
        let sources = r.study.materials();
        let answers = r.study.columns();
        let count = (0..answers.len())
            .map(|i| r.study.citation_index(i).len())
            .sum::<usize>();
        m.label(format!(
            "{} 份资料 · {} 份回答 · {count} 处引文 · {} 字节",
            sources.len(),
            answers.len(),
            p.size
        ));
        m.explain(match p.kind{
            FileKind::Pdf=>"按 A4 分页保存回答、核对信息和所选来源。阅读器需支持简体中文字体。",
            FileKind::Workbook=>"按研究分项生成可筛选的 Excel 表，内容只作文本，不执行公式。",
            FileKind::References=>"仅保存来源标题、版本、网址、正文摘要值、引文位置和复核标记。JSON 不含问题、回答正文或原文。",
            FileKind::Html=>"保存问题、各方回答、核对结果、来源网址与所选原文。HTML 为离线只读排版，不载入脚本或外部资源。",
            FileKind::Markdown=>"保存问题、各方回答、核对结果、来源网址与所选原文。原始内容以纯文本块写入 Markdown。",
        },Tone::Subtle);
        m.explain(
            "明文保存在本机。不会附带截图或密钥配置，不覆盖已有文件。",
            Tone::Warn,
        );
        m.input(NAME);
        m.key("选择保存位置…", out(O::PickFile(id, p.token)));
        if c.lab
            .storage
            .values()
            .any(|v| matches!(v,Persistence::Publish(_,n,_) if *n==id))
        {
            m.status("正在复核并保存…", Tone::Accent);
        } else {
            m.action("确认另存为新文件", out(O::WriteFile(id, p.token)));
        }
        if p.kind != FileKind::References {
            m.section("本次回答");
            for (i, col) in answers.iter().enumerate() {
                m.button(
                    "›",
                    short(&sender(col), 30),
                    col.state().label(),
                    cmd(A::Go(Section::Answer(id, i))),
                );
            }
        }
        if !sources.is_empty() {
            m.section("所选来源");
            for (i, v) in sources.iter().enumerate() {
                m.button(
                    &format!("[{}]", i + 1),
                    short(&v.title, 32),
                    if v.truncated {
                        "已截短"
                    } else {
                        v.kind.label()
                    },
                    cmd(A::Go(Section::Original(id, i))),
                );
            }
        }
    }
}
