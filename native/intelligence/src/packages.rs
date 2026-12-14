//! Optional, opt-in GGUF components. No process launch, executable download,
//! automatic transfer, page data, system proxy fallback or model inference.
//! The only Internet sources are three size- and digest-pinned Qwen files.
//! An optional local import is a separate write to an approved Ollama API.
use crate::{Connection, Protocol, Route, Target, research::client};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Seek, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};
use tokio::sync::oneshot;
use url::Url;
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::*,
    System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
};
type Result<T> = std::result::Result<T, String>;
const DIR_ERROR: &str = "本机模型目录无效或包含目录链接，保留原文件";
const CHANGED: &str = "模型文件已变化或正在被使用，请重新核对";
const STOPPED: &str = "已停止，保留未完成的本机文件";
const CHECKSUM: &str = "文件大小或 SHA-256 不符，不作为模型使用";
const LIMIT: usize = 1024 * 1024;
const DISK_RESERVE: u64 = 256 * 1024 * 1024;
// Leave room for normal browsing. Pace reads from the response itself,
// not just the progress counter. Never bank idle time for a later burst.
pub const MAX_MIB_PER_SECOND: u64 = 2;
const SPEED: u64 = MAX_MIB_PER_SECOND * 1024 * 1024;
const BURST: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Package {
    Light,
    Standard,
    Large,
}
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub name: &'static str,
    pub file: &'static str,
    pub repository: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}
