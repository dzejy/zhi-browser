//! Local, single-source summaries for Hermes. No MCP or network action is
//! implied by exporting a pair, and no path is accepted from an agent.
use crate::{nonce, scrub};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const IO: &str = "交接包未完整写入，请检查本地目录与可用空间";
const LOCAL: &str = "交接包仅可保存到现有本地目录，不能使用网络位置或链接";
const FIELDS: &[(&str, &str)] = &[
    ("project", "所属项目"),
    ("goal", "目标与范围"),
    ("completed", "已完成"),
    ("progress", "当前进度"),
    ("conclusion", "结论"),
    ("evidence", "证据"),
    ("uncertain", "待核实"),
    ("blockers", "阻塞与风险"),
    ("artifacts", "产物"),
    ("next_step", "下一步"),
    ("delivery", "交付状态"),
];

/// This type retains the sanitized preview only. Callers should provide
/// explicit, short summaries, not raw environment settings or transcripts.
#[derive(Clone)]
pub struct Handoff {
    report: Report,
    restricted: bool,
    overflow: bool,
}
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
struct Report {
    schema: u32,
    task_id: u64,
    updated_unix: u64,
    project: String,
    goal: String,
    completed: String,
    progress: String,
    conclusion: String,
    evidence: String,
    uncertain: String,
    blockers: String,
    artifacts: String,
    next_step: String,
    delivery: String,
}

macro_rules! setters {
    ($($field:ident),*) => {
        $(pub fn $field(mut self, value:impl AsRef<str>)->Self {
            let raw=value.as_ref();
            let text=scrub::handoff(raw);
            self.overflow |= raw.chars().count()>512 || text.chars().count()>180;
            self.report.$field=text;
            self
        })*
    }
}
impl Handoff {
    pub fn new(task_id: u64, project: impl AsRef<str>, goal: impl AsRef<str>) -> Self {
        let report = Report {
            schema: 1,
            task_id,
            updated_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            project: String::new(),
            goal: String::new(),
            completed: String::new(),
            progress: "未报告".into(),
            conclusion: String::new(),
            evidence: String::new(),
            uncertain: String::new(),
            blockers: String::new(),
            artifacts: String::new(),
            next_step: String::new(),
            delivery: "本地草稿".into(),
        };
        Self {
            report,
            restricted: false,
            overflow: false,
        }
        .project(project)
        .goal(goal)
    }
    setters!(
        project, goal, completed, progress, conclusion, evidence, uncertain, blockers, artifacts,
        next_step, delivery
    );

    /// A restricted source blocks both renditions, including copy/export.
    pub fn restricted(mut self) -> Self {
        self.restricted = true;
        self
    }

    fn valid(&self) -> Result<(), String> {
        if self.restricted {
            return Err("临时、无痕或受限资料不能交接".into());
        }
        if self.report.task_id == 0 || self.report.project.is_empty() || self.report.goal.is_empty()
        {
            return Err("交接需要任务编号、项目和目标".into());
        }
        let v = serde_json::to_value(&self.report).map_err(|_| IO)?;
        let len = FIELDS
            .iter()
            .map(|(key, _)| v[*key].as_str().unwrap_or_default().chars().count())
            .sum::<usize>();
        if self.overflow || len > 720 {
            return Err("请精简一页简报，单项至多 180 字，合计至多 720 字".into());
        }
        Ok(())
    }

    pub fn markdown(&self) -> Result<String, String> {
        self.valid()?;
        let v = serde_json::to_value(&self.report).map_err(|_| IO)?;
        let mut out = format!(
            "# 项目交接 · {}\n\n更新于 {}（Unix 秒）\n\n",
            self.report.task_id, self.report.updated_unix
        );
        for (field, label) in FIELDS {
            let text = v[*field].as_str().unwrap_or_default();
            // A report is a text record. Even an untrusted title cannot
            // embed an active image/link, HTML element or control directive.
            let cleaned = text.replace('`', "｀");
            let body = if text.is_empty() {
                "未提供"
            } else {
                &cleaned
            };
            out.push_str(&format!("- **{label}**  `{body}`\n"));
        }
        Ok(out)
    }

