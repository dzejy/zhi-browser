//! Local-only Windows named pipe. The instance id locates a browser, it is
//! not a grant. Enforce user DACL, verified bridge image and browser approval.
use crate::{
    agent::Shared,
    nonce,
    rpc::{Response, Wire},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io,
    mem::size_of,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::mpsc,
    thread,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::oneshot,
    task::JoinSet,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Pipes::GetNamedPipeClientProcessId,
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
    },
};
const PIPE_LIMIT: usize = 256 * 1024;
const FRAME_LIMIT: usize = 2 * 1024 * 1024;
const TIME: Duration = Duration::from_secs(5);

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle constructors below reject invalid sentinel values and
        // transfer a single owned process, snapshot or token handle to this RAII.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn with_acl(path: &str, first: bool) -> io::Result<NamedPipeServer> {
    // SAFETY: the token belongs to the current process. Variable-length buffers
    // stay aligned and live until the SID is converted. LocalAlloc-owned
    // outputs are released after copying/creating the kernel pipe object.
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Handle(token);
        let mut len = 0u32;
        GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut len);
        if len == 0 || len > 65_536 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) == 0 {
            return Err(io::Error::last_os_error());
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut sid = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut n = 0;
        while *sid.add(n) != 0 {
            n += 1;
        }
        let owner = String::from_utf16_lossy(std::slice::from_raw_parts(sid, n));
        LocalFree(sid.cast());
        let sddl = format!("D:P(A;;GA;;;{owner})\0")
            .encode_utf16()
            .collect::<Vec<_>>();
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut attr = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .out_buffer_size(65536)
            .in_buffer_size(65536)
            .create_with_security_attributes_raw(
                path,
                (&mut attr as *mut SECURITY_ATTRIBUTES).cast(),
            );
        LocalFree(descriptor);
        result
    }
}

fn image(pid: u32) -> io::Result<PathBuf> {
    // SAFETY: OpenProcess is called with query-only rights, returned HANDLE is
    // released by Handle. The capacity supplied to Windows is in UTF-16 units.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = Handle(process);
        let mut buf = vec![0u16; 32768];
        let mut n = buf.len() as u32;
        if QueryFullProcessImageNameW(process.0, 0, buf.as_mut_ptr(), &mut n) == 0 {
            return Err(io::Error::last_os_error());
        }
        use std::os::windows::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_wide(&buf[..n as usize])).canonicalize()
    }
}

fn parent_pid(pid: u32) -> Option<u32> {
    // SAFETY: a ToolHelp snapshot is owned here; PROCESSENTRY32W is initialized
    // as specified by the API. Stop once the local bridge's parent is known.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let snap = Handle(snap);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap.0, &mut entry) == 0 {
            return None;
        }
        loop {
            if entry.th32ProcessID == pid {
                return Some(entry.th32ParentProcessID);
            }
            if Process32NextW(snap.0, &mut entry) == 0 {
                return None;
            }
        }
    }
}

fn verify(pipe: &NamedPipeServer, path: &Path) -> io::Result<(u32, String, [u8; 32])> {
    let mut pid = 0;
    // SAFETY: Tokio owns the open server handle throughout this call and pid
    // points to writable storage. Do not impersonate the client.
    if unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if image(pid)? != path {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let parent = parent_pid(pid)
        .ok_or(io::ErrorKind::PermissionDenied)
        .and_then(|id| image(id).map_err(|_| io::ErrorKind::PermissionDenied))?;
    let process = parent
        .file_name()
        .ok_or(io::ErrorKind::PermissionDenied)?
        .to_string_lossy()
        .into_owned();
    let mut digest = Sha256::new();
    for w in parent.as_os_str().encode_wide() {
        digest.update(w.to_le_bytes());
    }
    Ok((pid, process, digest.finalize().into()))
}

pub(crate) struct Listener {
    pub instance: String,
    stop: oneshot::Sender<()>,
    worker: thread::JoinHandle<()>,
}
impl Listener {
    pub fn start(core: Shared, path: &Path) -> Result<Self, String> {
        let bridge = path
            .canonicalize()
            .map_err(|_| "未找到配套 zhi-bridge.exe，请核对安装目录")?;
        if !bridge.is_file() || bridge.file_name().is_none_or(|s| s != "zhi-bridge.exe") {
            return Err("本机适配器路径不正确".into());
        }
        let instance = format!("{:032x}", nonce()?);
        let pipe_path = format!(r"\\.\pipe\zhi-browser-5-{instance}");
        let (stop, halt) = oneshot::channel();
        let (tx, rx) = mpsc::sync_channel(1);
        let worker =
            thread::Builder::new()
                .name("zhi-local-grants".into())
                .spawn(move || {
                    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    else {
                        return;
                    };
                    runtime.block_on(async move{
                let Ok(first)=with_acl(&pipe_path,true) else{return;};
                if tx.send(()).is_err(){return;}
                let mut current=first;
                let mut jobs=JoinSet::new();
                let mut expiry=tokio::time::interval(Duration::from_millis(200));
                tokio::pin!(halt);
                loop{
                    tokio::select!{
                        biased;
                        _=&mut halt=>break,
                        _=expiry.tick()=>core.lock().unwrap_or_else(|e|e.into_inner()).expire(),
                        _=jobs.join_next(), if !jobs.is_empty()=>{},
                        ready=current.connect()=>{
                            if ready.is_err(){break;}
                            let Ok(next)=with_acl(&pipe_path,false) else{break;};
                            let accepted=std::mem::replace(&mut current,next);
                            if jobs.len()<8{
                                jobs.spawn(session(core.clone(),accepted,bridge.clone()));
                            }
                        }
                    }
                }
                jobs.shutdown().await;
            });
                })
                .map_err(|_| "无法启动本机协作线程")?;
        rx.recv_timeout(Duration::from_secs(3))
            .map_err(|_| "无法建立当前用户专属管道，已关闭协作")?;
        Ok(Self {
            instance,
            stop,
            worker,
        })
    }
    pub fn running(&self) -> bool {
        !self.worker.is_finished()
    }
    pub fn close(self) {
        let _ = self.stop.send(());
        let _ = self.worker.join();
    }
}

struct Peer {
    state: Shared,
    client: u64,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .disconnect(self.client);
    }
}