impl Spec {
    pub fn origin(self) -> String {
        format!("https://modelscope.cn/models/Qwen/{}", self.repository)
    }
    fn url(self) -> String {
        format!(
            "https://modelscope.cn/api/v1/models/Qwen/{}/repo?Revision=master&FilePath={}",
            self.repository, self.file
        )
    }
}
impl Package {
    pub const ALL: [Self; 3] = [Self::Light, Self::Standard, Self::Large];
    pub fn spec(self) -> Spec {
        match self {
            Self::Light => Spec {
                name: "轻量 · Qwen2.5 0.5B",
                repository: "Qwen2.5-0.5B-Instruct-GGUF",
                file: "qwen2.5-0.5b-instruct-q4_k_m.gguf",
                bytes: 491_400_032,
                sha256: "74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db",
            },
            Self::Standard => Spec {
                name: "标准 · Qwen2.5 1.5B",
                repository: "Qwen2.5-1.5B-Instruct-GGUF",
                file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
                bytes: 1_117_320_736,
                sha256: "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e",
            },
            Self::Large => Spec {
                name: "高性能 · Qwen3 4B",
                repository: "Qwen3-4B-GGUF",
                file: "Qwen3-4B-Q4_K_M.gguf",
                bytes: 2_497_280_256,
                sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
            },
        }
    }
    pub fn ollama_name(self) -> String {
        format!("zhi-qwen-{}:q4km", &self.spec().sha256[..16])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    package: Package,
    pub bytes: u64,
    pub partial: bool,
    volume: u32,
    inode: u64,
    modified: u64,
}
impl FileStamp {
    fn from(file: &File, package: Package, partial: bool) -> Result<Self> {
        let data = regular_file(file).map_err(|_| CHANGED)?;
        let pair = |hi: u32, lo: u32| (u64::from(hi) << 32) | u64::from(lo);
        Ok(Self {
            package,
            partial,
            bytes: pair(data.nFileSizeHigh, data.nFileSizeLow),
            volume: data.dwVolumeSerialNumber,
            inode: pair(data.nFileIndexHigh, data.nFileIndexLow),
            modified: pair(
                data.ftLastWriteTime.dwHighDateTime,
                data.ftLastWriteTime.dwLowDateTime,
            ),
        })
    }
}
pub(crate) fn regular_file(file: &File) -> std::io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut data = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed file and stack output both outlive this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut data) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if data.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
        || data.nNumberOfLinks != 1
    {
        return Err(std::io::Error::other("文件已被替换或含链接"));
    }
    Ok(data)
}
#[derive(Clone, Debug)]
pub struct Device {
    pub available: Option<u64>,
    pub physical: Option<u64>,
    pub disk: Option<u64>,
    pub architecture: &'static str,
    pub threads: usize,
    pub avx2: bool,
}
#[derive(Clone, Debug)]
pub struct Shelf {
    pub directory: PathBuf,
    pub device: Device,
    files: [Option<FileStamp>; 3],
}
impl Shelf {
    pub fn stamp(&self, p: Package) -> Option<FileStamp> {
        self.files[p as usize]
    }
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn device(profile: &Path) -> Device {
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    let mut free = 0u64;
    // SAFETY: memory and disk outputs have the documented sizes. The input
    // directory was checked to be on a local, non-redirected drive.
    let memory = unsafe { GlobalMemoryStatusEx(&mut mem) } != 0;
    let disk = unsafe {
        GetDiskFreeSpaceExW(
            wide(profile).as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0;
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let avx2 = std::is_x86_feature_detected!("avx2");
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let avx2 = false;
    Device {
        architecture: std::env::consts::ARCH,
        available: memory.then_some(mem.ullAvailPhys),
        physical: memory.then_some(mem.ullTotalPhys),
        disk: disk.then_some(free),
        avx2,
        threads: thread::available_parallelism().map_or(1, |v| v.get()),
    }
}
fn directory(path: &Path, create: bool) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(v) if v.is_dir() && v.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if !create {
                return Ok(false);
            }
            fs::create_dir(path).map_err(|_| DIR_ERROR)?;
            directory(path, false)
        }
        _ => Err(DIR_ERROR.into()),
    }
}
fn location(profile: &Path, t: Target, create: bool) -> Result<(PathBuf, bool)> {
    let Some(Component::Prefix(root)) = profile.components().next() else {
        return Err(DIR_ERROR.into());
    };
    let letter = match root.kind() {
        Prefix::Disk(v) | Prefix::VerbatimDisk(v) => v,
        _ => return Err(DIR_ERROR.into()),
    };
    let drive = [letter as u16, 58, 92, 0];
    // SAFETY: null-terminated local drive root. UNC and mapped drives fail.
    if !profile.is_absolute()
        || profile.as_os_str().encode_wide().any(|v| v == 0)
        || unsafe { GetDriveTypeW(drive.as_ptr()) } != 3
        || t.workspace == 0
        || t.environment == 0
    {
        return Err(DIR_ERROR.into());
    }
    let mut cursor = PathBuf::new();
    for part in profile.components() {
        if matches!(part, Component::ParentDir | Component::CurDir) {
            return Err(DIR_ERROR.into());
        }
        cursor.push(part);
        if let Component::Normal(name) = part
            && (name.to_string_lossy().contains(':') || !directory(&cursor, false)?)
        {
            return Err(DIR_ERROR.into());
        }
    }
    let base = profile.join("Models");
    let folder = base.join(format!("w{}-e{}", t.workspace, t.environment));
    let exists = directory(&base, create)? && directory(&folder, create)?;
    if create && !exists {
        return Err(DIR_ERROR.into());
    }
    Ok((folder, exists))
}
fn path(folder: &Path, p: Package, partial: bool) -> PathBuf {
    if partial {
        folder.join(format!("{}.zhi-part", p.spec().file))
    } else {
        folder.join(p.spec().file)
    }
}
fn options() -> OpenOptions {
    let mut op = OpenOptions::new();
    op.read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    op
}
pub(crate) fn pin_directory(path: &Path) -> Result<File> {
    hold_directory(path, false)
}
pub(crate) fn hold_directory(path: &Path, rename: bool) -> Result<File> {
    // Keep this exact directory in place during a write, including across
    // network waits. The handle denies rename and replacement until dropped.
    let d = options()
        // FILE_READ_ATTRIBUTES alone is a metadata-only open. Windows
        // exempts it from delete-sharing checks, so it cannot pin a path.
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | if rename { DELETE } else { 0 })
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)
        .map_err(|_| DIR_ERROR)?;
    let md = d.metadata().map_err(|_| DIR_ERROR)?;
    if !md.is_dir() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(DIR_ERROR.into());
    }
    Ok(d)
}
fn existing(folder: &Path, p: Package) -> Result<Option<FileStamp>> {
    let mut found = None;
    for partial in [false, true] {
        match options().open(path(folder, p, partial)) {
            Ok(f) => {
                if found.is_some() {
                    return Err("同时发现成品和临时文件，请先核对模型目录".into());
                }
                found = Some(FileStamp::from(&f, p, partial)?);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            _ => return Err(CHANGED.into()),
        }
    }
    Ok(found)
}
pub fn inspect(profile: &Path, t: Target) -> Result<Shelf> {
    let (directory, present) = location(profile, t, false)?;
    let mut files = [None; 3];
    if present {
        for p in Package::ALL {
            files[p as usize] = existing(&directory, p)?;
        }
    }
    Ok(Shelf {
        directory,
        files,
        device: device(profile),
    })
}
fn open_existing(folder: &Path, p: Package, expected: FileStamp, remove: bool) -> Result<File> {
    let mut op = options();
    if remove {
        op.access_mode(GENERIC_READ | DELETE);
    } else if expected.partial {
        op.write(true)
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE);
    }
    let f = op
        .open(path(folder, p, expected.partial))
        .map_err(|_| CHANGED)?;
    if FileStamp::from(&f, p, expected.partial)? != expected {
        return Err(CHANGED.into());
    }
    Ok(f)
}
fn removed(name: &Path) -> Result<()> {
    // A successful disposition may leave a delete-pending name briefly
    // visible on Windows. Only probe availability. Never delete by name,
    // remove a replacement, or follow a reparse point during a retry.
    for delay in [0, 5, 12, 25, 50, 100, 200] {
        if delay != 0 {
            thread::sleep(Duration::from_millis(delay));
        }
        match options().open(name) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => continue,
            _ => break,
        }
    }
    Err("已请求移除，但未能确认位置为空。请刷新模型目录后核对".into())
}
fn delete_checked(folder: &Path, p: Package, expected: FileStamp, owner: File) -> Result<()> {
    let f = open_existing(folder, p, expected, true)?;
    delete_handle(&f)?;
    drop(f);
    // Only our fixed-size marker, never another model or directory.
    delete_handle(&owner).map_err(|_| "已请求移除模型，未能清理本机标记")?;
    drop(owner);
    removed(&path(folder, p, expected.partial))?;
    removed(&marker(folder, expected))
}
pub(crate) fn delete_handle(f: &File) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: operates on the exclusive handle checked above, never a
    // re-resolved path. No recursion, other hard links or subordinate files.
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err("未能移除此模型文件，已保留".into());
    }
    Ok(())
}