    pub fn json(&self) -> Result<String, String> {
        self.valid()?;
        let mut text = serde_json::to_string_pretty(&self.report).map_err(|_| IO)?;
        text.push('\n');
        Ok(text)
    }

    /// Atomically publish a fresh directory, never overwriting an old brief.
    /// The parent is selected in the host's own UI, not supplied by a model.
    pub fn save(&self, parent: &Path) -> Result<PathBuf, String> {
        let md = self.markdown()?;
        let json = self.json()?;
        let _parents = local_directory(parent)?;
        let suffix = nonce()?;
        let temp = parent.join(format!(".zhi-brief-{suffix:032x}.tmp"));
        let target = parent.join(format!("Hermes-{}-{suffix:032x}", self.report.task_id));
        fs::create_dir(&temp).map_err(|e| format!("{IO} · {e}"))?;
        write_pair(&temp, &target, &md, &json)?;
        Ok(target)
    }
}

/// Keep the checked temporary directory in place and both files open until
/// their exact content has been read back. Never remove an existing file if
/// a concurrent writer already occupied one of the two names.
fn write_pair(temp: &Path, target: &Path, md: &str, json: &str) -> Result<(), String> {
    #[cfg(windows)]
    let dir = crate::packages::hold_directory(temp, true).map_err(|_| LOCAL)?;
    #[cfg(windows)]
    let mut proof = Vec::with_capacity(2);
    let mut files = Vec::<File>::new();
    let result = (|| -> std::io::Result<()> {
        for (name, data) in [("HERMES.md", md), ("HERMES.json", json)] {
            let mut options = File::options();
            options.create_new(true).write(true).read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::{
                    Foundation::{GENERIC_READ, GENERIC_WRITE},
                    Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT},
                };
                options
                    .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            files.push(options.open(temp.join(name))?);
            let file = files.last_mut().ok_or_else(|| std::io::Error::other(IO))?;
            file.write_all(data.as_bytes())?;
            file.sync_all()?;
            file.rewind()?;
            let mut bytes = Vec::new();
            file.take(data.len() as u64 + 1).read_to_end(&mut bytes)?;
            if bytes != data.as_bytes() {
                return Err(std::io::Error::other(IO));
            }
            #[cfg(windows)]
            proof.push((name, data, identity(file)?));
        }
        let items = fs::read_dir(temp)?
            .take(3)
            .collect::<std::io::Result<Vec<_>>>()?;
        if items.len() != 2 {
            return Err(std::io::Error::other(IO));
        }
        Ok(())
    })();
    if let Err(e) = result {
        #[cfg(windows)]
        {
            for f in files {
                let _ = crate::packages::delete_handle(&f);
            }
            let _ = crate::packages::delete_handle(&dir);
        }
        return Err(format!("{IO} · {e}"));
    }
    drop(files);
    #[cfg(windows)]
    return publish_pair(temp, target, &proof, || {
        crate::packages::publish_file(&dir, target)
    })
    .map_err(|e| format!("{IO} · {e}"));
    #[cfg(not(windows))]
    fs::rename(temp, target).map_err(|e| format!("{IO} · {e}"))
}

