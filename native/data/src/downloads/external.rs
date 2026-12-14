//! Explicit, user-selected handoff. Detection never runs a program. Arguments
//! are separate OS fields, not a shell string. A started process is not proof
//! that a download completed or that an external application honoured a route.
use super::{Error, Path, PathBuf, Queue, Request, Result, Route, Scope, files};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Downloader {
    Idm,
    Fdm,
    Ndm,
    Custom,
}
impl Downloader {
    pub fn detect(self) -> Vec<PathBuf> {
        let (roots, relative): (&[&str], &str) = match self {
            Self::Idm => (
                &["ProgramFiles(x86)", "ProgramFiles"],
                r"Internet Download Manager\IDMan.exe",
            ),
            Self::Fdm => (
                &["ProgramFiles", "ProgramFiles(x86)"],
                r"FreeDownloadManager.ORG\Free Download Manager\fdm.exe",
            ),
            Self::Ndm => (&["LOCALAPPDATA"], r"Programs\NeatDM\NeatDM.exe"),
            Self::Custom => return Vec::new(),
        };
        roots
            .iter()
            .filter_map(std::env::var_os)
            .map(|root| Path::new(&root).join(relative))
            .filter(|file| executable(self, file).is_ok())
            .collect()
    }
}

fn executable(kind: Downloader, path: &Path) -> Result<String> {
    files::directory(path.parent().ok_or(Error::Denied)?)?;
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or(Error::Denied)?;
    let allowed = match kind {
        Downloader::Idm => name.eq_ignore_ascii_case("IDMan.exe"),
        Downloader::Fdm => name.eq_ignore_ascii_case("fdm.exe"),
        Downloader::Ndm => name.eq_ignore_ascii_case("NeatDM.exe"),
        Downloader::Custom => name.to_ascii_lowercase().ends_with(".exe"),
    };
    if !allowed {
        return Err(Error::Invalid("请选择对应下载器的 .exe 程序"));
    }
    files::check_name(name)?;
    let mut file = crate::local_path::read_handle(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 256 * 1024 * 1024 {
        return Err(Error::Invalid("外部下载程序无效"));
    }
    let mut magic = [0; 2];
    file.read_exact(&mut magic)?;
    if &magic != b"MZ" {
        return Err(Error::Invalid("不是 Windows 可执行程序"));
    }
    let mut digest = Sha256::new();
    digest.update(magic);
    let mut buf = vec![0; 128 * 1024];
    let mut total = 2;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > meta.len() {
            return Err(Error::Changed);
        }
        digest.update(&buf[..n]);
    }
    if total != meta.len() || meta.modified().ok() != file.metadata()?.modified().ok() {
        return Err(Error::Changed);
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub struct ExternalPreview {
    kind: Downloader,
    file: PathBuf,
    sha256: String,
    args: Vec<String>,
    request: Request,
    revision: u64,
}
impl ExternalPreview {
    pub fn file(&self) -> &Path {
        &self.file
    }
    pub fn arguments(&self) -> &[String] {
        &self.args
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn scope(&self) -> Scope {
        self.request.scope
    }
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Handoff {
    pub pid: u32,
    pub downloader: Downloader,
    pub exit_code: Option<i32>,
    pub handed_off: bool,
}
/// Session-only receipt. Never include the command line or full URL.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Dispatch {
    pub ticket: u64,
    pub host: String,
    pub name: String,
    pub pid: u32,
    pub downloader: Downloader,
    pub exit_code: Option<i32>,
    pub created_ms: i64,
}

impl Queue {
    pub fn external_preview(
        &self,
        kind: Downloader,
        file: impl AsRef<Path>,
        request: Request,
    ) -> Result<ExternalPreview> {
        request.validate()?;
        let bound = self.binding(&request)?;
        if request.strict || bound.route != Route::Direct {
            return Err(Error::Denied);
        }
        let file = file.as_ref().to_path_buf();
        let sha256 = executable(kind, &file)?;
        let args = match kind {
            Downloader::Idm => vec![
                "/d".into(),
                request.url.clone(),
                "/n".into(),
                "/f".into(),
                request.name.clone(),
            ],
            _ => vec![request.url.clone()],
        };
        Ok(ExternalPreview {
            kind,
            file,
            sha256,
            args,
            request,
            revision: bound.revision,
        })
    }
    pub fn handoff(&self, preview: ExternalPreview, approved: bool) -> Result<Handoff> {
        if !approved {
            return Err(Error::Denied);
        }
        let parent = crate::local_path::pin_parent(&preview.file)?;
        let pinned = crate::local_path::read_shared(&preview.file, true)?;
        if executable(preview.kind, &preview.file)? != preview.sha256 {
            return Err(Error::Changed);
        }
        let mut command = Command::new(&preview.file);
        command
            .args(&preview.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .current_dir(preview.file.parent().ok_or(Error::Denied)?)
            .env_clear();
        for name in [
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "LOCALAPPDATA",
            "APPDATA",
            "USERPROFILE",
            "ProgramData",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = self.with_binding(&preview.request, true, |bound| {
            if bound.revision != preview.revision || bound.route != Route::Direct {
                return Err(Error::Changed);
            }
            Ok(command.spawn()?)
        })?;
        drop((pinned, parent));
        let pid = child.id();
        let since = Instant::now();
        let mut exit = None;
        while since.elapsed() < Duration::from_millis(200) {
            if let Ok(Some(code)) = child.try_wait() {
                exit = Some(code);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if exit.is_some_and(|code| !code.success()) {
            self.forget_handoff(preview.request.scope, &preview.request.url)?;
        }
        #[cfg(not(windows))]
        if exit.is_none() {
            let _ = thread::Builder::new()
                .name("zhi-handoff-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
        let receipt = Handoff {
            pid,
            downloader: preview.kind,
            exit_code: exit.and_then(|code| code.code()),
            handed_off: exit.is_none_or(|code| code.success()),
        };
        if receipt.handed_off {
            self.add_dispatch(&preview.request, &receipt)?;
        }
        Ok(receipt)
    }
}
