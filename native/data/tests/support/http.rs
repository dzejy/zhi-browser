use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use zhi_data::{
    Scope,
    downloads::{Job, Phase, Queue, Request},
};
pub const S: Scope = Scope {
    workspace: 19,
    environment: 7,
};
pub const T: Scope = Scope {
    workspace: 19,
    environment: 8,
};
pub const LEN: usize = 262144 + 61;

pub fn bytes() -> Vec<u8> {
    (0..LEN).map(|i| ((i * 13 + 7) % 251) as u8).collect()
}
pub fn sha() -> String {
    format!("{:x}", Sha256::digest(bytes()))
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub path: String,
    pub range: Option<(usize, usize)>,
    pub if_range: String,
}
#[derive(Default)]
pub struct State {
    pub hits: Mutex<Vec<Hit>>,
    pub active: AtomicUsize,
    pub max: AtomicUsize,
    pub version: AtomicUsize,
    pub delay: AtomicUsize,
    pub stop: AtomicBool,
    pub private: AtomicBool,
    pub flaky: AtomicUsize,
    pub cut: AtomicUsize,
    pub remote_dns: AtomicUsize,
}
pub struct Server {
    pub addr: SocketAddr,
    pub data: Arc<State>,
    listener: Option<thread::JoinHandle<()>>,
}
impl Server {
    pub fn start(delay: usize) -> Self {
        Self::start_local(delay, false)
    }
    pub fn socks() -> Self {
        Self::start_local(0, true)
    }
    fn start_local(delay: usize, socks: bool) -> Self {
        let data = Arc::new(State::default());
        data.delay.store(delay, Ordering::SeqCst);
        data.version.store(1, Ordering::SeqCst);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let s = data.clone();
        let worker = thread::spawn(move || {
            let mut workers = Vec::new();
            while !s.stop.load(Ordering::SeqCst) {
                let stream = match listener.accept() {
                    Ok((socket, _)) => socket,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(e) => panic!("fixture listener: {e}"),
                };
                let data = s.clone();
                workers.push(thread::spawn(move || {
                    stream.set_nonblocking(false).unwrap();
                    let mut stream = stream;
                    if socks {
                        if handshake(&mut stream).is_err() {
                            return;
                        }
                        data.remote_dns.fetch_add(1, Ordering::SeqCst);
                    }
                    let _ = respond(stream, &data);
                }));
            }
            for w in workers {
                w.join().unwrap()
            }
        });
        Self {
            data,
            addr,
            listener: Some(worker),
        }
    }
    pub fn count(&self) -> usize {
        self.data.hits.lock().unwrap().len()
    }
    pub fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }
    pub fn request(&self, dir: &std::path::Path, key: &str) -> Request {
        Request {
            scope: S,
            tab: 3,
            document: 11,
            url: format!("{}/{key}", self.origin()),
            directory: dir.to_owned(),
            name: "样本 空间.bin".into(),
            public: true,
            expected_sha256: sha(),
            threads: 4,
            ..Default::default()
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.data.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.listener.take() {
            worker.join().unwrap()
        }
        assert!(!self.data.private.load(Ordering::SeqCst));
    }
}

