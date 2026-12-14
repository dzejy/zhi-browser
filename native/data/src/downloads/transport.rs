//! A strong server validator binds every range to the exact representation.
//! The only publish path verifies each part and the combined bytes first.
use super::{Entry, Error, Part, Phase, Route, files, queue::Work};
use reqwest::{Client, Response, StatusCode, header};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use tokio::{sync::Notify, task::JoinSet, time::sleep};

type Result<T> = std::result::Result<T, Failure>;
#[derive(Clone, Debug)]
pub(super) enum Failure {
    Stopped,
    Changed(&'static str),
    Permanent(&'static str),
    Status(u16),
    Network,
    Storage(String),
}
impl Failure {
    pub fn phase(&self) -> Phase {
        match self {
            Self::Changed(_) => Phase::Changed,
            Self::Stopped => Phase::Paused,
            _ => Phase::Failed,
        }
    }
    pub fn message(&self) -> String {
        match self {
            Self::Stopped => "下载已暂停".into(),
            Self::Changed(reason) => format!("{reason}，保留原分片。请确认是否重新开始"),
            Self::Permanent(reason) => (*reason).into(),
            Self::Status(code) => format!("服务器响应 HTTP {code}"),
            Self::Network => "网络请求中断，请检查原线路后重试".into(),
            Self::Storage(reason) => reason.clone(),
        }
    }
    fn retryable(&self) -> bool {
        matches!(
            self,
            Self::Network | Self::Status(408 | 429 | 500 | 502 | 503 | 504)
        )
    }
}
impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        let message = match e.kind() {
            std::io::ErrorKind::StorageFull => "磁盘空间不足，请清理后重试",
            std::io::ErrorKind::PermissionDenied => "没有写入权限，原文件未覆盖",
            std::io::ErrorKind::AlreadyExists => "目标已存在，未覆盖原文件",
            std::io::ErrorKind::NotFound => "文件或目录已移动，请核对保存位置",
            _ => "读写文件失败，请检查磁盘后重试",
        };
        Self::Storage(message.into())
    }
}
impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => e.into(),
            Error::Changed => Self::Stopped,
            _ => Self::Storage(e.to_string()),
        }
    }
}

pub(super) struct Pacer {
    state: Mutex<(u64, Instant)>,
    change: Notify,
}
impl Pacer {
    pub fn new(rate: u64) -> Self {
        Self {
            state: Mutex::new((rate, Instant::now())),
            change: Notify::new(),
        }
    }
    pub fn set(&self, rate: u64) -> crate::Result<()> {
        let mut state = self.state.lock().map_err(|_| Error::Damaged)?;
        if state.0 == rate {
            return Ok(());
        }
        *state = (rate, Instant::now());
        drop(state);
        self.change.notify_waiters();
        Ok(())
    }
    fn batch_size(&self) -> Result<usize> {
        let rate = self.state.lock().map_err(|_| Error::Damaged)?.0;
        Ok(if rate == 0 {
            16384
        } else {
            (rate / 20).clamp(1, 16384) as usize
        })
    }
    async fn charge(&self, bytes: usize) -> Result<()> {
        let changed = self.change.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let due = {
            let mut state = self.state.lock().map_err(|_| Error::Damaged)?;
            if state.0 == 0 {
                return Ok(());
            }
            let start = Instant::now().max(state.1);
            let until = start + Duration::from_secs_f64(bytes as f64 / state.0 as f64);
            state.1 = until;
            until
        };
        tokio::select! {
            _=&mut changed=>Ok(()),
            _=tokio::time::sleep_until(due.into())=>Ok(())
        }
    }
}