fn marker(folder: &Path, stamp: FileStamp) -> PathBuf {
    folder.join(format!(
        ".managed-{}-{}-{}",
        stamp.package.spec().sha256,
        stamp.volume,
        stamp.inode
    ))
}
fn managed(folder: &Path, stamp: FileStamp, remove: bool) -> Result<File> {
    let mut op = options();
    if remove {
        op.access_mode(GENERIC_READ | DELETE);
    }
    let file = op
        .open(marker(folder, stamp))
        .map_err(|_| "非本应用创建的文件，保留原件")?;
    FileStamp::from(&file, stamp.package, true)?;
    let mut body = Vec::new();
    (&file)
        .take(65)
        .read_to_end(&mut body)
        .map_err(|_| CHANGED)?;
    if body.as_slice() != stamp.package.spec().sha256.as_bytes() {
        return Err(CHANGED.into());
    }
    Ok(file)
}
fn new_partial(folder: &Path, p: Package) -> Result<File> {
    let mut op = options();
    op.write(true)
        .create_new(true)
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE);
    let f = op.open(path(folder, p, true)).map_err(|_| CHANGED)?;
    let mark = || -> Result<()> {
        let stamp = FileStamp::from(&f, p, true)?;
        let mut owner = op.open(marker(folder, stamp)).map_err(|_| CHANGED)?;
        if owner
            .write_all(p.spec().sha256.as_bytes())
            .and_then(|()| owner.sync_all())
            .is_err()
        {
            let _ = delete_handle(&owner);
            return Err(CHANGED.into());
        }
        Ok(())
    };
    if let Err(e) = mark() {
        let _ = delete_handle(&f);
        return Err(e);
    }
    Ok(f)
}
pub(crate) fn finish_partial(file: &File, to: &Path) -> Result<()> {
    publish_file(file, to).map_err(|e| format!("未能确认成品位置，保留原临时文件 · {e}"))
}
pub(crate) fn publish_file(file: &File, to: &Path) -> std::io::Result<()> {
    // Never close and reopen the verified source by name. The target must
    // be vacant. FileNameLength is in bytes and excludes the terminator.
    let name = wide(to);
    let bytes = std::mem::size_of_val(name.as_slice());
    let header = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let size = std::mem::size_of::<FILE_RENAME_INFO>()
        .checked_add(bytes)
        .ok_or_else(|| std::io::Error::other("路径过长"))?;
    let count = u32::try_from(size).map_err(|_| std::io::Error::other("路径过长"))?;
    const {
        assert!(std::mem::align_of::<usize>() >= std::mem::align_of::<FILE_RENAME_INFO>());
    };
    let mut buffer = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
    let ptr = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: a contiguous allocation aligned for FILE_RENAME_INFO includes
    // at least header + bytes. Source and destination do not overlap. The
    // exclusive handle and the initialized buffer live through the call.
    let ok = unsafe {
        (*ptr).Anonymous = FILE_RENAME_INFO_0 { Flags: 0 };
        (*ptr).RootDirectory = std::ptr::null_mut();
        (*ptr).FileNameLength = (bytes - 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr().cast::<u8>(),
            ptr.cast::<u8>().add(header),
            bytes,
        );
        SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, ptr.cast(), count)
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Fetch(Route),
    Verify,
    Import(Connection),
    Remove,
    Inventory(Connection),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub parameters: String,
    pub quantization: String,
    pub vram: Option<u64>,
    pub context: Option<u64>,
}
#[derive(Clone, Debug)]
pub enum Outcome {
    Installed,
    Verified,
    Imported(String),
    Removed,
    Inventory(Vec<Model>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Starting,
    Reading,
    Transferring,
    Verifying,
    Importing,
    Registering,
    Removing,
}
#[derive(Default)]
struct Progress {
    stop: AtomicBool,
    phase: AtomicU8,
    bytes: AtomicU64,
}
impl Progress {
    fn stage(&self, stage: Stage) {
        self.phase.store(stage as u8, Ordering::Release);
    }
    fn check(&self) -> Result<()> {
        if self.stop.load(Ordering::Acquire) {
            Err(STOPPED.into())
        } else {
            Ok(())
        }
    }
    fn read(&self) -> (Stage, u64) {
        let n = self.phase.load(Ordering::Acquire);
        let stage = [
            Stage::Starting,
            Stage::Reading,
            Stage::Transferring,
            Stage::Verifying,
            Stage::Importing,
            Stage::Registering,
            Stage::Removing,
        ][n as usize];
        (stage, self.bytes.load(Ordering::Acquire))
    }
}
pub struct Job {
    handle: Option<thread::JoinHandle<Result<Outcome>>>,
    stop: Option<oneshot::Sender<()>>,
    progress: Arc<Progress>,
}
impl Job {
    pub fn start(
        root: &Path,
        target: Target,
        p: Package,
        expected: Option<FileStamp>,
        op: Operation,
    ) -> Result<Self> {
        if expected.is_some_and(|v| v.package != p) {
            return Err(CHANGED.into());
        }
        match &op {
            Operation::Fetch(route) => {
                route.label()?;
            }
            Operation::Import(c) | Operation::Inventory(c) => {
                endpoint(c)?;
            }
            _ => {}
        }
        let profile = root.to_path_buf();
        let progress = Arc::new(Progress::default());
        let worker = progress.clone();
        let (stop, mut stopped) = oneshot::channel();
        let handle = thread::Builder::new()
            .name("zhi-gguf".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "本机模型组件未能启动")?;
                let result = runtime.block_on(async {
                    tokio::select! {
                        biased;
                        _=&mut stopped=>Err(STOPPED.to_owned()),
                        r=run(&profile,target,p,expected,op,&worker)=>r,
                    }
                });
                runtime.shutdown_timeout(Duration::from_millis(500));
                result
            })
            .map_err(|_| "本机无法启动此模型操作")?;
        Ok(Self {
            handle: Some(handle),
            stop: Some(stop),
            progress,
        })
    }
    pub fn progress(&self) -> (Stage, u64) {
        self.progress.read()
    }
    pub fn poll(&mut self) -> Option<Result<Outcome>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        self.stop = None;
        Some(
            self.handle
                .take()?
                .join()
                .unwrap_or_else(|_| Err("模型操作中断，请检查本机文件".into())),
        )
    }
    pub fn cancel(&mut self) {
        self.progress.stop.store(true, Ordering::Release);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.handle.take() {
            let _ = worker.join();
        }
    }
}

