//! Provider contracts. No network I/O, passwords, or cookies in saved settings.
use crate::{Target, scrub};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use url::{Host, Url};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Protocol {
    Chat,
    Responses,
    Anthropic,
    Gemini,
    Ollama,
}

impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat Completions",
            Self::Responses => "Responses",
            Self::Anthropic => "Anthropic Messages",
            Self::Gemini => "Gemini",
            Self::Ollama => "Ollama",
        }
    }

    pub fn default_base(self) -> &'static str {
        match self {
            Self::Chat | Self::Responses => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Self::Ollama => "http://127.0.0.1:11434/api",
        }
    }
}

/// Already resolved by the owner of the environment. Never consult system
/// proxy settings: they may refer to an unrelated workspace or account.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Route {
    Direct,
    Proxy(String),
    Blocked,
}

fn loopback(u: &Url) -> bool {
    match u.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    }
}

fn parse_base(value: &str) -> Result<Url, String> {
    if value.len() > 2048
        || value.contains(['\\', '@', '?', '#'])
        || value.contains(char::is_whitespace)
        || value.contains(char::is_control)
    {
        return Err("服务地址不能包含账号、参数、片段或空白".into());
    }
    let u = Url::parse(value).map_err(|_| "服务地址格式有误")?;
    if !u.has_host()
        || !u.username().is_empty()
        || u.password().is_some()
        || !(u.scheme() == "https" || u.scheme() == "http" && loopback(&u))
        || u.port() == Some(0)
    {
        return Err("远程服务必须使用 HTTPS，本机服务请使用回环地址".into());
    }
    Ok(u)
}

impl Route {
    pub fn label(&self) -> Result<String, String> {
        match self {
            Self::Direct => Ok("直连".into()),
            Self::Proxy(proxy) => {
                if let Some(port) = proxy.strip_prefix("socks5://127.0.0.1:") {
                    if !port
                        .parse::<u16>()
                        .is_ok_and(|v| v > 0 && v.to_string() == port)
                    {
                        return Err("SOCKS5 端口格式无效".into());
                    }
                    return Ok(format!("SOCKS5 代理 127.0.0.1:{port} · 代理端解析"));
                }
                let u = parse_base(proxy)?;
                if !loopback(&u) || u.path() != "/" || u.port().is_none() {
                    return Err("仅可使用环境已确认的本机代理入口".into());
                }
                Ok(format!("代理 {}", u.origin().ascii_serialization()))
            }
            Self::Blocked => Err("线路未确认，已暂停发送。草稿仍在本机".into()),
        }
    }
}

/// Non-secret connection settings. A changed base, protocol or id will never
/// receive a previously sealed credential, even when the domains happen to match.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub id: u64,
    pub name: String,
    pub protocol: Protocol,
    /// A non-secret account registration fingerprint. Its OAuth credential
    /// cannot be substituted with an ordinary API key or sent to a proxy API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chatgpt_registration: Option<String>,
    pub base: String,
    pub model: String,
    pub timeout_secs: u32,
    pub max_chars: usize,
    pub output_tokens: u32,
    /// Optional explicit sampling temperature, in thousandths. Keep the
    /// provider default for connections which do not advertise this control.
    #[serde(default)]
    pub temperature_milli: Option<u16>,
    /// Opt in only when the Chat endpoint supports stream_options.
    #[serde(default)]
    pub stream_usage: bool,
    pub stream: bool,
    pub vision: bool,
    pub local_only: bool,
}

