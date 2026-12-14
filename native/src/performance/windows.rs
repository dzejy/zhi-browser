//! Windows process counters for this application tree. Never open a process
//! merely because a renderer or an integration reported its PID.
use super::*;
use std::{
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::*, Performance::*, ProcessStatus::*, SystemInformation::*,
        Threading::*,
    },
};
fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}
pub(super) fn available() -> Option<(u64, u32)> {
    let mut data = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: Windows writes into one correctly sized, owned output value.
    unsafe {
        (GlobalMemoryStatusEx(&mut data) != 0).then_some((data.ullAvailPhys, data.dwMemoryLoad))
    }
}
fn usage(pid: u32, parent_start: u64, role: Role) -> Option<Process> {
    // SAFETY: no VM reads, writes, termination or thread rights. Every acquired
    // handle is closed by OwnedHandle even when a child exits mid-sample.
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let h = handle.as_raw_handle();
        let (mut start, mut exit, mut system, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if GetProcessTimes(h, &mut start, &mut exit, &mut system, &mut user) == 0
            || ticks(start) < parent_start
            || ticks(exit) != 0
        {
            return None;
        }
        let mut handles = 0;
        let count = (GetProcessHandleCount(h, &mut handles) != 0).then_some(handles);
        let mut mem = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let has = GetProcessMemoryInfo(h, (&raw mut mem).cast(), mem.cb) != 0;
        Some(Process {
            pid,
            role,
            start: ticks(start),
            ticks: ticks(system).saturating_add(ticks(user)),
            handles: count,
            private: has.then_some(mem.PrivateUsage as u64),
            rss: has.then_some(mem.WorkingSetSize as u64),
            cpu: None,
            gpu: None,
        })
    }
}
fn name(entry: &PROCESSENTRY32W) -> String {
    let end = entry
        .szExeFile
        .iter()
        .position(|&v| v == 0)
        .unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase()
}
pub(super) fn snapshot(services: HashMap<u32, Id>, gpu: bool) -> Fallible<Sample> {
    let root = std::process::id();
    let owner = std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.file_name()
                .map(|v| v.to_string_lossy().to_ascii_lowercase())
        })
        .ok_or("无法识别主进程")?;
    let mut nodes = vec![];
    // SAFETY: the snapshot is read-only, PROCESSENTRY32W is initialized with
    // dwSize. Retain only direct relationships for our bundled images.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return Err("无法读取当前进程树".into());
        }
        let h = OwnedHandle::from_raw_handle(snap);
        let mut item = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(h.as_raw_handle(), &mut item);
        while ok != 0 {
            let pid = item.th32ProcessID;
            let parent = item.th32ParentProcessID;
            if pid != root {
                let exe = name(&item);
                if exe == owner
                    || exe == "zhi-bridge.exe"
                    || services.contains_key(&pid) && exe == "mihomo.exe"
                {
                    nodes.push((
                        pid,
                        parent,
                        if exe == owner {
                            Role::Shared
                        } else if exe == "zhi-bridge.exe" {
                            Role::Bridge
                        } else {
                            Role::Service(services[&pid])
                        },
                    ));
                }
            }
            ok = Process32NextW(h.as_raw_handle(), &mut item)
        }
    }
    let mut entries = HashMap::from([(
        root,
        usage(root, 0, Role::Browser).ok_or("主进程资源暂不可读")?,
    )]);
    let mut missed = 0;
    for _ in 0..8 {
        let before = nodes.len();
        nodes.retain(|&(id, parent, role)| {
            let Some(p) = entries.get(&parent) else {
                return true;
            };
            if let Some(item) = usage(id, p.start, role) {
                entries.insert(id, item);
            } else {
                missed += 1
            }
            false
        });
        if nodes.is_empty() || nodes.len() == before {
            break;
        }
    }
    let gpu_ok = gpu && dedicated(&mut entries);
    Ok(Sample {
        time: Instant::now(),
        items: entries,
        missed,
        gpu_ok,
        ram: available(),
    })
}
struct Query(PDH_HQUERY);
impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: owns this successful PdhOpenQueryW result.
        unsafe {
            PdhCloseQuery(self.0);
        }
    }
}
fn dedicated(rows: &mut HashMap<u32, Process>) -> bool {
    // SAFETY: The PDH API returns one self-contained buffer of entries and
    // UTF-16 instance names. Keep it aligned, bound the allocation and check
    // each name pointer before converting. Never retain a system-wide list.
    unsafe {
        let mut q = null_mut();
        if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 {
            return false;
        }
        let q = Query(q);
        let mut counter = null_mut();
        let path = r"\GPU Process Memory(*)\Dedicated Usage"
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        if PdhAddEnglishCounterW(q.0, path.as_ptr(), 0, &mut counter) != 0
            || PdhCollectQueryData(q.0) != 0
        {
            return false;
        }
        let (mut bytes, mut items) = (0, 0);
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut bytes, &mut items, null_mut())
            != PDH_MORE_DATA
            || bytes == 0
            || bytes > 8 * 1024 * 1024
        {
            return false;
        }
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
        let start = buf.as_ptr() as usize;
        let end = start + buf.len() * 8;
        let ptr = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut bytes, &mut items, ptr) != 0
            || items as usize * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() > buf.len() * 8
        {
            return false;
        }
        let mut found = false;
        for value in std::slice::from_raw_parts(ptr, items as usize) {
            if !matches!(
                value.FmtValue.CStatus,
                PDH_CSTATUS_NEW_DATA | PDH_CSTATUS_VALID_DATA
            ) {
                continue;
            }
            let addr = value.szName as usize;
            if addr < start || addr >= end || !addr.is_multiple_of(2) {
                continue;
            }
            let units = std::slice::from_raw_parts(value.szName, ((end - addr) / 2).min(256));
            let Some(n) = units.iter().position(|&c| c == 0) else {
                continue;
            };
            let full = String::from_utf16_lossy(&units[..n]);
            let Some(pid) = full
                .strip_prefix("pid_")
                .and_then(|s| s.split('_').next()?.parse::<u32>().ok())
            else {
                continue;
            };
            if let Some(p) = rows.get_mut(&pid) {
                let size = value.FmtValue.Anonymous.largeValue.max(0) as u64;
                p.gpu = Some(p.gpu.unwrap_or_default().saturating_add(size));
                found = true
            }
        }
        found
    }
}