fn client(route: &Route) -> Result<Client> {
    let mut b = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(0);
    match route {
        Route::Direct => {}
        Route::Proxy(endpoint) => {
            // SOCKS name resolution belongs to this environment's proxy.
            // Never fall back to the machine resolver or an ambient proxy.
            let explicit = endpoint.replacen("socks5://", "socks5h://", 1);
            b = b.proxy(
                reqwest::Proxy::all(&explicit)
                    .map_err(|_| Failure::Permanent("代理配置无效，未直连"))?,
            )
        }
        Route::Blocked => return Err(Failure::Stopped),
    }
    b.build().map_err(|_| Failure::Permanent("网络初始化失败"))
}
async fn request(
    work: &Work,
    client: &Client,
    range: Option<(u64, u64, &str)>,
) -> Result<Response> {
    let e = work.entry()?;
    let mut req = client
        .get(&e.job.url)
        .header(header::ACCEPT_ENCODING, "identity");
    if let Some((start, end, etag)) = range {
        req = req.header(header::RANGE, format!("bytes={start}-{end}"));
        if !etag.is_empty() {
            req = req.header(header::IF_RANGE, etag)
        }
    }
    let response = req.send().await.map_err(|_| Failure::Network)?;
    let status = response.status();
    if status.is_redirection() {
        return Err(Failure::Permanent("页面发生重定向，请在原环境核对最终链接"));
    }
    if matches!(status.as_u16(), 401 | 403 | 407) {
        return Err(Failure::Permanent("需要授权，请在原环境使用浏览器下载"));
    }
    if !matches!(status.as_u16(), 200 | 206 | 416) {
        return Err(Failure::Status(status.as_u16()));
    }
    if response
        .headers()
        .get(header::CONTENT_ENCODING)
        .is_some_and(|v| v.as_bytes() != b"identity")
    {
        return Err(Failure::Permanent("服务器未返回原始字节，无法核对长度"));
    }
    Ok(response)
}
fn strong_etag(res: &Response) -> Option<String> {
    let text = res.headers().get(header::ETAG)?.to_str().ok()?;
    let value = text.strip_prefix('"')?.strip_suffix('"')?;
    if value.contains('"') || text.len() > 1024 {
        return None;
    }
    Some(text.to_owned())
}
fn content_range(res: &Response) -> Result<(u64, u64, u64)> {
    fn parse(res: &Response) -> Option<(u64, u64, u64)> {
        let header = res.headers().get(header::CONTENT_RANGE)?.to_str().ok()?;
        let (range, total) = header.strip_prefix("bytes ")?.split_once('/')?;
        let (from, to) = range.split_once('-')?;
        Some((from.parse().ok()?, to.parse().ok()?, total.parse().ok()?))
    }
    parse(res)
        .filter(|(a, b, total)| a <= b && b < total)
        .ok_or(Failure::Changed("服务器分片范围无效"))
}

fn piece(index: usize, start: u64, end: Option<u64>) -> Part {
    Part {
        index,
        start,
        end,
        written: 0,
        sha256: crate::model::hash([]),
    }
}
fn divide(total: u64, threads: usize) -> Vec<Part> {
    let count = threads
        .clamp(1, 8)
        .min(total.div_ceil(65536).max(1) as usize);
    let size = total.div_ceil(count as u64);
    (0..count)
        .map(|i| piece(i, size * i as u64, Some(total.min(size * (i + 1) as u64))))
        .collect()
}
async fn probe(work: &Work, client: &Client) -> Result<Option<Response>> {
    let old = work.entry()?;
    let mut res = request(work, client, Some((0, 0, ""))).await?;
    let mut known = None;
    if res.status() == StatusCode::PARTIAL_CONTENT {
        let (from, to, total) = content_range(&res)?;
        if from != 0 || to != 0 || res.content_length().is_some_and(|n| n != 1) {
            return Err(Failure::Changed("范围探测结果错误"));
        }
        if total > old.request.ceiling() {
            return Err(Failure::Permanent("超过设置的文件大小上限"));
        }
        let tag = strong_etag(&res);
        if res
            .chunk()
            .await
            .map_err(|_| Failure::Network)?
            .is_none_or(|b| b.len() != 1)
            || res.chunk().await.map_err(|_| Failure::Network)?.is_some()
        {
            return Err(Failure::Changed("服务器未遵守探测范围"));
        }
        if let Some(tag) = tag {
            if old.job.resumable {
                if old.etag != tag || old.job.total != Some(total) {
                    return Err(Failure::Changed("资源版本已变化"));
                }
            } else {
                if old.job.received != 0 {
                    return Err(Failure::Changed("缺少可验证的断点"));
                }
                work.update(|e| {
                    e.job.total = Some(total);
                    e.job.parts = divide(total, e.request.threads);
                    e.job.resumable = true;
                    e.etag = tag;
                    Ok(())
                })?;
            }
            return Ok(None);
        }
        known = Some(total);
    }
    if old.job.resumable || old.job.received > 0 {
        return Err(Failure::Changed("服务端不再支持安全续传"));
    }
    if res.status() != StatusCode::OK {
        res = request(work, client, None).await?
    }
    if res.status() != StatusCode::OK || res.headers().contains_key(header::CONTENT_RANGE) {
        return Err(Failure::Permanent("整文件响应无效"));
    }
    let length = res.content_length();
    if length.zip(known).is_some_and(|(a, b)| a != b) {
        return Err(Failure::Changed("探测后资源长度变化"));
    }
    let total = length.or(known);
    if total.is_some_and(|v| v > old.request.ceiling()) {
        return Err(Failure::Permanent("超过设置的文件大小上限"));
    }
    work.update(|e| {
        e.job.parts = vec![piece(0, 0, total)];
        e.job.total = total;
        e.job.resumable = false;
        e.etag.clear();
        Ok(())
    })?;
    Ok(Some(res))
}