#[cfg(windows)]
type FileId = (u32, u32, u32);
#[cfg(windows)]
fn identity(file: &File) -> std::io::Result<FileId> {
    let data = crate::packages::regular_file(file)?;
    Ok((
        data.dwVolumeSerialNumber,
        data.nFileIndexHigh,
        data.nFileIndexLow,
    ))
}
#[cfg(windows)]
fn publish_pair(
    temp: &Path,
    target: &Path,
    proof: &[(&str, &str, FileId)],
    mut rename: impl FnMut() -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
    let verify = |path: &Path| -> std::io::Result<()> {
        let items = fs::read_dir(path)?
            .take(3)
            .collect::<std::io::Result<Vec<_>>>()?;
        if items.len() != 2 || proof.len() != 2 {
            return Err(std::io::Error::other("交接包文件列表已变化"));
        }
        for &(name, data, id) in proof {
            let file = File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path.join(name))?;
            if identity(&file)? != id {
                return Err(std::io::Error::other("交接包文件已被替换"));
            }
            let mut bytes = Vec::new();
            file.take(data.len() as u64 + 1).read_to_end(&mut bytes)?;
            if bytes != data.as_bytes() {
                return Err(std::io::Error::other("交接包内容已变化"));
            }
        }
        Ok(())
    };
    // Windows requires the child handles closed to rename a directory.
    // A concurrent reader may briefly block that operation. Pin the parent
    // and staging directory throughout, never rename after success, and
    // never recreate, replace or remove an entry on a retry.
    let mut published = false;
    for attempt in 0..=7 {
        let result = (|| {
            if !published {
                if attempt != 0 {
                    verify(temp)?;
                }
                rename()?;
                published = true;
            }
            verify(target)
        })();
        match result {
            Err(e) if attempt < 7 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(std::time::Duration::from_millis(5 << attempt));
            }
            other => return other,
        }
    }
    unreachable!()
}