async fn session(core: Shared, pipe: NamedPipeServer, bridge: PathBuf) -> io::Result<()> {
    let (pid, image, identity) = verify(&pipe, &bridge)?;
    let (reader, mut writer) = tokio::io::split(pipe);
    let mut input = BufReader::new(reader);
    let mut line = Vec::new();
    tokio::time::timeout(TIME, (&mut input).take(512).read_until(b'\n', &mut line)).await??;
    if !line.ends_with(b"\n") {
        return Ok(());
    }
    let hello: Value = serde_json::from_slice(&line)?;
    if hello["kind"] != "connect" || hello["version"] != 1 {
        return Ok(());
    }
    let Some(mut wire) = hello["mode"].as_str().and_then(Wire::new) else {
        return Ok(());
    };
    let client = core
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .connect(pid, image, identity)
        .map_err(io::Error::other)?;
    let _peer = Peer {
        state: core.clone(),
        client,
    };
    line.clear();
    let mut replies = JoinSet::new();
    let mut active = HashMap::new();
    let mut cancelled = HashSet::new();
    let mut eof = false;
    while line.len() <= PIPE_LIMIT {
        let mut limited = (&mut input).take((PIPE_LIMIT + 1 - line.len()) as u64);
        let response = tokio::select! {
            read=limited.read_until(b'\n',&mut line)=>{
                if read?==0 || eof || line.len()>PIPE_LIMIT || !line.ends_with(b"\n"){break;}
                if hello["mode"]=="cli" && line==b"\0\n" {
                    // Half-close: disallow any new input and revoke now, but
                    // let the existing reply tasks deliver their receipts.
                    core.lock().unwrap_or_else(|e|e.into_inner()).release(client);
                    eof=true;
                    line.clear();
                    continue;
                }
                let action=wire.process(&mut core.lock().unwrap_or_else(|e|e.into_inner()),client,&line);
                line.clear();
                match action{
                    Response::Immediate(value)=>Some(value),
                    Response::Silent=>None,
                    Response::Cancel{rpc}=>{
                        if let Some(id)=active.remove(&rpc){cancelled.insert(id);}
                        None
                    },
                    Response::Wait{rpc,pending,read_lease}=>{
                        if replies.len()>=16{break;}
                        let mode=wire;
                        let key=rpc.to_string();
                        let task=replies.spawn(async move{
                            let result=pending.await.unwrap_or_else(|_|Err("本机连接已结束".into()));
                            (rpc,mode,read_lease,result)
                        });
                        active.insert(key,task.id());
                        None
                    }
                }
            },
            ready=replies.join_next_with_id(),if !replies.is_empty()=>{
                let Some(Ok((task,(rpc,mode,read_lease,mut result))))=ready else{break;};
                if cancelled.remove(&task){continue;}
                let key=rpc.to_string();
                if active.get(&key)==Some(&task){active.remove(&key);}
                if result.is_ok() && let Some(lease)=read_lease
                    && !core.lock().unwrap_or_else(|e|e.into_inner()).can_reply(client,&lease) {
                    result=Err("读取授权已撤销，不再提供资料".into());
                }
                Some(mode.tool_result(&rpc,result))
            }
        };
        if let Some(value) = response {
            let mut bytes = serde_json::to_vec(&value)?;
            if bytes.len() >= FRAME_LIMIT {
                break;
            }
            bytes.push(b'\n');
            tokio::time::timeout(TIME, writer.write_all(&bytes)).await??;
        }
    }
    Ok(())
}
