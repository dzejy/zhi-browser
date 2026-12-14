//! Per-revision transport for Chromium's WebSocket fallback. A completed
//! HTTP upgrade is no longer covered by CEF CloseAllConnections. We pin the
//! wire here so a lock, route change or expiration shuts both ends down even
//! if the page and its workers are still alive. No remote management surface.
use super::*;
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use std::{
    collections::HashMap,
    ffi::OsString,
    io,
    mem::size_of,
    net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle},
    },
    sync::{Mutex, MutexGuard},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOL_SOCKET, setsockopt},
    System::{Diagnostics::ToolHelp::*, Threading::*},
};

fn refused() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn connection_owner(local: u16, remote: u16) -> Option<u32> {
    // Read only the owner of this exact IPv4 loopback connection. No names
    // or connection details are logged, exposed to the UI or persisted.
    let mut size = 0u32;
    for _ in 0..4 {
        let mut buf = vec![0u32; (size as usize).div_ceil(4).max(128)];
        size = (buf.len() * 4) as u32;
        // SAFETY: the API accepts a DWORD-aligned caller-owned buffer.
        let rc = unsafe {
            GetExtendedTcpTable(
                buf.as_mut_ptr().cast(),
                &mut size,
                0,
                2,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if rc == 122 && size <= 8 * 1024 * 1024 {
            continue;
        }
        let stride = size_of::<MIB_TCPROW_OWNER_PID>() / 4;
        if rc != 0 || stride != 6 || buf[0] as usize > (buf.len() - 1) / stride {
            return None;
        }
        let ip = u32::from_ne_bytes([127, 0, 0, 1]);
        return buf[1..]
            .chunks_exact(stride)
            .take(buf[0] as usize)
            .find(|r| {
                r[0] == MIB_TCP_STATE_ESTAB as u32
                    && r[1] == ip
                    && r[3] == ip
                    && u16::from_be(r[2] as u16) == local
                    && u16::from_be(r[4] as u16) == remote
            })
            .map(|r| r[5]);
    }
    None
}
fn owned_child(pid: u32) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let root = std::process::id();
    if pid == 0 || pid == root {
        return false;
    }
    // SAFETY: an open process handle stabilises the PID while the toolhelp
    // snapshot, parent and full executable path are checked. Read-only rights.
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return false;
        }
        let proc = OwnedHandle::from_raw_handle(raw);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(proc.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) == 0
            || OsString::from_wide(&path[..len as usize]) != exe.as_os_str()
        {
            return false;
        }
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            return false;
        }
        let snap = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap.as_raw_handle(), &mut entry);
        while ok != 0 {
            if entry.th32ProcessID == pid {
                return entry.th32ParentProcessID == root;
            }
            ok = Process32NextW(snap.as_raw_handle(), &mut entry);
        }
    }
    false
}
#[derive(Default)]
struct State {
    allowed: bool,
    stopped: bool,
    next: u64,
    expires: u64,
    denied: u64,
    active: HashMap<u64, Vec<Socket>>,
}
#[derive(Default)]
struct Connections(Mutex<State>);
impl Connections {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn usable(&self) -> bool {
        let s = self.lock();
        s.allowed && !s.stopped && (s.expires == 0 || now() < s.expires)
    }
    fn stop(&self) {
        let mut s = self.lock();
        s.stopped = true;
        s.allowed = false;
        for (_, pair) in s.active.drain() {
            for socket in pair {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
    fn track(self: &Arc<Self>, socket: &TcpStream) -> io::Result<Link> {
        let mut s = self.lock();
        if s.stopped || !s.allowed || s.active.len() >= 128 {
            return Err(refused());
        }
        s.next += 1;
        let id = s.next;
        s.active
            .insert(id, vec![SockRef::from(socket).try_clone()?]);
        Ok(Link {
            state: self.clone(),
            id,
        })
    }
}
struct Link {
    state: Arc<Connections>,
    id: u64,
}
impl Link {
    fn upstream(&self, socket: &TcpStream) -> io::Result<()> {
        let mut s = self.state.lock();
        let record = s.active.get_mut(&self.id).ok_or_else(refused)?;
        record.push(SockRef::from(socket).try_clone()?);
        Ok(())
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        self.state.lock().active.remove(&self.id);
    }
}
#[derive(Clone, Copy, Debug)]
enum Line {
    Direct,
    Http(u16),
    Socks(u16),
}
impl Line {
    fn parse(s: &str) -> io::Result<Self> {
        if s.is_empty() {
            return Ok(Self::Direct);
        }
        if !valid_route(s) || s == "pause" {
            return Err(refused());
        }
        let port = s
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .ok_or_else(invalid)?;
        if s.starts_with("http://") {
            Ok(Self::Http(port))
        } else {
            Ok(Self::Socks(port))
        }
    }
}
struct Destination {
    host: String,
    port: u16,
    encoded: Vec<u8>,
}
impl Destination {
    fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}
fn hostname(value: &[u8]) -> io::Result<String> {
    if value.is_empty()
        || value.len() > 254
        || !value
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
    {
        return Err(invalid());
    }
    let name = std::str::from_utf8(value).map_err(|_| invalid())?;
    if name
        .trim_end_matches('.')
        .split('.')
        .any(|part| part.is_empty() || part.len() > 63)
    {
        return Err(invalid());
    }
    Ok(name.to_owned())
}
async fn address(socket: &mut TcpStream, kind: u8) -> io::Result<(String, Vec<u8>)> {
    let mut buf = vec![kind];
    let host = match kind {
        1 => {
            let mut raw = [0u8; 4];
            socket.read_exact(&mut raw).await?;
            buf.extend_from_slice(&raw);
            Ipv4Addr::from(raw).to_string()
        }
        4 => {
            let mut raw = [0u8; 16];
            socket.read_exact(&mut raw).await?;
            buf.extend_from_slice(&raw);
            Ipv6Addr::from(raw).to_string()
        }
        3 => {
            let size = socket.read_u8().await?;
            let mut raw = vec![0; size as usize];
            socket.read_exact(&mut raw).await?;
            buf.push(size);
            buf.extend_from_slice(&raw);
            hostname(&raw)?
        }
        _ => return Err(invalid()),
    };
    Ok((host, buf))
}
async fn destination(socket: &mut TcpStream) -> io::Result<Destination> {
    let mut hello = [0u8; 2];
    socket.read_exact(&mut hello).await?;
    if hello != [5, 1] || socket.read_u8().await? != 0 {
        return Err(refused());
    }
    socket.write_all(&[5, 0]).await?;
    let mut action = [0u8; 4];
    socket.read_exact(&mut action).await?;
    if action[..3] != [5, 1, 0] {
        return Err(refused());
    }
    let (host, mut encoded) = address(socket, action[3]).await?;
    let port = socket.read_u16().await?;
    if port == 0 {
        return Err(invalid());
    }
    encoded.extend_from_slice(&port.to_be_bytes());
    Ok(Destination {
        host,
        port,
        encoded,
    })
}
async fn through_http(socket: &mut TcpStream, target: &Destination) -> io::Result<()> {
    let name = target.authority();
    let header = format!("CONNECT {name} HTTP/1.1\r\nHost: {name}\r\n\r\n");
    socket.write_all(header.as_bytes()).await?;
    let mut response = Vec::with_capacity(256);
    while response.len() < 8192 {
        response.push(socket.read_u8().await?);
        if response.ends_with(b"\r\n\r\n") {
            let Some(line) = response.split(|c| *c == b'\r').next() else {
                return Err(invalid());
            };
            let mut parts = line.split(|c| *c == b' ');
            if matches!(parts.next(), Some(b"HTTP/1.1" | b"HTTP/1.0"))
                && parts.next() == Some(b"200")
            {
                return Ok(());
            }
            return Err(refused());
        }
    }
    Err(invalid())
}
async fn through_socks(socket: &mut TcpStream, target: &Destination) -> io::Result<()> {
    socket.write_all(&[5, 1, 0]).await?;
    let mut response = [0u8; 4];
    socket.read_exact(&mut response[..2]).await?;
    if response[..2] != [5, 0] {
        return Err(refused());
    }
    let mut request = vec![5, 1, 0];
    request.extend_from_slice(&target.encoded);
    socket.write_all(&request).await?;
    socket.read_exact(&mut response).await?;
    if response[..3] != [5, 0, 0] {
        return Err(refused());
    }
    address(socket, response[3]).await?;
    socket.read_u16().await?;
    Ok(())
}
async fn establish(peer: &mut TcpStream, line: Line, lease: &Link, windows: Option<&system::Settings>) -> io::Result<TcpStream> {
    let target = destination(peer).await?;
    let line = if windows.is_some_and(|s| s.bypass(&target.host, target.port)) { Line::Direct } else { line };
    if !lease.state.usable() {
        return Err(refused());
    }
    let mut socket = match line {
        Line::Direct => TcpStream::connect((target.host.as_str(), target.port)).await?,
        Line::Http(port) | Line::Socks(port) => {
            TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?
        }
    };
    lease.upstream(&socket)?;
    match line {
        Line::Direct => {}
        Line::Http(_) => through_http(&mut socket, &target).await?,
        Line::Socks(_) => through_socks(&mut socket, &target).await?,
    }
    if !lease.state.usable() {
        return Err(refused());
    }
    socket.set_nodelay(true)?;
    peer.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    Ok(socket)
}
async fn serve(
    mut peer: TcpStream,
    source: SocketAddr,
    port: u16,
    line: Line,
    windows: Option<Arc<system::Settings>>,
    state: Arc<Connections>,
) -> io::Result<()> {
    if !source.ip().is_loopback() {
        return Err(refused());
    }
    let check = move || {
        let Some(pid) = connection_owner(source.port(), port) else {
            return false;
        };
        owned_child(pid) && connection_owner(source.port(), port) == Some(pid)
    };
    if !tokio::task::spawn_blocking(check).await.unwrap_or(false) {
        state.lock().denied += 1;
        return Err(refused());
    }
    // Chromium may connect between applying the preference and our next UI
    // tick. Never release traffic until that exact revision is acknowledged.
    for _ in 0..80 {
        if state.usable() {
            break;
        }
        if state.lock().stopped {
            return Err(refused());
        }
        sleep(Duration::from_millis(10)).await
    }
    if !state.usable() {
        return Err(refused());
    }
    let lease = state.track(&peer)?;
    peer.set_nodelay(true)?;
    let mut socket = timeout(Duration::from_secs(10), establish(&mut peer, line, &lease, windows.as_deref())).await??;
    copy_bidirectional(&mut peer, &mut socket).await?;
    Ok(())
}

pub(super) struct Gate {
    pub(super) revision: u64,
    pub(super) port: u16,
    state: Arc<Connections>,
    worker: JoinHandle<()>,
}
impl Gate {
    pub(super) fn bind(
        executor: &Runtime,
        revision: u64,
        proxy: &str,
        expires: u64,
        windows: Option<system::Settings>,
    ) -> io::Result<Self> {
        let windows = windows.map(Arc::new);
        let line = Line::parse(proxy)?;
        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        let enabled = 1i32;
        // SAFETY: socket is live and the option contains exactly one int.
        if unsafe {
            setsockopt(
                socket.as_raw_socket() as usize,
                SOL_SOCKET,
                SO_EXCLUSIVEADDRUSE,
                (&enabled as *const i32).cast(),
                size_of::<i32>() as i32,
            )
        } != 0
        {
            return Err(refused());
        }
        socket.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())?;
        socket.listen(48)?;
        socket.set_nonblocking(true)?;
        let listen = {
            let _guard = executor.enter();
            TcpListener::from_std(socket.into())?
        };
        let port = listen.local_addr()?.port();
        let state = Arc::new(Connections::default());
        state.lock().expires = expires;
        let held = state.clone();
        let worker=executor.spawn(async move{
            let mut jobs=JoinSet::new();
            let ttl=async{
                if expires==0{std::future::pending::<()>().await}
                while now()<expires{sleep(Duration::from_millis(expires.saturating_sub(now()).clamp(1,1000))).await}
            };
            tokio::pin!(ttl);
            loop{
                tokio::select!{
                    _=&mut ttl=>break,
                    _=jobs.join_next(), if !jobs.is_empty()=>{},
                    entry=listen.accept()=>{
                        match entry{
                            Ok((peer,source)) if jobs.len()<128=>{
                                jobs.spawn(serve(peer,source,port,line,windows.clone(),held.clone()));
                            }
                            Ok(_)=>{}
                            Err(e) if matches!(e.kind(),io::ErrorKind::ConnectionReset|io::ErrorKind::ConnectionAborted|io::ErrorKind::Interrupted)=>{}
                            Err(_)=>break
                        }
                    }
                }
            }
            held.stop();
        });
        Ok(Self {
            revision,
            port,
            state,
            worker,
        })
    }
    pub(super) fn apply(&self, revision: u64, port: u64) -> bool {
        let mut state = self.state.lock();
        if state.stopped
            || self.worker.is_finished()
            || revision != self.revision
            || port != u64::from(self.port)
            || state.expires != 0 && now() >= state.expires
        {
            return false;
        }
        state.allowed = true;
        true
    }
    pub(super) fn failed(&self) -> bool {
        self.worker.is_finished()
    }
    #[cfg(feature = "qa")]
    pub(super) fn metrics(&self) -> (usize, u64) {
        let state = self.state.lock();
        (state.active.len(), state.denied)
    }
}
impl Drop for Gate {
    fn drop(&mut self) {
        self.state.stop();
        self.worker.abort();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn target_and_policy_do_not_fall_back() {
        assert!(matches!(Line::parse(""), Ok(Line::Direct)));
        assert!(matches!(
            Line::parse("http://127.0.0.1:3451"),
            Ok(Line::Http(3451))
        ));
        assert!(matches!(
            Line::parse("socks5://127.0.0.1:3051"),
            Ok(Line::Socks(3051))
        ));
        for bad in [
            "pause",
            "http://other.test:45",
            "localhost",
            "socks5://127.0.0.1:0",
        ] {
            assert!(Line::parse(bad).is_err())
        }
        for bad in ["", " test", "test.local:445", "foo\r\nx:", "a..b", "a@b"] {
            assert!(hostname(bad.as_bytes()).is_err())
        }
        assert_eq!(hostname(b"example.org").unwrap(), "example.org");
    }
    #[test]
    fn port_is_private_and_local_clients_have_no_authority() {
        use std::io::{Read, Write};
        let rt = tokio::runtime::Runtime::new().unwrap();
        let gate = Gate::bind(&rt, 25, "", 0, None).unwrap();
        let port = gate.port;
        let h = (Ipv4Addr::LOCALHOST, port);
        assert!(std::net::TcpListener::bind(h).is_err());
        assert!(!gate.apply(24, port as u64) && !gate.apply(25, 0));
        assert!(!gate.state.usable());
        assert!(gate.apply(25, port as u64));
        let mut client = std::net::TcpStream::connect(h).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let _ = client.write_all(&[5, 1, 0]);
        let mut buf = [0u8; 2];
        assert!(!matches!(client.read(&mut buf),Ok(n) if n>0));
        assert_eq!(gate.state.lock().denied, 1);
        let state = gate.state.clone();
        drop(gate);
        assert!(!state.usable())
    }
    #[tokio::test]
    async fn closing_route_ends_both_established_streams() {
        let link = Arc::new(Connections::default());
        link.lock().allowed = true;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let h = listener.local_addr().unwrap();
        let mut a = TcpStream::connect(h).await.unwrap();
        let (incoming, _) = listener.accept().await.unwrap();
        let mut b = TcpStream::connect(h).await.unwrap();
        let (outgoing, _) = listener.accept().await.unwrap();
        let permit = link.track(&incoming).unwrap();
        permit.upstream(&outgoing).unwrap();
        assert_eq!(link.lock().active.len(), 1);
        link.stop();
        for s in [&mut a, &mut b] {
            let mut one = [0u8; 1];
            assert!(!matches!(
                timeout(Duration::from_secs(2), s.read(&mut one))
                    .await
                    .unwrap(),
                Ok(1)
            ));
        }
        assert!(link.track(&incoming).is_err() && link.lock().active.is_empty())
    }
    #[test]
    fn deadline_has_its_own_timer() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let gate = Gate::bind(&rt, 1, "", now() + 100, None).unwrap();
        assert!(gate.apply(1, u64::from(gate.port)));
        for _ in 0..50 {
            if gate.failed() {
                break;
            }
            thread::sleep(Duration::from_millis(20))
        }
        assert!(gate.failed() && !gate.state.usable() && !gate.apply(1, u64::from(gate.port)))
    }
}