impl Connection {
    pub fn new(
        id: u64,
        name: impl Into<String>,
        protocol: Protocol,
        base: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        let base = base.into().trim().trim_end_matches('/').to_owned();
        Self {
            id,
            name: name.into(),
            protocol,
            chatgpt_registration: None,
            base,
            model: model.into(),
            timeout_secs: 90,
            max_chars: 80_000,
            output_tokens: 2048,
            temperature_milli: None,
            stream_usage: false,
            stream: true,
            vision: false,
            local_only: false,
        }
    }
    pub fn is_local(&self) -> bool {
        parse_base(&self.base).is_ok_and(|u| loopback(&u))
    }
    pub fn host(&self) -> Result<String, String> {
        Ok(parse_base(&self.base)?.origin().ascii_serialization())
    }
    pub fn validate(&self, discover: bool) -> Result<(), String> {
        let u = parse_base(&self.base)?;
        if let Some(registration) = &self.chatgpt_registration
            && (registration.len() != 64
                || !registration.bytes().all(|b| b.is_ascii_hexdigit())
                || self.protocol != Protocol::Responses
                || self.base != Protocol::Responses.default_base()
                || !self.stream
                || self.temperature_milli.is_some()
                || self.local_only)
        {
            return Err("ChatGPT 套餐限官方流式 Responses 请求，不能改端点或采样温度".into());
        }
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.chars().count() > 64
            || self.name.contains(char::is_control)
        {
            return Err("连接需要独立编号和有效名称".into());
        }
        if !discover
            && (self.model.trim().is_empty()
                || self.model.len() > 512
                || self.model.contains(char::is_control))
        {
            return Err("请填写模型名称，或先刷新模型列表".into());
        }
        if self.local_only && (!loopback(&u) || self.model.to_ascii_lowercase().ends_with("cloud"))
        {
            return Err("此任务限本机处理，请选择本机模型".into());
        }
        if self.protocol == Protocol::Gemini
            && !discover
            && !self
                .model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("Gemini 需要纯模型名称，不含路径".into());
        }
        if !(1..=900).contains(&self.timeout_secs)
            || !(256..=500_000).contains(&self.max_chars)
            || !(1..=64_000).contains(&self.output_tokens)
            || self.temperature_milli.is_some_and(|t| t > 1000)
        {
            return Err("超时、输入、输出上限或采样温度超出范围".into());
        }
        Ok(())
    }
    pub(crate) fn endpoint(&self, discover: bool) -> Result<Url, String> {
        self.validate(discover)?;
        let mut u = parse_base(&self.base)?;
        let p = u.path().trim_end_matches('/');
        let (version, call, list) = match self.protocol {
            Protocol::Chat => ("/v1", "/chat/completions", "/models"),
            Protocol::Responses => ("/v1", "/responses", "/models"),
            Protocol::Anthropic => ("/v1", "/messages", "/models"),
            Protocol::Gemini => ("/v1beta", "/models", "/models"),
            Protocol::Ollama => ("/api", "/chat", "/tags"),
        };
        let base = p.strip_suffix(call).unwrap_or(p);
        let root = if base.is_empty() { version } else { base };
        let path = if discover {
            format!("{root}{list}")
        } else if self.protocol == Protocol::Gemini {
            let method = if self.stream {
                "streamGenerateContent"
            } else {
                "generateContent"
            };
            format!("{root}{call}/{}:{method}", self.model)
        } else {
            format!("{root}{call}")
        };
        u.set_path(&path);
        if !discover && self.protocol == Protocol::Gemini && self.stream {
            u.set_query(Some("alt=sse"));
        }
        Ok(u)
    }
    pub(crate) fn binding(&self) -> Result<String, String> {
        self.validate(true)?;
        if let Some(registration) = &self.chatgpt_registration {
            return Ok(format!("Zhi5/ChatGPT/{}/{}", self.id, registration));
        }
        Ok(format!(
            "Zhi5/AI/{}/{:?}/{}",
            self.id, self.protocol, self.base
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Page,
    Selection,
    Note,
    Bookmark,
    History,
    Table,
    Answer,
    Image,
    File,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Page => "正文",
            Self::Selection => "选段",
            Self::Note => "笔记",
            Self::Bookmark => "书签标题与网站",
            Self::History => "历史标题与网站",
            Self::Table => "表格",
            Self::Answer => "已选回答",
            Self::Image => "截图",
            Self::File => "文件",
        }
    }
}

/// Construct only from material collected and approved by the host. The target
/// is checked again when freezing; exported selections are separate local items.
#[derive(Clone)]
pub struct Material {
    pub id: u64,
    pub target: Target,
    pub title: String,
    pub url: String,
    pub body: String,
    pub version: u64,
    pub kind: Kind,
    pub truncated: bool,
    pub(crate) image: Option<std::sync::Arc<[u8]>>,
    pub(crate) sensitive: bool,
}