fn open_part(work: &Work, entry: &Entry, part: &Part) -> Result<(fs::File, Sha256)> {
    let root = work.shared.lock()?.parts.clone();
    files::directory(&root)?;
    let path = files::stage(&root, entry, part.index);
    let mut digest = Sha256::new();
    if !path.try_exists()? {
        if part.written != 0 {
            return Err(Failure::Changed("原分片丢失"));
        }
        return Ok((fs::File::create_new(path)?, digest));
    }
    let md = files::plain(&path)?;
    if !md.is_file() || md.len() != part.written {
        return Err(Failure::Changed("分片长度不一致"));
    }
    let mut f = fs::OpenOptions::new().read(true).append(true).open(&path)?;
    let mut buf = vec![0; 65536];
    loop {
        work.check()?;
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    if format!("{:x}", digest.clone().finalize()) != part.sha256 {
        return Err(Failure::Changed("分片内容校验失败"));
    }
    Ok((f, digest))
}

async fn segment(
    work: Work,
    index: usize,
    client: Client,
    initial: Option<Response>,
    task_rate: Arc<Pacer>,
    start: Instant,
    base: u64,
) -> Result<()> {
    let e = work.entry()?;
    let p = e.job.parts.get(index).ok_or(Error::Damaged)?;
    let (mut file, mut digest) = open_part(&work, &e, p)?;
    let from = p.start + p.written;
    if p.end == Some(from) {
        return Ok(());
    }
    let mut response = if let Some(reply) = initial {
        reply
    } else {
        let end = p.end.ok_or(Error::Damaged)?;
        let res = request(&work, &client, Some((from, end - 1, &e.etag))).await?;
        if res.status() != StatusCode::PARTIAL_CONTENT
            || strong_etag(&res).as_deref() != Some(&e.etag)
            || content_range(&res)? != (from, end - 1, e.job.total.ok_or(Error::Damaged)?)
            || res.content_length().is_some_and(|n| n != end - from)
        {
            return Err(Failure::Changed("分片版本、长度或范围不匹配"));
        }
        res
    };
    let mut current = from;
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
        let max = work
            .shared
            .limiter
            .batch_size()?
            .min(task_rate.batch_size()?);
        for packet in chunk.chunks(max) {
            let n = packet.len() as u64;
            let next = current.checked_add(n).ok_or(Error::Damaged)?;
            if p.end.is_some_and(|end| next > end) {
                return Err(Failure::Changed("分片超出约定范围"));
            }
            if next > e.request.ceiling() {
                return Err(Failure::Permanent("超过文件大小上限"));
            }
            tokio::try_join!(
                work.shared.limiter.charge(packet.len()),
                task_rate.charge(packet.len())
            )?;
            let committed = current - p.start;
            // A pause and a final file write are serialized by the same lock.
            let mut appended = false;
            let written = work.update(|entry| {
                let part = entry.job.parts.get_mut(index).ok_or(Error::Damaged)?;
                if part.written != committed || file.metadata()?.len() != committed {
                    return Err(Error::Damaged);
                }
                append(&mut file, committed, |output| output.write_all(packet))?;
                appended = true;
                digest.update(packet);
                part.written += n;
                part.sha256 = format!("{:x}", digest.clone().finalize());
                entry.job.received += n;
                entry.job.speed = ((entry.job.received - base) as f64
                    / start.elapsed().as_secs_f64().max(0.001))
                    as u64;
                Ok(())
            });
            if let Err(reason) = written {
                // Roll back only our own incomplete append, never the destination.
                if appended && file.metadata()?.len() == committed + n {
                    let _ = file.set_len(committed);
                }
                return Err(reason.into());
            }
            current = next;
        }
    }
    if p.end.is_some_and(|end| end != current) {
        return Err(Failure::Network);
    }
    Ok(())
}