fn hash_file(file: &mut File, expected: u64, progress: &Progress) -> Result<Sha256> {
    progress.stage(Stage::Reading);
    progress.bytes.store(0, Ordering::Release);
    let mut buffer = vec![0; LIMIT];
    let mut digest = Sha256::new();
    let mut total = 0u64;
    file.rewind().map_err(|_| CHANGED)?;
    loop {
        progress.check()?;
        let n = file.read(&mut buffer).map_err(|_| CHANGED)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > expected {
            return Err(CHECKSUM.into());
        }
        digest.update(&buffer[..n]);
        progress.bytes.store(total, Ordering::Release);
    }
    if total != expected {
        return Err(CHANGED.into());
    }
    Ok(digest)
}
fn matches(digest: Sha256, s: Spec, total: u64) -> Result<()> {
    if total != s.bytes || format!("{:x}", digest.finalize()) != s.sha256 {
        return Err(CHECKSUM.into());
    }
    Ok(())
}
async fn run(
    profile: &Path,
    t: Target,
    p: Package,
    expected: Option<FileStamp>,
    op: Operation,
    w: &Progress,
) -> Result<Outcome> {
    w.check()?;
    if let Operation::Inventory(c) = &op {
        return inventory(c).await.map(Outcome::Inventory);
    }
    location(profile, t, false)?;
    let _profile = pin_directory(profile)?;
    let (folder, present) = location(profile, t, matches!(op, Operation::Fetch(_)))?;
    let _base = pin_directory(folder.parent().ok_or(DIR_ERROR)?)?;
    let _folder = pin_directory(&folder)?;
    if !present || existing(&folder, p)? != expected {
        return Err(CHANGED.into());
    }
    if let Operation::Fetch(route) = &op {
        return download(&folder, p, expected, route, w).await;
    }
    let stamp = expected.ok_or(CHANGED)?;
    if matches!(op, Operation::Remove) {
        w.stage(Stage::Removing);
        let owner = managed(&folder, stamp, true)?;
        w.check()?;
        delete_checked(&folder, p, stamp, owner)?;
        return Ok(Outcome::Removed);
    }
    if stamp.partial || stamp.bytes != p.spec().bytes {
        return Err(CHECKSUM.into());
    }
    let mut file = open_existing(&folder, p, stamp, false)?;
    let digest = hash_file(&mut file, stamp.bytes, w)?;
    w.stage(Stage::Verifying);
    matches(digest, p.spec(), stamp.bytes)?;
    w.check()?;
    if let Operation::Import(c) = op {
        file.rewind().map_err(|_| CHANGED)?;
        return import(c, p, file, w).await.map(Outcome::Imported);
    }
    Ok(Outcome::Verified)
}