fn local_directory(parent: &Path) -> Result<Vec<File>, String> {
    use std::path::Component;
    if !parent.is_absolute()
        || parent
            .components()
            .any(|p| matches!(p, Component::ParentDir))
    {
        return Err(LOCAL.into());
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(Component::Prefix(part)) = parent.components().next() else {
            return Err(LOCAL.into());
        };
        let drive = match part.kind() {
            Prefix::Disk(c) | Prefix::VerbatimDisk(c) => c,
            _ => return Err(LOCAL.into()),
        };
        let root = [u16::from(drive), 58, 92, 0];
        // DRIVE_REMOVABLE / FIXED / RAMDISK. Exclude mapped network drives.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
            return Err(LOCAL.into());
        }
        let mut path = PathBuf::new();
        let mut parents = Vec::new();
        for part in parent.components() {
            path.push(part);
            if !matches!(part, Component::Normal(_)) {
                continue;
            }
            if part.as_os_str().to_string_lossy().contains(':') {
                return Err(LOCAL.into());
            }
            parents.push(crate::packages::pin_directory(&path).map_err(|_| LOCAL)?);
        }
        Ok(parents)
    }
    #[cfg(not(windows))]
    if parent
        .ancestors()
        .any(|p| fs::symlink_metadata(p).map_or(true, |m| !m.is_dir() || m.is_symlink()))
    {
        Err(LOCAL.into())
    } else {
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixture() -> Handoff {
        Handoff::new(42, "雪山资料库", "比较两版发布说明")
            .completed("读完三份材料，保存两项出处")
            .progress("等待来源复核")
            .conclusion("资料一与资料二的版本号相同")
            .evidence("https://news.example.org/private/path?access_token=leakA#secret")
            .uncertain("另一页未能访问")
            .blockers("令牌=leakB Authorization: Bearer leakC")
            .artifacts(r"摘要文件位于C:\Users\real\私密资料.md")
            .next_step("确认版本，不发布")
            .delivery("未对外发送")
    }
    #[test]
    fn one_report_two_formats() {
        let h = fixture();
        let m = h.markdown().unwrap();
        let j = h.json().unwrap();
        let v: Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v["task_id"], 42);
        assert_eq!(v["evidence"], "https://news.example.org");
        assert!(m.contains("42"));
        for (field, _) in FIELDS {
            assert!(m.contains(v[*field].as_str().unwrap()));
        }
        for secret in ["leak", "Users", "私密资料", "?access_token", "private/path"] {
            assert!(!m.contains(secret) && !j.contains(secret), "{secret}");
        }
        let temp = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("zhi-brief-test-{:032x}", nonce().unwrap()));
        fs::create_dir(&temp).unwrap();
        let dir = h.save(&temp).unwrap();
        let next = h.save(&temp).unwrap();
        assert_ne!(dir, next);
        for path in [dir, next] {
            assert_eq!(fs::read_to_string(path.join("HERMES.md")).unwrap(), m);
            assert_eq!(fs::read_to_string(path.join("HERMES.json")).unwrap(), j);
            fs::remove_file(path.join("HERMES.md")).unwrap();
            fs::remove_file(path.join("HERMES.json")).unwrap();
            fs::remove_dir(path).unwrap();
        }
        fs::remove_dir(temp).unwrap();
    }
    #[test]
    fn short_private_local_only() {
        let h = fixture().restricted();
        assert!(
            h.markdown().is_err() && h.json().is_err() && h.save(&std::env::temp_dir()).is_err()
        );
        assert!(fixture().save(Path::new(r"\\server\share")).is_err());
        assert!(fixture().progress("字".repeat(181)).json().is_err());
        let local = fixture()
            .evidence("https://127.0.0.1/path http://intranet.corp")
            .json()
            .unwrap();
        assert!(!local.contains("127.0.0.1") && !local.contains("corp"));
    }
    #[test]
    #[cfg(windows)]
    fn retry_checks_both_owned_files_and_never_overwrites_changes() {
        let base = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("zhi-brief-retry-{:032x}", nonce().unwrap()));
        fs::create_dir(&base).unwrap();
        for changed in [true, false] {
            let pending = base.join("pending");
            let published = base.join("published");
            fs::create_dir(&pending).unwrap();
            let mut proof = Vec::new();
            for (name, body) in [("HERMES.md", "brief"), ("HERMES.json", "{}")] {
                let file = pending.join(name);
                fs::write(&file, body).unwrap();
                proof.push((name, body, identity(&File::open(file).unwrap()).unwrap()));
            }
            let dir = crate::packages::hold_directory(&pending, true).unwrap();
            let mut attempts = 0;
            let result = publish_pair(&pending, &published, &proof, || {
                attempts += 1;
                if attempts == 1 {
                    if changed {
                        fs::write(pending.join("HERMES.json"), "newer")?;
                    }
                    return Err(std::io::Error::from_raw_os_error(32));
                }
                crate::packages::publish_file(&dir, &published)
            });
            drop(dir);
            let path = if changed {
                assert!(result.is_err() && attempts == 1 && !published.exists());
                assert_eq!(
                    fs::read_to_string(pending.join("HERMES.json")).unwrap(),
                    "newer"
                );
                pending
            } else {
                result.unwrap();
                assert!(attempts >= 2 && !pending.exists());
                published
            };
            fs::remove_file(path.join("HERMES.md")).unwrap();
            fs::remove_file(path.join("HERMES.json")).unwrap();
            fs::remove_dir(path).unwrap();
        }
        fs::remove_dir(base).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn pair_preserves_foreign_entries_and_holds_parent() {
        let base = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("zhi-brief-directory-{:032x}", nonce().unwrap()));
        fs::create_dir(&base).unwrap();
        let held = local_directory(&base).unwrap();
        let old = base.with_extension("swapped");
        assert!(fs::rename(&base, &old).is_err());
        let temp = base.join("pending");
        let target = base.join("published");
        fs::create_dir(&temp).unwrap();
        let original = temp.join("HERMES.json");
        fs::write(&original, "保留原件").unwrap();
        assert!(write_pair(&temp, &target, "a", "b").is_err());
        assert!(!target.exists());
        assert!(!temp.join("HERMES.md").exists());
        assert_eq!(fs::read_to_string(&original).unwrap(), "保留原件");
        fs::remove_file(original).unwrap();
        fs::remove_dir(temp).unwrap();
        drop(held);
        fs::remove_dir(base).unwrap();
    }
}