// A loopback-only protocol fixture. It answers one fixed test domain with
// local synthetic data and has no ability to connect to an upstream server.
fn handshake(s: &mut TcpStream) -> std::io::Result<()> {
    let malformed = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut first = [0; 2];
    s.read_exact(&mut first)?;
    if first[0] != 5 {
        return Err(malformed());
    }
    let mut methods = vec![0; usize::from(first[1])];
    s.read_exact(&mut methods)?;
    if !methods.contains(&0) {
        return Err(malformed());
    }
    s.write_all(&[5, 0])?;
    let mut msg = [0; 5];
    s.read_exact(&mut msg)?;
    if msg[..4] != [5, 1, 0, 3] {
        return Err(malformed());
    }
    let mut name = vec![0; usize::from(msg[4])];
    s.read_exact(&mut name)?;
    let mut port = [0; 2];
    s.read_exact(&mut port)?;
    if name.as_slice() != b"download-fixture.invalid" || u16::from_be_bytes(port) != 80 {
        return Err(malformed());
    }
    s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])?;
    Ok(())
}
fn respond(mut socket: TcpStream, data: &State) -> std::io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut raw = Vec::new();
    let mut input = [0u8; 4096];
    while raw.len() < 16384 && !raw.ends_with(b"\r\n\r\n") {
        let n = socket.read(&mut input)?;
        if n == 0 {
            return Ok(());
        }
        raw.extend_from_slice(&input[..n]);
    }
    let raw = String::from_utf8_lossy(&raw);
    let path = raw
        .lines()
        .next()
        .unwrap()
        .split_ascii_whitespace()
        .nth(1)
        .unwrap()
        .to_owned();
    let key = path.rsplit('/').next().unwrap();
    let lower = raw.to_ascii_lowercase();
    if [
        "cookie:",
        "authorization:",
        "referer:",
        "proxy-authorization:",
    ]
    .iter()
    .any(|v| lower.contains(v))
    {
        data.private.store(true, Ordering::SeqCst);
    }
    let range = lower
        .lines()
        .find_map(|line| line.strip_prefix("range: bytes="))
        .and_then(|part| part.split_once('-'))
        .map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
    let if_range = lower
        .lines()
        .find_map(|line| line.strip_prefix("if-range: "))
        .unwrap_or_default()
        .into();
    data.hits.lock().unwrap().push(Hit {
        path: path.clone(),
        range,
        if_range,
    });
    if key == "redirect" {
        return socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://other.invalid/\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
    }
    if key == "denied" {
        return socket.write_all(
            b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        );
    }
    if key == "flaky" && data.flaky.fetch_add(1, Ordering::SeqCst) == 0 {
        return socket
            .write_all(b"HTTP/1.1 503 Offline\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
    }
    if key == "stall" {
        while !data.stop.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(10))
        }
        return Ok(());
    }
    let range = if key == "whole" { None } else { range };
    let (start, end) = range.unwrap_or((0, LEN - 1));
    assert!(start <= end && end < LEN);
    let mut tag = format!("\"v{}\"", data.version.load(Ordering::SeqCst));
    if key == "weak" {
        tag.insert_str(0, "W/")
    }
    let status = if range.is_some() {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let mut header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\nContent-Length: {}\r\nETag: {tag}\r\n",
        end - start + 1
    );
    if range.is_some() {
        let lower = if key == "bad-range" && end != 0 {
            start + 1
        } else {
            start
        };
        header.push_str(&format!("Content-Range: bytes {lower}-{end}/{LEN}\r\n"))
    }
    header.push_str("\r\n");
    socket.write_all(header.as_bytes())?;
    let current = data.active.fetch_add(1, Ordering::SeqCst) + 1;
    data.max.fetch_max(current, Ordering::SeqCst);
    let body = bytes();
    for (index, chunk) in body[start..=end].chunks(4096).enumerate() {
        if socket.write_all(chunk).is_err() {
            break;
        }
        if key == "cut" && end > 0 && index == 0 && data.cut.fetch_add(1, Ordering::SeqCst) == 0 {
            break;
        }
        let delay = data.delay.load(Ordering::SeqCst);
        if delay > 0 && end != 0 {
            thread::sleep(Duration::from_millis(delay as u64))
        }
    }
    data.active.fetch_sub(1, Ordering::SeqCst);
    Ok(())
}

pub fn until(q: &Queue, id: u64, check: impl Fn(&Job) -> bool) -> Job {
    let start = Instant::now();
    loop {
        let job = q.get(S, id).unwrap();
        if check(&job) {
            return job;
        }
        assert!(
            job.phase.active() || job.phase == Phase::Queued,
            "unexpected final state {job:?}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timeout awaiting job, {:?}",
            job
        );
        thread::sleep(Duration::from_millis(10));
    }
}
pub fn terminal(q: &Queue, id: u64) -> Job {
    until(q, id, |j| !j.phase.active() && j.phase != Phase::Queued)
}
pub fn complete(q: &Queue, id: u64) -> Job {
    let j = terminal(q, id);
    assert_eq!(j.phase, Phase::Completed, "{}", j.error);
    assert_eq!(j.received, LEN as u64);
    assert_eq!(j.sha256, sha());
    assert_eq!(std::fs::read(&j.path).unwrap(), bytes());
    j
}