fn allowed_destination(dest: &Url) -> bool {
    dest.scheme() == "https"
        && dest.port().is_none()
        && dest.username().is_empty()
        && dest.password().is_none()
        && dest.fragment().is_none()
        && dest
            .host_str()
            .is_some_and(|v| matches!(v, "modelscope.cn" | "cdn-lfs-cn-1.modelscope.cn"))
}
fn valid_range(status: StatusCode, h: &header::HeaderMap, offset: u64, size: u64) -> bool {
    if offset >= size
        || h.get(header::CONTENT_ENCODING)
            .is_some_and(|v| v != "identity")
        || h.get(header::CONTENT_LENGTH).is_some_and(|v| {
            v.to_str().ok().and_then(|s| s.parse::<u64>().ok()) != Some(size - offset)
        })
    {
        return false;
    }
    if status == StatusCode::OK && offset == 0 {
        return !h.contains_key(header::CONTENT_RANGE);
    }
    status == StatusCode::PARTIAL_CONTENT
        && h.get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == format!("bytes {offset}-{}/{size}", size - 1))
}
fn read_interval(bytes: u64) -> Duration {
    Duration::from_nanos((bytes * 1_000_000_000).div_ceil(SPEED))
}
async fn fetch(s: Spec, route: &Route, offset: u64) -> Result<reqwest::Response> {
    let agent = client(route, 7200)?;
    let mut uri = Url::parse(&s.url()).map_err(|_| "模型来源无效")?;
    for _ in 0..4 {
        if !allowed_destination(&uri) {
            return Err("模型源跳转到未授权地址，未继续".into());
        }
        let mut request = agent
            .get(uri.clone())
            .header(header::USER_AGENT, "ZhiBrowser/5.0")
            .header(header::ACCEPT_ENCODING, "identity");
        if offset > 0 {
            request = request.header(header::RANGE, format!("bytes={offset}-"));
        }
        let response = tokio::time::timeout(Duration::from_secs(35), request.send())
            .await
            .map_err(|_| "连接模型源超时")?
            .map_err(|error| {
                if error.is_timeout() {
                    "连接 ModelScope 超时，已保留进度"
                } else if uri.host_str() == Some("modelscope.cn") {
                    "当前线路无法安全连接 ModelScope，已保留进度"
                } else {
                    "当前线路无法安全连接 ModelScope 分发站，已保留进度"
                }
            })?;
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            let next = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .filter(|v| v.len() <= 16_384)
                .ok_or("模型源跳转无效")?;
            uri = uri.join(next).map_err(|_| "模型源跳转地址无效")?;
            continue;
        }
        if !valid_range(response.status(), response.headers(), offset, s.bytes) {
            return Err(format!(
                "模型源状态或续传范围不一致，保留本机进度 · HTTP {}",
                response.status().as_u16()
            ));
        }
        return Ok(response);
    }
    Err("模型源跳转次数过多".into())
}

