//! Explicit registration and one-shot native fills. No browser field scraping,
//! plaintext export, web-accessible password API or plaintext clipboard path.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

// The CEF bridge checks for this QA-only export before it will accept any
// loopback HTTP fixture. A launch argument cannot enable it in a normal app.
#[cfg(feature = "qa")]
#[unsafe(no_mangle)]
pub extern "C" fn zhi_qa_synthetic_login() {}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    pub id: Id,
    pub origin: String,
    pub label: String,
    pub sealed: String,
}

impl Sites {
    pub(super) fn vault_entries(&self, env: Id) -> impl Iterator<Item = &Entry> + Clone {
        // The worker commits a copy. Hide a confirmed removal in every window
        // immediately, keeping the committed book intact in case the write fails.
        let removed = self.saving.as_ref().and_then(|save| match save.after {
            Saved::RemoveAccount(id) if save.env == env => Some(id),
            _ => None,
        });
        self.book
            .policy(env)
            .into_iter()
            .flat_map(|policy| &policy.credentials)
            .filter(move |entry| Some(entry.id) != removed)
    }
}

pub(super) fn secure(origin: &str) -> bool {
    rules::origin(origin).as_deref() == Some(origin)
        && (origin.starts_with("https://")
            || cfg!(feature = "qa") && origin.starts_with("http://127.0.0.1:"))
}
impl Entry {
    pub(super) fn valid(&self) -> bool {
        secure(&self.origin)
            && self.label.chars().count() <= 48
            && !self.label.is_empty()
            && self.sealed.len() <= 32 * 1024
            && STANDARD.decode(&self.sealed).is_ok_and(|v| !v.is_empty())
    }
}
pub(super) fn seal(env: Id, origin: &str, username: &str, password: &str) -> Fallible<String> {
    if !secure(origin) {
        return Err("密码只用于可信的 HTTPS 来源".into());
    }
    if username.is_empty()
        || password.is_empty()
        || username.len() > 512
        || password.len() > 2048
        || username
            .chars()
            .chain(password.chars())
            .any(char::is_control)
    {
        return Err("请输入账号和密码，请勿使用换行或控制字符".into());
    }
    let mut bytes = serde_json::to_vec(&(username, password)).map_err(|_| "无法封装凭据")?;
    let scope = format!("zhi.vault/1/{env}/{origin}");
    let sealed = store::protect_scoped(&bytes, &scope, true);
    store::wipe(&mut bytes);
    Ok(STANDARD.encode(sealed?))
}