impl Material {
    pub fn text(id: u64, target: Target, title: &str, url: &str, body: &str) -> Self {
        Self {
            id,
            target,
            title: scrub::label(title, 180),
            url: scrub::source_url(url).unwrap_or_default(),
            body: body.into(),
            version: target.document,
            kind: Kind::Page,
            truncated: false,
            image: None,
            sensitive: false,
        }
    }
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
    pub fn version(mut self, version: u64) -> Self {
        self.version = version;
        self
    }
    pub fn restricted(mut self) -> Self {
        self.sensitive = true;
        self
    }
    pub fn png(id: u64, target: Target, title: &str, pixels: Vec<u8>) -> Result<Self, String> {
        if !pixels.starts_with(b"\x89PNG\r\n\x1A\n\0\0\0\rIHDR")
            || pixels.len() < 33
            || pixels.len() > 4 * 1024 * 1024
        {
            return Err("仅可添加已预览的 PNG 截图，最大 4 MiB".into());
        }
        let width = u32::from_be_bytes(pixels[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(pixels[20..24].try_into().unwrap());
        if !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
            || width * height > 8_000_000
        {
            return Err("请缩小或裁剪截图".into());
        }
        let mut m = Self::text(id, target, title, "", "").kind(Kind::Image);
        m.image = Some(pixels.into());
        Ok(m)
    }
    pub fn image_bytes(&self) -> Option<&[u8]> {
        self.image.as_deref()
    }
    pub fn same_image(&self, other: &Self) -> bool {
        match (&self.image, &other.image) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

pub(crate) fn freeze(
    connection: &Connection,
    target: Target,
    route: &Route,
    question: &str,
    items: &[Material],
) -> Result<Vec<Material>, String> {
    connection.validate(false)?;
    route.label()?;
    if connection.local_only && *route != Route::Direct {
        return Err("本机限定任务不能经代理转发".into());
    }
    if question.trim().is_empty()
        || question.len() > 65_536
        || question.contains('\0')
        || question.chars().count() > connection.max_chars
    {
        return Err("请填写问题，内容请控制在连接的输入上限内".into());
    }
    if items.len() > 30 {
        return Err("单批至多 30 项，请分批预览".into());
    }
    let mut seen = BTreeSet::new();
    let mut remaining = connection.max_chars - question.chars().count();
    let mut output = Vec::new();
    let mut image_count = 0;
    for (i, m) in items.iter().enumerate() {
        if m.sensitive
            || m.target.workspace != target.workspace
            || m.target.environment != target.environment
        {
            return Err("资料不在本项目或禁止外发。跨环境只可使用另行授权的本地摘录".into());
        }
        if m.id == 0
            || !seen.insert(m.id)
            || (target.tab == m.target.tab && target.document != m.target.document)
        {
            return Err("来源重复、已变化或缺少编号，请重新选择".into());
        }
        if m.image.is_some() != (m.kind == Kind::Image) {
            return Err("截图需要真实预览".into());
        }
        if m.image.is_some() {
            image_count += 1;
            if image_count > 1 || !connection.vision {
                return Err("此连接未启用视觉，或本批超过一张截图".into());
            }
        } else if m.body.trim().is_empty() {
            return Err("资料为空，请检查原文".into());
        }
        let mut item = m.clone();
        item.url = scrub::source_url(&item.url).unwrap_or_default();
        item.title = scrub::label(&item.title, 180);
        if m.image.is_none() {
            let share = remaining / (items.len() - i);
            if share == 0 {
                return Err("输入预算不足，请改成小批次".into());
            }
            if let Some((cut, _)) = item.body.char_indices().nth(share) {
                item.body.truncate(cut);
                item.truncated = true;
            }
            remaining -= item.body.chars().count();
        }
        output.push(item);
    }
    Ok(output)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiState {
    Queued,
    Streaming,
    Completed,
    Failed,
    Cancelled,
    Paused,
}

impl AiState {
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Queued | Self::Streaming)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "等待发送",
            Self::Streaming => "正在接收",
            Self::Completed => "已完成",
            Self::Failed => "发送失败",
            Self::Cancelled => "已取消",
            Self::Paused => "需要核对",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Delivery {
    NotSent,
    Uncertain,
    Acknowledged,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AiEvent {
    pub id: u64,
    pub target: Target,
    pub connection: u64,
    pub state: AiState,
    pub text: String,
    pub error: Option<String>,
    pub delivery: Delivery,
    pub models: Vec<String>,
    pub usage: Usage,
    pub citations: Vec<String>,
    pub elapsed_ms: u64,
    pub discovery: bool,
}
