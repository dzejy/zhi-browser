//! Versioned, typed boundary to the sandboxed Windows CEF host.
//! Only the application thread owns a Host. Callbacks are copied, never borrowed.
use serde::{Deserialize, Serialize};
use std::{marker::PhantomData, path::Path, rc::Rc};

const ABI: u32 = 4;
const MAX_INPUT: usize = 4 * 1024 * 1024;
const MAX_EVENT: usize = 32 * 1024 * 1024;

/// Constructed by the Windows CEF bridge on entry to the browser process.
#[repr(C)]
pub struct Api {
    abi: u32,
    start: unsafe extern "C" fn(*const u16, usize, *const u16, usize, u32) -> i32,
    send: unsafe extern "C" fn(*const u8, usize) -> i32,
    poll: unsafe extern "C" fn(*mut u8, usize) -> usize,
    shutdown: unsafe extern "C" fn() -> i32,
    companion: unsafe extern "C" fn(
        *const u16,
        usize,
        *const u16,
        usize,
        u32,
        bool,
        *const u8,
        usize,
    ) -> i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    /// HWND of the host, in the browser process.
    pub parent: isize,
    /// Physical client pixels of parent, not DIPs.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Back,
    Forward,
    Reload,
    HardReload,
    Stop,
    Focus,
    Blur,
    Print,
    Source,
    DevTools,
    ExitFullscreen,
    Mute,
    Unmute,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    StopFind,
    Save,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadAction {
    Pause,
    Resume,
    Cancel,
}

/// Content settings are only queried or reduced for the current top origin.
/// Only a separate Chromium prompt can grant access.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SiteSetting {
    Notifications,
    Camera,
    Microphone,
    PanTilt,
    Clipboard,
    Downloads,
    Midi,
    LocalFonts,
    Idle,
    Windows,
    Keyboard,
    Pointer,
    LocalNetwork,
    Loopback,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SiteSettingValue {
    Allow,
    Block,
    Ask,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SiteSettingChange {
    pub kind: SiteSetting,
    pub previous: SiteSettingValue,
    /// true writes BLOCK, false can only restore a verified ASK default.
    pub block: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PageAction {
    /// Returns visible page text, heading/table/link data and current selection.
    Capture,
    Locate {
        text: String,
        scroll: i32,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    Observe,
    QueueRead {
        observe: bool,
    },
    Fill {
        element: String,
        text: String,
    },
    Click {
        element: String,
    },
    Screenshot {
        full: bool,
    },
    /// Physical pixels relative to the current web viewport, never the desktop.
    Region {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    /// A local user action only. No HTML, selectors, model code or Agent writes.
    TranslateScan {
        selection: bool,
    },
    TranslateApply {
        batch: String,
        values: Vec<(String, String)>,
        bilingual: bool,
    },
    TranslateRestore,
    Dark {
        enabled: bool,
    },
    Media {
        volume: f64,
        rate: f64,
    },
    MediaPrefs {
        volume: f64,
        rate: f64,
        subtitle: i16,
    },
    MediaPosition {
        index: u16,
        duration: u32,
        position: u32,
    },
    PictureInPicture,
    Playback {
        command: Player,
    },
    Tune {
        font: String,
        size: u16,
        width: u16,
        hidden: Vec<String>,
        preview: String,
    },
    Pick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Player {
    Play,
    Pause,
    Captions,
    CaptionNext,
    Inspect,
    Next,
    Earlier,
    Later,
    PauseOthers,
    Reset,
    Follow,
    Return,
}

/// Inert extension block list. The CEF IO thread never calls package code or
/// exposes request data to it. Origin deadlines are decimal UTC milliseconds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubresourceRule {
    pub owner: String,
    pub blocked: Vec<String>,
    pub until: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Only the two approved built-in catalogue IDs can be opened here.
    NativePanel {
        tab: u64,
        env: u64,
        index: u8,
        show: bool,
        toggle: bool,
        doc: u64,
    },
    /// Home is drawn by GPUI, so the panel has no underlying web document.
    HomePanel {
        window: u64,
        tab: u64,
        env: u64,
        index: u8,
        view: Viewport,
        toggle: bool,
        elegant: bool,
    },
    /// Initialize the request context and confirm its route without a page.
    /// A paused context acknowledges applied=true, ready=false.
    Prepare {
        env: u64,
        private: bool,
        revision: u64,
        proxy: String,
        /// Windows exceptions are scheme-limited so upgraded sockets cannot skip the gate.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        web_bypass: String,
        /// Revision-owned loopback SOCKS5 gate for upgrade connections.
        /// Zero is valid only for pause and the isolated engine probe.
        #[serde(default)]
        socket_port: u16,
    },
    /// Reuse a prepared route, matching the identity, revision and proxy.
    /// A proxy must be supplied even for direct browsing (empty proxy).
    Open {
        tab: u64,
        env: u64,
        private: bool,
        revision: u64,
        proxy: String,
        url: String,
        viewport: Viewport,
        osr: bool,
    },
    /// Legacy pause and standalone probe command. Use Prepare to go online.
    Route {
        env: u64,
        revision: u64,
        proxy: String,
    },
    Place {
        tab: u64,
        viewport: Viewport,
    },
    /// Switch two live, unobstructed pages occupying the same physical slot.
    /// The outgoing page loses input before the incoming one can receive it.
    /// For other layouts or a new page, use Place and Cuts as usual.
    Swap {
        from: u64,
        to: u64,
        viewport: Viewport,
    },
    /// Safely detach all visible and hidden surfaces before closing the GPUI
    /// parent. Wait for parked{ok:true} and reattach via Place at the new site.
    Park {
        parent: isize,
        request: u64,
    },
    /// [left, top, width, height, corner radius], all in physical pixels.
    Cuts {
        tab: u64,
        blocked: bool,
        holes: Vec<[i32; 5]>,
    },
    /// The complete untrimmed panel rect in the viewport's physical client
    /// coordinates. Negative x/y preserve off-screen rounded corners.
    Cut {
        tab: u64,
        blocked: bool,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        radius: i32,
    },
    /// Coordinates relative to the viewport, in physical pixels.
    /// blocked=true disables every input to this page until explicit release.
    Clip {
        tab: u64,
        blocked: bool,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    /// Domain suffixes only, e.g. "ads.example". Empty lists disable filtering.
    Filter {
        env: u64,
        blocked: Vec<String>,
        exceptions: Vec<String>,
        /// Allowed destinations. These never exempt the initiator's other requests.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        resource_exceptions: Vec<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        expressions: String,
    },
    ScopedFilter {
        env: u64,
        blocked: Vec<String>,
        exceptions: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        resource_exceptions: Vec<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        expressions: String,
        rules: Vec<SubresourceRule>,
    },
    /// Only the current environment's cookie jar and/or HTTP cache.
    Clear {
        env: u64,
        #[serde(default)]
        request: u64,
        cookies: bool,
        cache: bool,
    },
    Privacy {
        env: u64,
        third_party: Option<bool>,
        english: Option<bool>,
    },
    /// A native menu explicitly enables gestures for one browser, off by default.
    Gestures {
        tab: u64,
        enabled: bool,
    },
    /// Per-tab options for trusted page interactions. The ordinary link
    /// context menu stays available independently of the Alt-click setting.
    PeekMode {
        tab: u64,
        alt_click: bool,
        escape: bool,
        elegant: bool,
        menu: Vec<u8>,
    },
    /// Canonical lowercase chords. Empty restores built-in defaults. Any
    /// nonempty list replaces them. Unmodified printable keys stay in CEF.
    Shortcuts {
        tab: u64,
        keys: Vec<String>,
    },
    /// A user-selected document, never an address supplied by web content.
    Preview {
        parent: isize,
        path: String,
        request: u64,
    },
    /// Isolated extension UI, never loaded into a website or Agent realm.
    /// No machine path, website origin, account or extension management API.
    Addon {
        request: u64,
        parent: isize,
        options: bool,
        elegant: bool,
        persist: bool,
        extension_id: String,
        html: String,
        files: std::collections::BTreeMap<String, String>,
        worker: Option<String>,
        manifest: serde_json::Value,
        messages: std::collections::BTreeMap<String, String>,
        values: serde_json::Value,
    },
    CloseAddon {
        request: u64,
    },
    SavePdf {
        tab: u64,
        doc: u64,
        path: String,
        request: u64,
    },
    ClearOrigin {
        tab: u64,
        doc: u64,
        request: u64,
        origin: String,
        cookies: bool,
        data: bool,
    },
    /// Only the outer encrypted record crosses the Rust ABI. No plaintext,
    /// user-controlled selector or executable expression is accepted here.
    Credential {
        tab: u64,
        env: u64,
        doc: u64,
        request: u64,
        origin: String,
        sealed: String,
    },
    /// Local application only, after explicit user consent for the exact
    /// scheme/host/port. This is deliberately not a PageAction or Agent tool.
    SiteScript {
        tab: u64,
        doc: u64,
        request: u64,
        origin: String,
        url: String,
        script: String,
        style: String,
    },
    /// The UI must check the stored content hash and the explicit grant on
    /// every run. The isolated result may only update this item's private store.
    Package {
        tab: u64,
        doc: u64,
        request: u64,
        origin: String,
        url: String,
        script: String,
        style: String,
        grants: Vec<String>,
        values: serde_json::Value,
        manifest: Option<serde_json::Value>,
        messages: std::collections::BTreeMap<String, String>,
    },
    Permission {
        tab: u64,
        doc: u64,
        request: u64,
        allow: bool,
    },
    /// Private browser settings never pass through the page/Agent command set.
    PermissionState {
        tab: u64,
        doc: u64,
        request: u64,
        origin: String,
        change: Option<SiteSettingChange>,
    },
    Navigate {
        tab: u64,
        url: String,
    },
    Act {
        tab: u64,
        action: Action,
    },
    Zoom {
        tab: u64,
        percent: u32,
    },
    Find {
        tab: u64,
        text: String,
        forward: bool,
        match_case: bool,
        next: bool,
    },
    /// doc is the token from 'document'. lease=0 only for local human actions.
    Page {
        tab: u64,
        doc: u64,
        request: u64,
        lease: u64,
        action: PageAction,
    },
    /// A zero lease revokes control. A non-zero lease is local, never page-defined.
    Grant {
        tab: u64,
        doc: u64,
        lease: u64,
        ttl_ms: u32,
        write: bool,
    },
    Download {
        tab: u64,
        id: u32,
        action: DownloadAction,
    },
    /// Replace this tab's list of active, host-managed URLs. Never send URLs,
    /// profile names, filenames or another workspace's queue to Chromium.
    DownloadBlock {
        tab: u64,
        env: u64,
        sha256: Vec<String>,
    },
    /// Only a hidden replayable GET may sleep. Wait for suspend{closing}
    /// followed by closed before recording a successful sleep or archive.
    Suspend {
        tab: u64,
        doc: u64,
        request: u64,
    },
    Close {
        tab: u64,
    },
    /// Release the context when the last private view closes.
    Release {
        env: u64,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Event {
    #[serde(deserialize_with = "id")]
    pub tab: u64,
    #[serde(deserialize_with = "id")]
    pub env: u64,
    #[serde(deserialize_with = "id")]
    pub doc: u64,
    #[serde(deserialize_with = "id")]
    pub request: u64,
    pub kind: String,
    pub data: serde_json::Value,
}

// CEF's integer type is signed 32-bit. Keep opaque identities as decimal
// strings on the C ABI, including HWNDs and 64-bit operation identifiers.
fn id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    String::deserialize(d)?
        .parse()
        .map_err(serde::de::Error::custom)
}

fn encode(cmd: Command) -> Result<Vec<u8>, String> {
    let mut v = serde_json::to_value(cmd).map_err(|e| e.to_string())?;
    for key in [
        "tab", "env", "doc", "lease", "request", "revision", "parent", "window", "from", "to",
    ] {
        if let Some(value) = v.get_mut(key) {
            *value = value.to_string().into();
        }
    }
    for key in ["viewport", "view"] {
        if let Some(parent) = v.get_mut(key).and_then(|v| v.get_mut("parent")) {
            *parent = parent.to_string().into();
        }
    }
    let bytes = serde_json::to_vec(&v).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_INPUT {
        return Err("网页操作超过大小限制".to_owned());
    }
    Ok(bytes)
}

pub struct Host {
    api: &'static Api,
    running: bool,
    buffer: Vec<u8>,
    _thread_only: PhantomData<Rc<()>>,
}

#[derive(Clone, Debug)]
pub struct StartError {
    pub code: i32,
    pub message: String,
}
impl StartError {
    pub const PROFILE_IN_USE: i32 = 21;
    pub const PROCESS_NOTIFIED: i32 = 24;
    fn invalid(message: &str) -> Self {
        Self {
            code: -1,
            message: message.to_owned(),
        }
    }
}
impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for StartError {}

impl Host {
    /// # Safety
    /// api must be the valid, process-lifetime pointer passed to zhi_run by
    /// the matching CEF bootstrap. Call once on the browser main thread.
    pub unsafe fn start(api: *const Api, profile_root: &Path) -> Result<Self, String> {
        // SAFETY: the caller contract is identical to start_code.
        unsafe { Self::start_code(api, profile_root) }.map_err(|e| e.message)
    }

    /// Exposes the CEF process singleton result separately from message text.
    /// # Safety
    /// Same lifetime, one-shot and thread requirements as Host::start.
    pub unsafe fn start_code(api: *const Api, profile_root: &Path) -> Result<Self, StartError> {
        unsafe { Self::start_with_extensions(api, profile_root, [None, None]) }
    }

    /// # Safety
    /// Same requirements as start_code. Only pass directories expanded from
    /// authenticated, explicitly approved packages. Keep them alive until shutdown.
    pub unsafe fn start_with_extensions(
        api: *const Api,
        profile_root: &Path,
        extensions: [Option<&Path>; 2],
    ) -> Result<Self, StartError> {
        // SAFETY: caller guarantees the bridge table's provenance and lifetime.
        let api = unsafe { api.as_ref() }.ok_or_else(|| StartError::invalid("缺少 CEF 宿主"))?;
        if api.abi != ABI {
            return Err(StartError::invalid("CEF 宿主接口版本不匹配"));
        }
        let path = profile_root
            .to_str()
            .filter(|p| !p.contains('\0') && profile_root.is_absolute())
            .ok_or_else(|| StartError::invalid("CEF 需独立的绝对资料路径"))?;
        let root: Vec<u16> = path.encode_utf16().collect();
        let mut mask = 0;
        let mut folders = Vec::new();
        for (index, folder) in extensions.iter().enumerate() {
            if let Some(folder) = folder {
                let name = folder.to_str()
                    .filter(|name| folder.is_absolute() && !name.contains(['\0', ',', '"']))
                    .ok_or_else(|| StartError::invalid("扩展目录路径无效"))?;
                folders.push(name);
                mask |= 1u32 << index;
            }
        }
        let paths: Vec<u16> = folders.join(",").encode_utf16().collect();
        // The entry point copies both strings synchronously.
        let status = unsafe { (api.start)(root.as_ptr(), root.len(), paths.as_ptr(), paths.len(), mask) };
        if status != 0 {
            return Err(StartError {
                code: status,
                message: match status {
                    StartError::PROCESS_NOTIFIED => "已通知正在运行的窗口".to_owned(),
                    StartError::PROFILE_IN_USE => "此份资料正在使用中".to_owned(),
                    -5 => "网页工作目录不可用，请检查本地资料目录及其权限".to_owned(),
                    _ => format!("CEF 启动失败，错误码 {status}"),
                },
            });
        }
        Ok(Self {
            api,
            running: true,
            buffer: vec![0; 4096],
            _thread_only: PhantomData,
        })
    }

    /// Success only means enqueued. Observe actual outcomes through poll().
    pub fn send(&self, command: Command) -> Result<(), String> {
        if !self.running {
            return Err("网页服务已关闭".to_owned());
        }
        let bytes = encode(command)?;
        // SAFETY: the bridge copies bytes before returning, even when queued.
        let status = unsafe { (self.api.send)(bytes.as_ptr(), bytes.len()) };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("网页操作未受理，错误码 {status}"))
        }
    }

    pub fn poll(&mut self) -> Option<Event> {
        if !self.running {
            return None;
        }
        loop {
            // SAFETY: poll never writes more than the supplied buffer and
            // returns the required capacity without dequeuing when too small.
            let n = unsafe { (self.api.poll)(self.buffer.as_mut_ptr(), self.buffer.len()) };
            if n == 0 {
                return None;
            }
            if n > MAX_EVENT {
                return Some(self.error("网页回调超过大小限制"));
            }
            if n > self.buffer.len() {
                self.buffer.resize(n, 0);
                continue;
            }
            let event = serde_json::from_slice(&self.buffer[..n])
                .unwrap_or_else(|_| self.error("网页回调格式无效"));
            if self.buffer.len() > 256 * 1024 {
                self.buffer = vec![0; 4096];
            }
            return Some(event);
        }
    }

    fn error(&self, message: &str) -> Event {
        Event {
            tab: 0,
            env: 0,
            doc: 0,
            request: 0,
            kind: "error".into(),
            data: serde_json::json!({"message":message}),
        }
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        if !self.running {
            return Ok(());
        }
        self.running = false;
        // SAFETY: no ownership transfer, invoked once on the main thread.
        let status = unsafe { (self.api.shutdown)() };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("CEF 关闭未完成，错误码 {status}"))
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_width_identifiers() {
        let b = encode(Command::Page {
            tab: u64::MAX,
            doc: u64::MAX - 1,
            request: 9,
            lease: 2,
            action: PageAction::Locate {
                text: "北京🙂".into(),
                scroll: 100,
            },
        })
        .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(v["tab"], u64::MAX.to_string());
        assert_eq!(v["action"]["text"], "北京🙂");
        assert_eq!(v["action"]["scroll"], 100);
        let e:Event=serde_json::from_str(r#"{"tab":"18446744073709551615","env":"2","doc":"3","request":"9","kind":"closed","data":{}}"#).unwrap();
        assert_eq!(e.tab, u64::MAX);
    }

    #[test]
    fn page_action_cannot_reach_script_or_settings() {
        for op in [
            "site_script",
            "package",
            "credential",
            "clear_origin",
            "prepare",
            "preview",
            "addon",
            "close_addon",
            "scoped_filter",
            "permission_state",
            "download_block",
            "save_pdf",
            "park",
            "cuts",
            "suspend",
            "peek_mode",
            "shortcuts",
            "grant",
            "route",
            "clear",
            "evaluate",
            "download",
        ] {
            let attempted = serde_json::json!({
                "cmd":"page","doc":1,"tab":1,"request":1,"lease":1,
                "action":{"op":op,"script":"ignored"}
            });
            assert!(serde_json::from_value::<Command>(attempted).is_err());
        }
    }

    #[test]
    fn content_settings_are_strict_and_never_page_actions() {
        let change = serde_json::json!({"kind":"pan_tilt","previous":"ask","block":true});
        let mut settings = serde_json::json!({"cmd":"permission_state","tab":17,"doc":2,
            "request":72,"origin":"https://example.test","change":change});
        let cmd: Command = serde_json::from_value(settings.clone()).unwrap();
        let encoded: serde_json::Value = serde_json::from_slice(&encode(cmd).unwrap()).unwrap();
        assert_eq!(encoded["change"], change);
        assert_eq!(encoded["request"], "72");
        settings["change"]["kind"] = serde_json::json!("unknown");
        assert!(serde_json::from_value::<Command>(settings).is_err());
        let page = serde_json::json!({"op":"permission_state","origin":"https://example.test","change":change});
        assert!(serde_json::from_value::<PageAction>(page).is_err());
    }

    #[test]
    fn filter_commands_keep_site_and_destination_exceptions_separate() {
        for kind in ["filter", "scoped_filter"] {
            let mut input = serde_json::json!({
                "cmd":kind,"env":71,"blocked":["blocked.example"],"exceptions":["web.example"]
            });
            if kind == "scoped_filter" {
                input["rules"] = serde_json::json!([]);
            }
            let parsed: Command = serde_json::from_value(input.clone()).unwrap();
            let wire: serde_json::Value = serde_json::from_slice(&encode(parsed).unwrap()).unwrap();
            assert!(wire.get("resource_exceptions").is_none());
            assert_eq!(wire["exceptions"], input["exceptions"]);
            input["resource_exceptions"] = serde_json::json!(["image.example"]);
            let parsed: Command = serde_json::from_value(input.clone()).unwrap();
            let wire: serde_json::Value = serde_json::from_slice(&encode(parsed).unwrap()).unwrap();
            assert_eq!(wire["resource_exceptions"], input["resource_exceptions"]);
            assert_eq!(wire["exceptions"], input["exceptions"]);
            input["resource_exceptions"] = serde_json::json!(["image.example", true]);
            assert!(serde_json::from_value::<Command>(input).is_err());
        }
    }

    #[test]
    fn commands_are_bounded_and_hwnds_are_exact() {
        let park = encode(Command::Park {
            parent: isize::MAX,
            request: u64::MAX,
        })
        .unwrap();
        let parked: serde_json::Value = serde_json::from_slice(&park).unwrap();
        assert_eq!(parked["parent"], isize::MAX.to_string());
        assert_eq!(parked["request"], u64::MAX.to_string());
        let panel = encode(Command::HomePanel {
            window: u64::MAX,
            tab: 9,
            env: 3,
            index: 1,
            view: Viewport { parent: isize::MAX, ..Viewport::default() },
            toggle: true,
            elegant: false,
        })
        .unwrap();
        let panel: serde_json::Value = serde_json::from_slice(&panel).unwrap();
        assert_eq!(panel["window"], u64::MAX.to_string());
        assert_eq!(panel["view"]["parent"], isize::MAX.to_string());
        assert_eq!(panel["index"], 1);
        let holes = vec![[-25, -90, 290, 680, 22], [0, 0, 500, 45, 0]];
        let cuts = encode(Command::Cuts {
            tab: 98,
            blocked: true,
            holes: holes.clone(),
        })
        .unwrap();
        let encoded: serde_json::Value = serde_json::from_slice(&cuts).unwrap();
        assert_eq!(encoded["holes"], serde_json::json!(holes));
        let msg = encode(Command::Place {
            tab: 61,
            viewport: Viewport {
                parent: isize::MAX,
                width: 1080,
                height: 720,
                visible: true,
                ..Viewport::default()
            },
        })
        .unwrap();
        let view: serde_json::Value = serde_json::from_slice(&msg).unwrap();
        assert_eq!(view["viewport"]["parent"], isize::MAX.to_string());
        let swap = encode(Command::Swap {
            from: u64::MAX - 1,
            to: u64::MAX,
            viewport: Viewport {
                parent: isize::MAX,
                width: 1080,
                height: 720,
                visible: true,
                ..Viewport::default()
            },
        })
        .unwrap();
        let both: serde_json::Value = serde_json::from_slice(&swap).unwrap();
        assert_eq!(both["cmd"], "swap");
        assert_eq!(both["from"], (u64::MAX - 1).to_string());
        assert_eq!(both["to"], u64::MAX.to_string());
        assert_eq!(both["viewport"], view["viewport"]);
        assert!(
            encode(Command::Navigate {
                tab: 1,
                url: "x".repeat(MAX_INPUT)
            })
            .is_err()
        );
    }

    #[test]
    fn duplicate_instance_is_structured() {
        unsafe extern "C" fn started(_: *const u16, _: usize, _: *const u16, _: usize, _: u32) -> i32 {
            24
        }
        unsafe extern "C" fn sent(_: *const u8, _: usize) -> i32 {
            0
        }
        unsafe extern "C" fn poll(_: *mut u8, _: usize) -> usize {
            0
        }
        unsafe extern "C" fn shutdown() -> i32 {
            0
        }
        unsafe extern "C" fn companion(
            _: *const u16,
            _: usize,
            _: *const u16,
            _: usize,
            _: u32,
            _: bool,
            _: *const u8,
            _: usize,
        ) -> i32 {
            0
        }
        static TEST: Api = Api {
            abi: ABI,
            start: started,
            send: sent,
            poll,
            shutdown,
            companion,
        };
        let root = std::env::current_dir().unwrap();
        // SAFETY: this test table lives for the process lifetime and never borrows the inputs.
        let result = unsafe { Host::start_code(&TEST, &root) };
        assert_eq!(result.err().unwrap().code, StartError::PROCESS_NOTIFIED);
    }
}

/// Enter the dedicated Chrome-style window once on the main CEF thread.
/// # Safety
/// The caller supplies the original bootstrap table and an authenticated,
/// private extension tree. No ordinary Host can coexist in this process.
pub unsafe fn companion(
    api: *const Api,
    root: &Path,
    package: &Path,
    index: u32,
    offline: bool,
    home: &str,
) -> Result<(), String> {
    let api = unsafe { api.as_ref() }.ok_or("缺少内核")?;
    if api.abi != ABI || index >= 4 {
        return Err("扩展窗口接口不匹配".into());
    }
    let convert = |p: &Path| -> Result<Vec<u16>, String> {
        let s = p
            .to_str()
            .filter(|s| p.is_absolute() && !s.contains(['\0', ',', '"']))
            .ok_or("扩展目录路径无效")?;
        Ok(s.encode_utf16().collect())
    };
    let a = convert(root)?;
    let b = convert(package)?;
    let code = unsafe {
        (api.companion)(
            a.as_ptr(),
            a.len(),
            b.as_ptr(),
            b.len(),
            index,
            offline,
            home.as_ptr(),
            home.len(),
        )
    };
    if code == 0 {
        Ok(())
    } else {
        Err(format!("扩展窗口启动失败（{code}）"))
    }
}