impl Shell {
    pub(super) fn clear_vault_input(&mut self, w: &mut Window, cx: &mut Cx) {
        for i in 10..=12 {
            if self.edits.contains_key(&Field::Site(i)) {
                self.set(Field::Site(i), "", w, cx)
            }
        }
    }
    pub(super) fn vault_panel(
        &self,
        c: &Core,
        t: Target,
        frame: &Frame,
        m: &mut Panel,
        lumen: bool,
    ) {
        let go = |task| intent(t, Tool::Passwords, task);
        let Some(tab) = c.b.resolve(t).ok() else {
            return;
        };
        if tab.act.controlled {
            m.status("请先取回页面控制", Tone::Warn);
            return;
        }
        if let View::Accounts(page) = frame.view {
            self.privacy_accounts(c, t, m, page, lumen, Tool::Passwords);
            return;
        }
        let manage = |m: &mut Panel| {
            let action = go(Task::Go(View::Accounts(0)));
            if lumen {
                m.button("▤", "管理本环境的登记", "网站和名称", action)
            } else {
                m.section("站点管理");
                m.key("查看或移除本环境的登记", action)
            }
        };
        let Some(origin) = frame.origin.as_deref().filter(|origin| secure(origin)) else {
            m.explain(
                "登记、更新或填写时，请从可信的 HTTPS 登录页打开。账号仅与本环境和原网站匹配。",
                Tone::Subtle,
            );
            manage(m);
            m.tool(Tool::Privacy);
            return;
        };
        if let View::Vault(update) = frame.view {
            m.section(if update.is_some() {
                "重新登记账号和密码"
            } else {
                "为本站登记"
            });
            m.explain(
                "名称仅用于辨认。账号和密码由 Windows 保护，不读取网页输入。",
                Tone::Subtle,
            );
            m.input(Field::Site(10));
            m.input(Field::Site(11));
            m.input(Field::Site(12));
            m.action("核对保存范围", go(Task::Seal));
            return;
        }
        let entries = c
            .sites
            .vault_entries(t.environment)
            .filter(|p| p.origin == origin)
            .collect::<Vec<_>>();
        if lumen {
            m.status(format!("{} 个本站账号", entries.len()), Tone::Accent)
        } else {
            m.section("本机密码库");
            m.label(format!("本站 {} 项  ·  仅当前 Windows 用户", entries.len()))
        }
        m.button("＋", "登记账号", "仅本站", go(Task::Go(View::Vault(None))));
        if entries.is_empty() {
            m.explain(
                "保存后可在本站点选填写，不自动提交，也不跨环境匹配。",
                Tone::Subtle,
            );
        }
        for entry in entries {
            let id = entry.id;
            m.line();
            m.button("◈", &entry.label, "填写", go(Task::Ask(Critical::Fill(id))));
            m.keys([
                ("更新", go(Task::Go(View::Vault(Some(id)))), false),
                ("移除", go(Task::Ask(Critical::DeleteAccount(id))), false),
            ]);
        }
        m.line();
        manage(m);
        m.explain("仅填写当前主页内可见、未遮挡的普通登录表单。脚本、跨站表单、已填密码或多个密码框会阻止操作。",Tone::Subtle);
        m.tool(Tool::Privacy)
    }
    pub(super) fn stage_secret(
        &mut self,
        c: &mut Core,
        t: Target,
        f: &mut Frame,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        normal(c, t.environment)?;
        let View::Vault(update) = f.view else {
            return Err("请先打开登记页".into());
        };
        let origin = web_origin(c, t)?;
        let label = rules::clean(&self.text(Field::Site(10), cx), 48);
        if label.is_empty() {
            return Err("请给账号起个可区分的名称".into());
        }
        let mut name = self.text(Field::Site(11), cx).into_bytes();
        let mut secret = self.text(Field::Site(12), cx).into_bytes();
        let result = seal(
            t.environment,
            &origin,
            std::str::from_utf8(&name).unwrap_or(""),
            std::str::from_utf8(&secret).unwrap_or(""),
        );
        store::wipe(&mut name);
        store::wipe(&mut secret);
        self.clear_vault_input(w, cx);
        f.credential = Some(Entry {
            id: update.unwrap_or(0),
            origin,
            label,
            sealed: result?,
        });
        f.proposal = Some((c.ticket(), c.sites.book.revision, Critical::SaveAccount));
        Ok(())
    }
    pub(super) fn confirm_vault(
        &mut self,
        c: &mut Core,
        t: Target,
        f: &mut Frame,
        decision: Critical,
    ) -> Fallible {
        normal(c, t.environment)?;
        let origin = web_origin(c, t)?;
        if !secure(&origin) || c.b.resolve(t)?.act.controlled {
            return Err("请核对原页面并先取回控制".into());
        }
        let env = t.environment;
        match decision {
            Critical::SaveAccount => {
                let mut record = f
                    .credential
                    .take()
                    .filter(|p| p.origin == origin && p.valid())
                    .ok_or("本次登记已过期，请重新输入")?;
                c.save_sites(
                    self.id,
                    env,
                    Saved::Plain,
                    "已加密保存在本机",
                    move |b| {
                        if record.id == 0 {
                            b.seq = b.seq.checked_add(1).ok_or("账号编号异常")?;
                            record.id = b.seq;
                            b.policy_mut(env).credentials.push(record);
                        } else {
                            let old = b
                                .policy_mut(env)
                                .credentials
                                .iter_mut()
                                .find(|p| p.origin == origin && p.id == record.id)
                                .ok_or("原账号已移除")?;
                            *old = record;
                        }
                        Ok(())
                    },
                )?;
                f.view = View::Main;
            }
            Critical::DeleteAccount(id) => {
                c.save_sites(
                    self.id,
                    env,
                    Saved::RemoveAccount(id),
                    "已从本机密码库移除",
                    |b| {
                        let records = &mut b.policy_mut(env).credentials;
                        let i = records
                            .iter()
                            .position(|v| v.id == id && v.origin == origin)
                            .ok_or("账号已移除")?;
                        records.remove(i);
                        Ok(())
                    },
                )?;
            }
            Critical::Fill(id) => {
                if !c.site_visible(t.tab) || c.b.resolve(t)?.act.loading {
                    return Err("请回到原登录页面".into());
                }
                if c.sites.saving.is_some() {
                    return Err("请等待上次变更完成后重试".into());
                }
                let record = c
                    .sites
                    .vault_entries(env)
                    .find(|v| v.id == id && v.origin == origin)
                    .ok_or("本次填写授权已过期")?;
                let sealed = record.sealed.clone();
                c.site_command(self.id, t, ResultKind::Fill, |request| {
                    Command::Credential {
                        tab: t.tab,
                        env,
                        doc: t.document,
                        request,
                        origin,
                        sealed,
                    }
                })?;
            }
            _ => return Err("不支持此密码操作".into()),
        }
        Ok(())
    }
}
