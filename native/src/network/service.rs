//! Own the exact process, job and two loopback ports for one policy instance.
//! The browser never inherits the user's Clash flags or changes OS proxy/TUN.
//! The worker owns every blocking operation, including child disposal.
use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command as ChildCommand, Stdio},
};
use windows_sys::Win32::{NetworkManagement::IpHelper::*, System::JobObjects::*};
use zeroize::Zeroizing;

pub(super) const CORE_SHA: &str =
    "f519a3f6647642014554d430b267d6aab56cb516edf51fd2fb1f929c2e85cae6";
fn binary() -> Fallible<PathBuf> {
    let exe = std::env::current_exe()
        .map_err(|_| "无法读取程序目录")?
        .with_file_name("mihomo.exe");
    let mut file = fs::File::open(&exe).map_err(|_| "未找到随包线路服务，可改用本机代理端口")?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(|_| "无法核对线路组件")?;
    if format!("{:x}", hash.finalize()) != CORE_SHA {
        return Err("线路组件与发布清单不符，已停止启动".into());
    }
    Ok(exe)
}
fn process_job() -> Fallible<OwnedHandle> {
    // SAFETY: unnamed private job, non-inheritable by default. Exactly one
    // OwnedHandle closes it. The information struct is valid for this call.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err("创建线路进程组失败".into());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&limits) as u32,
        ) == 0
        {
            return Err("无法设置线路进程回收规则".into());
        }
        Ok(job)
    }
}
struct Instance {
    child: Child,
    _job: OwnedHandle,
    dir: PathBuf,
}
impl Drop for Instance {
    fn drop(&mut self) {
        // Only reap the specific handle returned by spawn. No process-name lookup.
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        for name in ["cache.db", "cache.db.lock", "config.yaml", "Cache.db"] {
            let _ = fs::remove_file(self.dir.join(name));
        }
        let _ = fs::remove_dir(&self.dir);
    }
}
fn spawn(root: &Path, config: &Value, test: bool) -> Fallible<Instance> {
    let path = binary()?;
    let payload = Zeroizing::new(serde_json::to_vec(config).map_err(|_| "配置编码失败")?);
    let job = process_job()?;
    let network = root.join("Network");
    fs::create_dir_all(&network).map_err(|_| "无法建立线路服务目录")?;
    let dir = network.join(source::random()?);
    fs::create_dir(&dir).map_err(|_| "线路工作目录冲突")?;
    let mut cmd = ChildCommand::new(path);
    cmd.current_dir(&dir)
        .env_clear()
        .env("TEMP", &dir)
        .env("TMP", &dir)
        .env("GOMAXPROCS", "2");
    for k in ["SystemRoot", "WINDIR", "SystemDrive"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    if test {
        cmd.arg("-t");
    }
    cmd.arg("-d")
        .arg(&dir)
        .args(["-f", "-"])
        .creation_flags(0x08000000 | 0x4000)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = cmd.spawn().map_err(|_| {
        let _ = fs::remove_dir(&dir);
        "无法启动随包线路组件"
    })?;
    let mut instance = Instance {
        child,
        _job: job,
        dir,
    };
    // SAFETY: both handles are owned and live. Until the job has accepted
    // the process, its stdin is empty; the process cannot parse any policy.
    if unsafe {
        AssignProcessToJobObject(
            instance._job.as_raw_handle(),
            instance.child.as_raw_handle(),
        )
    } == 0
    {
        return Err("无法将线路服务加入本机进程组，未启用".into());
    }
    let mut input = instance.child.stdin.take().ok_or("线路服务未接入")?;
    input
        .write_all(&payload)
        .map_err(|_| "线路服务未读取完整配置")?;
    drop(input);
    Ok(instance)
}
fn owner(port: u16) -> Option<u32> {
    // Query only IPv4 listeners and retain only the requested loopback PID.
    // SAFETY: the call writes at most 'size' bytes to a 32-bit aligned allocation.
    // The reported table is checked before reading any rows, each is six DWORDs.
    let mut size = 0;
    for _ in 0..4 {
        let mut raw = vec![0u32; (size as usize).div_ceil(4).max(64)];
        size = (raw.len() * 4) as u32;
        let code = unsafe {
            GetExtendedTcpTable(
                raw.as_mut_ptr().cast(),
                &mut size,
                0,
                2,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if code == 122 && size < 8 * 1024 * 1024 {
            continue;
        }
        if code != 0 {
            return None;
        }
        let count = raw[0] as usize;
        let stride = std::mem::size_of::<MIB_TCPROW_OWNER_PID>() / 4;
        if stride != 6 || count > (raw.len() - 1) / stride {
            return None;
        }
        return raw[1..]
            .chunks_exact(stride)
            .take(count)
            .find(|v| {
                v[1] == u32::from_ne_bytes([127, 0, 0, 1]) && u16::from_be(v[2] as u16) == port
            })
            .map(|v| v[5]);
    }
    None
}
pub(super) fn reach(address: &str) -> Fallible<u32> {
    if !valid_route(address) {
        return Err("不是合法的本机线路".into());
    }
    let port = address
        .rsplit(':')
        .next()
        .and_then(|v| v.parse::<u16>().ok())
        .ok_or("本机代理端口不可用")?;
    let start = Instant::now();
    let socket = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&socket, Duration::from_millis(900))
        .map_err(|_| "本地端口未响应，未回退直连")?;
    Ok(start.elapsed().as_millis().max(1) as u32)
}
fn free_pair() -> Fallible<(u16, u16)> {
    let bind = || TcpListener::bind(("127.0.0.1", 0)).map_err(|_| "无法分配本机端口");
    let (a, b) = (bind()?, bind()?);
    let port = |listener: &TcpListener| {
        listener
            .local_addr()
            .map(|s| s.port())
            .map_err(|_| "无法核对本机端口")
    };
    Ok((port(&a)?, port(&b)?))
}
struct Controller {
    mixed: u16,
    control: u16,
    bearer: Zeroizing<String>,
}
impl Controller {
    fn new() -> Fallible<Self> {
        let (mixed, control) = free_pair()?;
        Ok(Self {
            mixed,
            control,
            bearer: Zeroizing::new(source::random()?),
        })
    }
    fn config(
        &self,
        proxies: Vec<Value>,
        policy: &Binding,
        primary: &str,
        auto: bool,
    ) -> Fallible<Value> {
        let mut rules = vec![];
        if policy.use_rules {
            for row in &policy.rules {
                if !row.pattern.valid() {
                    return Err("站点规则无效".into());
                }
                let kind = if row.pattern.suffix {
                    "DOMAIN-SUFFIX"
                } else {
                    "DOMAIN"
                };
                let target = match row.output {
                    RouteRule::Proxy => primary,
                    RouteRule::Direct => "DIRECT",
                    RouteRule::Block => "REJECT",
                };
                rules.push(format!("{kind},{},{target}", row.pattern.host))
            }
        }
        rules.push(format!("MATCH,{primary}"));
        let mut groups = vec![];
        if auto {
            if !probe_url(&policy.check_url) {
                return Err("自动选择前请先指定健康检查网址".into());
            }
            let children = proxies
                .iter()
                .map(|n| n["name"].clone())
                .collect::<Vec<_>>();
            groups.push(json!({"name":primary,"type":"url-test","proxies":children,
                "url":policy.check_url,"lazy":false,"interval":600,"timeout":4000,"tolerance":70}));
        }
        Ok(
            json!({"mixed-port":self.mixed,"bind-address":"127.0.0.1","allow-lan":false,"mode":"rule",
            "external-controller":format!("127.0.0.1:{}",self.control),"secret":self.bearer.as_str(),
            "log-level":"silent","tun":{"enable":false},"dns":{"enable":false},"geo-auto-update":false,
            "find-process-mode":"off","profile":{"store-selected":false,"store-fake-ip":false},
            "proxies":proxies,"proxy-groups":groups,"rules":rules}),
        )
    }
    fn bound(&self, process: &Instance) -> bool {
        owner(self.mixed) == Some(process.child.id())
            && owner(self.control) == Some(process.child.id())
    }
    fn api(&self, path: &str, timeout: u64) -> Fallible<Value> {
        let mut r = source::http("", timeout)?
            .get(format!("http://127.0.0.1:{}{path}", self.control))
            .bearer_auth(self.bearer.as_str())
            .send()
            .map_err(|_| "本机控制端未响应")?;
        if !r.status().is_success() {
            return Err(format!("本机控制端返回 {}", r.status().as_u16()));
        }
        let mut bytes = Vec::new();
        std::io::Read::by_ref(&mut r)
            .take(3 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|_| "读取线路状态失败")?;
        serde_json::from_slice(&bytes).map_err(|_| "本机控制端响应无效".into())
    }
    fn launch(&self, root: &Path, config: &Value, cancel: &Cancel) -> Fallible<Instance> {
        let mut p = spawn(root, config, false)?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(9) {
            cancel.check()?;
            if p.child.try_wait().map_err(|_| "进程状态不可用")?.is_some() {
                return Err("随包代理已退出，检查端口与配置".into());
            }
            if self.bound(&p)
                && self
                    .api("/version", 2)
                    .is_ok_and(|v| v["version"].is_string())
            {
                return Ok(p);
            }
            thread::sleep(Duration::from_millis(56))
        }
        Err("端口占用或控制端未能验证，线路保持暂停".into())
    }
}
pub(super) fn validate(root: &Path, proxies: &BTreeMap<Id, Value>, cancel: &Cancel) -> Fallible {
    let controller = Controller::new()?;
    let primary = proxies.first_key_value().ok_or("缺少节点")?.1["name"]
        .as_str()
        .ok_or("节点无效")?;
    let config = controller.config(
        proxies.values().cloned().collect(),
        &Binding::default(),
        primary,
        false,
    )?;
    let mut child = spawn(root, &config, true)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(9) {
        cancel.check()?;
        if let Some(exit) = child.child.try_wait().map_err(|_| "核对配置失败")? {
            return if exit.success() {
                Ok(())
            } else {
                Err("随包服务拒绝新配置，保留原版本".into())
            };
        }
        thread::sleep(Duration::from_millis(46));
    }
    Err("核对配置超时，未覆盖旧节点".into())
}

fn sample(api: &Controller, p: &Instance, auto: bool) -> Fallible<Health> {
    if !api.bound(p) {
        return Err("代理进程或端口已变化，已暂停联网".into());
    }
    let data = api.api("/connections", 2)?;
    let leaf = if auto {
        let status = api.api("/proxies/Auto", 2)?;
        status["now"]
            .as_str()
            .and_then(|s| s.strip_prefix('n')?.parse().ok())
    } else {
        None
    };
    let mut health = Health {
        child: Some(p.child.id()),
        leaf,
        down: number(&data["downloadTotal"]),
        up: number(&data["uploadTotal"]),
        ..Default::default()
    };
    if let Some(rows) = data["connections"].as_array() {
        health.active = rows.len();
        for row in rows.iter().take(128) {
            let Some(host) = row["metadata"]["host"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(chain) = row["chains"].as_array() else {
                continue;
            };
            let label = if chain.iter().any(|v| v == "DIRECT") {
                "直连"
            } else if chain
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s.starts_with('n')))
            {
                "代理"
            } else {
                "未知"
            };
            health.seen.insert(host.to_lowercase(), label.into());
        }
    }
    Ok(health)
}

pub(super) fn serve(
    root: PathBuf,
    env: Id,
    key: Id,
    work: Work,
    cancel: Cancel,
    tx: &mpsc::Sender<Signal>,
) -> Fallible {
    cancel.check()?;
    match work {
        Work::Local(address) => {
            reach(&address)?;
            let port = address
                .rsplit(':')
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or("代理端口无效")?;
            let expected = owner(port);
            cancel.check()?;
            let _ = tx.send(Signal::Listener(
                env,
                key,
                Ok((address.clone(), Health::default())),
            ));
            while cancel.pause(28) {
                if let Some(pid) = expected {
                    if owner(port) != Some(pid) {
                        return Err("本机代理端口的进程已变化，请确认后重试".into());
                    }
                } else {
                    reach(&address)?;
                }
            }
        }
        Work::Service { plan, src } => {
            let (proxies, primary, auto) = match (&plan.choice, src) {
                (Choice::Node(id), Some(source)) => (
                    source::proxies(&root, &source, &[*id])?,
                    format!("n{id}"),
                    false,
                ),
                (Choice::Automatic(id), Some(source)) => {
                    let g = source
                        .current
                        .groups
                        .iter()
                        .find(|g| g.id == *id)
                        .ok_or("策略组已移除")?;
                    (
                        source::proxies(&root, &source, &g.members)?,
                        "Auto".to_string(),
                        true,
                    )
                }
                (Choice::Local(s), None) => {
                    reach(s)?;
                    (vec![source::local(s)?], "n0".to_string(), false)
                }
                _ => return Err("所选订阅、策略组或节点已不可用".into()),
            };
            cancel.check()?;
            let api = Controller::new()?;
            let config = api.config(proxies, &plan, &primary, auto)?;
            let mut p = api.launch(&root, &config, &cancel)?;
            let proxy = format!("http://127.0.0.1:{}", api.mixed);
            reach(&proxy)?;
            let mut last = sample(&api, &p, auto)?;
            cancel.check()?;
            let _ = tx.send(Signal::Listener(env, key, Ok((proxy, last.clone()))));
            let mut beat = 0;
            while cancel.pause(3) {
                if p.child
                    .try_wait()
                    .map_err(|_| "无法核对受控代理状态")?
                    .is_some()
                {
                    return Err("代理服务已退出，其他环境可继续使用。".into());
                }
                beat += 1;
                if beat % 12 != 0 {
                    continue;
                }
                let info = sample(&api, &p, auto)?;
                if last != info {
                    last = info.clone();
                    if tx.send(Signal::Alive(env, key, info)).is_err() {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn test_nodes(
    root: &Path,
    op: Id,
    cancel: &Cancel,
    tx: &mpsc::Sender<Signal>,
    url: &str,
    local: Vec<String>,
    sources: Vec<(Source, Vec<Id>)>,
) -> Fallible {
    let tx_time = |id: String, v: Option<u32>| {
        let _ = tx.send(Signal::Timing(op, id, v));
    };
    for address in local {
        cancel.check()?;
        let latency = if probe_url(url) {
            let start = Instant::now();
            source::http(&address, 6)?
                .get(url)
                .send()
                .ok()
                .filter(|r| r.status().is_success())
                .map(|_| start.elapsed().as_millis().max(1) as u32)
        } else {
            reach(&address).ok()
        };
        tx_time(address, latency);
    }
    if !sources.is_empty() && !probe_url(url) {
        return Err("测速需要指定不含查询的健康检查地址".into());
    }
    for (src, ids) in sources {
        cancel.check()?;
        let controller = Controller::new()?;
        let plan = Binding::default();
        let proxies = source::proxies(root, &src, &ids)?;
        let config = controller.config(proxies, &plan, "REJECT", false)?;
        let instance = controller.launch(root, &config, cancel)?;
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        params
            .append_pair("url", url)
            .append_pair("timeout", "4000");
        let addr = params.finish();
        for &id in &ids {
            cancel.check()?;
            if !controller.bound(&instance) {
                return Err("测速服务中断，请稍后重试".into());
            }
            let out = controller
                .api(&format!("/proxies/n{id}/delay?{addr}"), 5)
                .ok()
                .map(|v| number(&v["delay"]) as u32)
                .filter(|n| *n > 0);
            tx_time(Choice::Node(id).key(), out);
        }
    }
    Ok(())
}