async fn download(
    folder: &Path,
    p: Package,
    expected: Option<FileStamp>,
    route: &Route,
    w: &Progress,
) -> Result<Outcome> {
    let s = p.spec();
    let offset = expected.map_or(0, |stamp| stamp.bytes);
    if offset > s.bytes || expected.is_some_and(|v| !v.partial) {
        return Err("模型文件已存在或长度异常，未覆盖".into());
    }
    let needed = (s.bytes - offset).saturating_add(DISK_RESERVE);
    if device(folder).disk.is_none_or(|free| free < needed) {
        return Err("磁盘可用空间不足或容量未知".into());
    }
    let mut file = if let Some(stamp) = expected {
        managed(folder, stamp, false)?;
        open_existing(folder, p, stamp, false)?
    } else {
        new_partial(folder, p)?
    };
    let mut digest = hash_file(&mut file, offset, w)?;
    let mut total = offset;
    if offset < s.bytes {
        w.stage(Stage::Transferring);
        w.check()?;
        let mut response = fetch(s, route, offset).await?;
        let mut next_read = tokio::time::Instant::now();
        let mut consumed = 0;
        loop {
            w.check()?;
            let next = tokio::time::timeout(Duration::from_secs(45), response.chunk())
                .await
                .map_err(|_| "模型传输超时，已保留进度")?
                .map_err(|_| "模型传输中断，已保留进度")?;
            let Some(chunk) = next else { break };
            total = total
                .checked_add(chunk.len() as u64)
                .filter(|v| *v <= s.bytes)
                .ok_or(CHECKSUM)?;
            file.write_all(&chunk)
                .map_err(|_| "写入失败，请检查磁盘可用空间")?;
            digest.update(&chunk);
            w.bytes.store(total, Ordering::Release);
            consumed += chunk.len() as u64;
            if consumed >= BURST {
                next_read += read_interval(consumed);
                tokio::time::sleep_until(next_read).await;
                next_read = next_read.max(tokio::time::Instant::now());
                consumed = 0;
            }
        }
    }
    w.stage(Stage::Verifying);
    file.sync_all()
        .map_err(|_| "无法确认本机写入，保留临时文件")?;
    matches(digest, s, total)?;
    let current = FileStamp::from(&file, p, true)?;
    if current.bytes != total {
        return Err(CHECKSUM.into());
    }
    w.check()?;
    let _owner = managed(folder, current, false)?;
    finish_partial(&file, &path(folder, p, false))?;
    drop(file);
    let saved = existing(folder, p)?.ok_or(CHANGED)?;
    if saved.partial
        || saved.inode != current.inode
        || saved.volume != current.volume
        || saved.bytes != s.bytes
    {
        return Err(CHANGED.into());
    }
    Ok(Outcome::Installed)
}