fn append(
    file: &mut fs::File,
    committed: u64,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if let Err(error) = write(file).and_then(|()| file.sync_data()) {
        file.set_len(committed)?;
        file.sync_data()?;
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn partial_disk_full_rolls_back_only_the_failed_packet() {
    let mut temp = NamedTempFile::new().unwrap();
    temp.write_all(b"safe").unwrap();
    let err = append(temp.as_file_mut(), 4, |f| {
        f.write_all(b"half")?;
        Err(std::io::ErrorKind::StorageFull.into())
    })
    .unwrap_err();
    assert!(Failure::from(err).message().contains("空间不足"));
    assert_eq!(fs::read(temp.path()).unwrap(), b"safe");
    let mut out = fs::OpenOptions::new()
        .append(true)
        .open(temp.path())
        .unwrap();
    append(&mut out, 4, |f| f.write_all(b"-retry")).unwrap();
    assert_eq!(fs::read(temp.path()).unwrap(), b"safe-retry");
}

async fn publish(work: &Work) -> Result<()> {
    work.update(|e| {
        e.job.phase = Phase::Verifying;
        e.job.speed = 0;
        Ok(())
    })?;
    let entry = work.entry()?;
    let root = work.shared.lock()?.parts.clone();
    files::directory(&root)?;
    let _lease = crate::local_path::pin_directory(&entry.request.directory)?;
    files::directory(&entry.request.directory)?;
    let mut temp = NamedTempFile::new_in(&entry.request.directory)?;
    let mut combined = Sha256::new();
    let mut written = 0u64;
    let mut buffer = vec![0; 128 * 1024];
    for part in &entry.job.parts {
        if part.start != written || part.end.is_some_and(|end| end != part.start + part.written) {
            return Err(Failure::Changed("分片顺序或长度不一致"));
        }
        let path = files::stage(&root, &entry, part.index);
        if files::plain(&path)?.len() != part.written {
            return Err(Failure::Changed("分片长度错误"));
        }
        let mut input = crate::local_path::read_handle(&path)?;
        let mut hash = Sha256::new();
        loop {
            tokio::task::yield_now().await;
            work.check()?;
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            combined.update(&buffer[..count]);
            temp.write_all(&buffer[..count])?;
            written += count as u64;
        }
        if format!("{:x}", hash.finalize()) != part.sha256 {
            return Err(Failure::Changed("分片散列校验失败"));
        }
    }
    if entry.job.total.is_some_and(|len| len != written) || written != entry.job.received {
        return Err(Failure::Changed("合并后的文件长度错误"));
    }
    let sha256 = format!("{:x}", combined.finalize());
    if !entry.request.expected_sha256.is_empty()
        && !sha256.eq_ignore_ascii_case(&entry.request.expected_sha256)
    {
        return Err(Failure::Changed("SHA-256 校验不匹配"));
    }
    temp.as_file().sync_all()?;
    let mut state = work.shared.lock()?;
    if !work.valid(&state) {
        return Err(Failure::Stopped);
    }
    let mut final_entry = state.jobs[&work.id].clone();
    let path = state.reserve(&entry.request, work.id)?;
    let name = path
        .file_name()
        .ok_or(Error::Denied)?
        .to_string_lossy()
        .into_owned();
    let job = &mut final_entry.job;
    job.path = path.clone();
    job.name = name;
    job.total = Some(written);
    job.sha256 = sha256;
    state.save(final_entry.clone())?;
    temp.persist_noclobber(&path).map_err(|e| e.error)?;
    final_entry.job.phase = Phase::Completed;
    final_entry.job.updated_ms = crate::model::now_ms();
    if state.save(final_entry.clone()).is_ok() {
        files::discard_parts(&root, &entry);
    } else {
        // The no-clobber publish already succeeded. Leave the durable
        // Verifying receipt for recovery instead of scheduling a retry that
        // would create a duplicate file. Keep its parts until rechecked.
        final_entry.job.error = "文件已保存，进度记录待下次启动复核".into();
        state.jobs.insert(work.id, final_entry);
        state.sync_claim(work.id);
        state.changes = state.changes.wrapping_add(1);
    }
    Ok(())
}

async fn run_once(work: &Work, rate: Arc<Pacer>) -> Result<()> {
    let c = client(&work.bound.route)?;
    let initial = probe(work, &c).await?;
    let e = work.entry()?;
    let start = Instant::now();
    if initial.is_some() {
        segment(work.clone(), 0, c, initial, rate, start, e.job.received).await?;
    } else {
        let mut pieces = JoinSet::new();
        for part in &e.job.parts {
            pieces.spawn(segment(
                work.clone(),
                part.index,
                c.clone(),
                None,
                rate.clone(),
                start,
                e.job.received,
            ));
        }
        while let Some(result) = pieces.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(reason)) => {
                    pieces.shutdown().await;
                    return Err(reason);
                }
                Err(_) => {
                    pieces.shutdown().await;
                    return Err(Failure::Permanent("分片工作线程意外结束"));
                }
            }
        }
    }
    publish(work).await
}

pub(super) async fn transfer(work: Work) -> Result<()> {
    let e = work.entry()?;
    let rate = Arc::new(Pacer::new(e.request.limit_bps));
    let mut retry = 0;
    loop {
        match run_once(&work, rate.clone()).await {
            Err(reason) if reason.retryable() && retry < e.request.retries => {
                let now = work.entry()?;
                if now.job.received > 0 && !now.job.resumable {
                    return Err(reason);
                }
                sleep(Duration::from_millis(200 * (1 << retry))).await;
                retry += 1;
                work.update(|e| {
                    e.job.attempts = e.job.attempts.saturating_add(1);
                    Ok(())
                })?;
            }
            result => return result,
        }
    }
}