fn endpoint(c: &Connection) -> Result<String> {
    c.validate(true)?;
    if c.protocol != Protocol::Ollama
        || !c.local_only
        || !c.is_local()
        || c.chatgpt_registration.is_some()
    {
        return Err("仅支持已指定、限本机处理的 Ollama 服务".into());
    }
    let u = Url::parse(&c.base).map_err(|_| "本机地址无效")?;
    if !matches!(u.path().trim_end_matches('/'), "" | "/api") || u.port().is_none() {
        return Err("请指定本机 Ollama 的确切端口，不能附加其他路径".into());
    }
    Ok(format!("{}/api", u.origin().ascii_serialization()))
}
async fn packet(request: reqwest::RequestBuilder) -> Result<Value> {
    let mut response = request.send().await.map_err(|_| "本机 Ollama 服务未响应")?;
    if response.status() != StatusCode::OK {
        return Err(format!("本机服务返回 HTTP {}", response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "本机服务响应不完整")? {
        if bytes.len() + chunk.len() > 2 * LIMIT {
            return Err("本机服务响应超出限制".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "无法读取本机服务结果".into())
}
fn list(value: &Value) -> Result<&[Value]> {
    value["models"]
        .as_array()
        .filter(|v| v.len() <= 2048)
        .map(Vec::as_slice)
        .ok_or_else(|| "未收到可核对的本机模型列表".into())
}
fn identity(row: &Value) -> Result<(&str, &str)> {
    let name = row["name"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 200 && crate::scrub::label(s, 200) == *s)
        .ok_or("本机模型名称不可核对")?;
    let sha = row["digest"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|v| v.is_ascii_hexdigit()))
        .ok_or("本机模型缺少有效清单摘要")?;
    Ok((name, sha))
}
async fn inventory(c: &Connection) -> Result<Vec<Model>> {
    let base = endpoint(c)?;
    let service = client(&Route::Direct, 12)?;
    let tags = packet(service.get(format!("{base}/tags"))).await?;
    let ps = packet(service.get(format!("{base}/ps"))).await.ok();
    let loaded = ps.as_ref().and_then(|v| list(v).ok()).unwrap_or_default();
    let mut models = Vec::new();
    for row in list(&tags)? {
        let (name, digest) = identity(row)?;
        let running = loaded
            .iter()
            .find(|r| identity(r).is_ok_and(|id| id == (name, digest)));
        let info =
            |key: &str| crate::scrub::label(row["details"][key].as_str().unwrap_or("未知"), 36);
        models.push(Model {
            name: name.into(),
            sha256: digest.into(),
            bytes: row["size"].as_u64().ok_or("文件大小未知")?,
            vram: running.and_then(|v| v["size_vram"].as_u64()),
            context: running.and_then(|v| v["context_length"].as_u64()),
            parameters: info("parameter_size"),
            quantization: info("quantization_level"),
        });
    }
    Ok(models)
}
fn unused(tags: &Value, wanted: &str) -> Result<()> {
    for row in list(tags)? {
        let (name, _) = identity(row)?;
        if name.eq_ignore_ascii_case(wanted) {
            return Err("同名模型已存在，请刷新目录，不会覆盖原模型".into());
        }
    }
    Ok(())
}
async fn import(c: Connection, p: Package, file: File, w: &Progress) -> Result<String> {
    let base = endpoint(&c)?;
    let s = p.spec();
    let name = p.ollama_name();
    let agent = client(&Route::Direct, 900)?;
    unused(&packet(agent.get(format!("{base}/tags"))).await?, &name)?;
    let digest = format!("sha256:{}", s.sha256);
    let blob = format!("{base}/blobs/{digest}");
    let head = agent
        .head(&blob)
        .send()
        .await
        .map_err(|_| "未能核对本机内容缓存")?;
    match head.status() {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND => {
            w.check()?;
            w.stage(Stage::Importing);
            let result = agent
                .post(&blob)
                .header(header::CONTENT_LENGTH, s.bytes)
                .body(reqwest::Body::from(tokio::fs::File::from_std(file)))
                .send()
                .await
                .map_err(|_| "本机导入中断，缓存状态待核对")?;
            if result.status() != StatusCode::CREATED {
                return Err("本机服务未确认接收文件".into());
            }
        }
        _ => return Err("此服务不支持经校验的文件导入".into()),
    }
    w.check()?;
    if agent
        .head(&blob)
        .send()
        .await
        .map_err(|_| "本机内容缓存无法核对")?
        .status()
        != StatusCode::OK
    {
        return Err("本机服务未能确认完整文件".into());
    }
    unused(&packet(agent.get(format!("{base}/tags"))).await?, &name)?;
    w.check()?;
    w.stage(Stage::Registering);
    let result = packet(agent.post(format!("{base}/create")).json(&json!({
        "model":name,"stream":false,"files":{(s.file):digest}
    })))
    .await
    .map_err(|_| "注册结果不明，请刷新本机目录，不自动重试")?;
    if result["status"] != "success" {
        return Err("未收到本机模型注册成功回执，请核对目录".into());
    }
    let after = packet(agent.get(format!("{base}/tags"))).await?;
    let count = list(&after)?
        .iter()
        .filter(|row| {
            identity(row).is_ok_and(|(label, _)| label == name)
                && row["size"].as_u64().is_some_and(|v| v >= s.bytes)
        })
        .count();
    if count != 1 {
        return Err("注册后未找到唯一的本机模型，请核对服务目录".into());
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_sources_and_exact_resumption() {
        assert_eq!(read_interval(SPEED), Duration::from_secs(1));
        assert_eq!(read_interval(BURST), Duration::from_micros(31_250));
        let mut aliases = std::collections::HashSet::new();
        for p in Package::ALL {
            let s = p.spec();
            assert_eq!(s.sha256.len(), 64);
            assert!(s.sha256.bytes().all(|v| v.is_ascii_hexdigit()));
            assert!(s.bytes > 0 && aliases.insert(p.ollama_name()));
            assert!(s.file.ends_with(".gguf") && !s.file.contains(['/', '\\']));
            assert!(allowed_destination(&Url::parse(&s.url()).unwrap()));
        }
        for u in [
            "http://modelscope.cn/q",
            "https://modelscope.cn.example.invalid/q",
            "https://modelscope.cn:8888/q",
            "https://user@modelscope.cn/q",
            "https://127.0.0.1/q",
            "https://cdn-lfs-cn-1.modelscope.cn/q#part",
            "https://huggingface.co/q",
        ] {
            assert!(!allowed_destination(&Url::parse(u).unwrap()));
        }
        let mut h = header::HeaderMap::new();
        assert!(valid_range(StatusCode::OK, &h, 0, 20));
        assert!(!valid_range(StatusCode::OK, &h, 11, 20));
        h.insert(header::CONTENT_LENGTH, "9".parse().unwrap());
        h.insert(header::CONTENT_RANGE, "bytes 11-19/20".parse().unwrap());
        assert!(valid_range(StatusCode::PARTIAL_CONTENT, &h, 11, 20));
        assert!(!valid_range(StatusCode::OK, &h, 11, 20));
        assert!(!valid_range(StatusCode::PARTIAL_CONTENT, &h, 20, 20));
        h.insert(header::CONTENT_ENCODING, "gzip".parse().unwrap());
        assert!(!valid_range(StatusCode::PARTIAL_CONTENT, &h, 11, 20));
        h.remove(header::CONTENT_ENCODING);
        h.insert(header::CONTENT_RANGE, "bytes 10-19/20".parse().unwrap());
        assert!(!valid_range(StatusCode::PARTIAL_CONTENT, &h, 11, 20));
        h.insert(header::CONTENT_RANGE, "bytes 11-19/20".parse().unwrap());
        h.insert(header::CONTENT_LENGTH, "8".parse().unwrap());
        assert!(!valid_range(StatusCode::PARTIAL_CONTENT, &h, 11, 20));
    }

    #[test]
    fn local_import_requires_explicit_service_and_vacant_name() {
        let mut c = Connection::new(
            8,
            "fixture",
            Protocol::Ollama,
            Protocol::Ollama.default_base(),
            "",
        );
        assert!(endpoint(&c).is_err());
        c.local_only = true;
        assert_eq!(endpoint(&c).unwrap(), "http://127.0.0.1:11434/api");
        for endpoint_url in [
            "https://service.invalid",
            "http://127.0.0.1/api",
            "http://127.0.0.1:11434/other",
            "http://127.0.0.1:11434/api?query",
        ] {
            c.base = endpoint_url.into();
            assert!(endpoint(&c).is_err());
        }
        let name = Package::Standard.ollama_name();
        let tags = json!({"models":[{"name":name.to_ascii_uppercase(),"digest":"a".repeat(64)}]});
        assert!(unused(&tags, &name).is_err());
        assert!(unused(&tags, "another:fixture").is_ok());
        assert!(unused(&json!({"models":[{"name":"fixture"}]}), &name).is_err());
        assert!(unused(&Value::Null, &name).is_err());
    }

    #[test]
    fn exclusive_partial_atomic_publish_and_checked_removal() {
        let root =
            std::env::temp_dir().join(format!("zhi-gguf-test-{:032x}", crate::nonce().unwrap()));
        fs::create_dir(&root).unwrap();
        let target = Target {
            workspace: 2,
            environment: 3,
            tab: 4,
            document: 5,
        };
        let p = Package::Light;
        let (dir, _) = location(&root, target, true).unwrap();
        let other = Target {
            environment: 4,
            ..target
        };
        assert_ne!(dir, location(&root, other, false).unwrap().0);
        assert!(
            location(
                &root,
                Target {
                    workspace: 0,
                    ..target
                },
                true
            )
            .is_err()
        );
        let progress = Progress::default();
        let mut f = new_partial(&dir, p).unwrap();
        f.write_all(b"abc").unwrap();
        f.sync_all().unwrap();
        assert!(existing(&dir, p).is_err());
        drop(f);
        let stamp = existing(&dir, p).unwrap().unwrap();
        assert!(stamp.partial && stamp.bytes == 3);
        assert!(managed(&dir, stamp, false).is_ok());
        assert!(open_existing(&dir, p, FileStamp { bytes: 4, ..stamp }, false).is_err());
        let other_link = dir.join("other.fixture");
        fs::hard_link(path(&dir, p, true), &other_link).unwrap();
        assert!(existing(&dir, p).is_err());
        fs::remove_file(&other_link).unwrap();
        let mut f = open_existing(&dir, p, stamp, false).unwrap();
        progress.stop.store(true, Ordering::Release);
        assert!(hash_file(&mut f, 3, &progress).is_err());
        progress.stop.store(false, Ordering::Release);
        let digest = hash_file(&mut f, 3, &progress).unwrap();
        assert!(matches(digest.clone(), p.spec(), 3).is_err());
        let fixture = Spec {
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ..p.spec()
        };
        assert!(matches(digest, fixture, 3).is_ok());
        let final_path = path(&dir, p, false);
        fs::write(&final_path, b"untouched").unwrap();
        assert!(finish_partial(&f, &final_path).is_err());
        assert_eq!(fs::read(&final_path).unwrap().as_slice(), b"untouched");
        fs::remove_file(&final_path).unwrap();
        finish_partial(&f, &final_path).unwrap();
        drop(f);
        let final_stamp = existing(&dir, p).unwrap().unwrap();
        assert!(!final_stamp.partial && final_stamp.inode == stamp.inode);
        let owner = managed(&dir, final_stamp, true).unwrap();
        delete_checked(&dir, p, final_stamp, owner).unwrap();
        let mut other = options()
            .create_new(true)
            .write(true)
            .open(&final_path)
            .unwrap();
        other.write_all(b"unowned").unwrap();
        drop(other);
        assert!(removed(&final_path).is_err());
        let unowned = existing(&dir, p).unwrap().unwrap();
        assert!(managed(&dir, unowned, true).is_err());
        assert_eq!(fs::read(&final_path).unwrap().as_slice(), b"unowned");
        fs::remove_file(final_path).unwrap();
        fs::remove_dir(&dir).unwrap();
        fs::remove_dir(root.join("Models")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
