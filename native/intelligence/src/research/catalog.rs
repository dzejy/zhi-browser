//! Templates describe permitted inputs. They never read a tab, dispatch a
//! browser command or acquire an agent lease. Capabilities are positive
//! evidence for one exact service, account generation, environment and route.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Capability {
    Text,
    Vision,
    Json,
    ToolCall,
    LongContext,
    ProviderSearch,
    Usage,
}

pub struct Probe {
    preview: Preview,
    capability: Capability,
    marker: Option<String>,
}
impl Probe {
    pub fn preview(&self) -> &Preview {
        &self.preview
    }
}
pub struct PendingProbe {
    request: u64,
    proof: FeatureProof,
    marker: Option<String>,
}
pub struct FeatureProof {
    owner: u128,
    target: Target,
    capability: Capability,
    connection: Connection,
    route: Route,
    epochs: Vec<(Scope, u64)>,
}
impl FeatureProof {
    pub fn capability(&self) -> Capability {
        self.capability
    }
    pub fn valid(&self, ai: &Research, c: &Connection, t: Target, r: &Route) -> bool {
        self.connection == *c
            && self.route == *r
            && self.target.workspace == t.workspace
            && self.target.environment == t.environment
            && ai.owner == Some(self.owner)
            && self
                .epochs
                .iter()
                .all(|(s, v)| ai.epochs.get(s).copied().unwrap_or(0) == *v)
    }
}
impl PendingProbe {
    pub fn request(&self) -> u64 {
        self.request
    }
    /// The caller matches events by request id before passing the terminal
    /// event. A model catalog or a generic text success proves no other skill.
    pub fn verify(self, event: &AiEvent) -> Result<FeatureProof, String> {
        if event.id != self.request
            || event.target != self.proof.target
            || event.connection != self.proof.connection.id
            || event.discovery
            || event.state != AiState::Completed
            || event.delivery != Delivery::Acknowledged
            || event.text.trim().is_empty()
        {
            return Err("该模型未完成本次能力测试".into());
        }
        let valid = match self.proof.capability {
            Capability::Text => true,
            Capability::Vision => self.marker.as_ref().is_some_and(|s| event.text.contains(s)),
            Capability::Json => serde_json::from_str::<Value>(&event.text).is_ok_and(|j| {
                j["answer"] == "7295" && j.as_object().is_some_and(|v| v.len() == 1)
            }),
            Capability::ToolCall => self.marker.as_deref().is_some_and(|v| event.text == v),
            Capability::LongContext => self
                .marker
                .as_deref()
                .is_some_and(|v| event.text.trim() == v),
            Capability::ProviderSearch => !event.citations.is_empty(),
            Capability::Usage => event.usage.input.is_some() && event.usage.output.is_some(),
        };
        valid
            .then_some(self.proof)
            .ok_or_else(|| "响应没有通过本次能力验证".into())
    }
}
fn search_allowed(c: &Connection) -> bool {
    matches!(c.protocol, Protocol::Responses | Protocol::Gemini)
        && c.base.trim_end_matches('/') == c.protocol.default_base()
        && !c.local_only
}
impl Research {
    pub fn probe(
        &mut self,
        c: &Connection,
        t: Target,
        r: &Route,
        capability: Capability,
    ) -> Result<Probe, String> {
        if capability == Capability::ToolCall {
            if c.chatgpt_registration.is_some() {
                return Err("套餐只接受流式请求，本项仅检测独立 API 的非流式函数声明".into());
            }
            let marker = format!("{:016x}", crate::nonce()? as u64);
            let prompt = format!(
                "只请求一次 zhi_probe，唯一参数 marker 必须是字符串 {marker}。不要返回普通文字。"
            );
            let mut preview = self.preview(c, t, r, &prompt, &[])?;
            preview.probe_marker = Some(marker.clone());
            return Ok(Probe {
                preview,
                capability,
                marker: Some(marker),
            });
        }
        if capability == Capability::LongContext {
            let seed = crate::nonce()?;
            let a = format!("{:08x}", seed as u32);
            let b = format!("{:08x}", (seed >> 32) as u32);
            let d = format!("{:08x}", (seed >> 64) as u32);
            let filler = "本段仅为测试用的重复文字，不包含任何用户资料。".repeat(360);
            let prompt = format!(
                "提取下面三处方括号里的编号，从前到后用半角竖线相连，只返回这三个编号。\n[{a}]\n{filler}\n[{b}]\n{filler}\n[{d}]"
            );
            if prompt.chars().count() > c.max_chars {
                return Err("本次长文测试约 1.7 万字，超过此连接允许的输入量".into());
            }
            let preview = self.preview(c, t, r, &prompt, &[])?;
            return Ok(Probe {
                preview,
                capability,
                marker: Some(format!("{a}|{b}|{d}")),
            });
        }
        let query = match capability {
            Capability::Text | Capability::Usage => "回答一句简短的中文问候。",
            Capability::Json => "请返回严格 JSON 对象。唯一字段 answer 是字符串，值为 7295。",
            Capability::ProviderSearch if search_allowed(c) => {
                "请联网查询 W3C 主页标题，附官方网页链接。"
            }
            Capability::ProviderSearch => {
                return Err("仅支持指定服务商的原生搜索测试，未启用本次联网".into());
            }
            Capability::Vision => return Err("视觉测试需要预览一张已知内容的测试图".into()),
            Capability::ToolCall | Capability::LongContext => unreachable!(),
        };
        let mut preview = self.preview(c, t, r, query, &[])?;
        preview.structured = capability == Capability::Json;
        preview.search = capability == Capability::ProviderSearch;
        Ok(Probe {
            preview,
            capability,
            marker: None,
        })
    }
    /// The expected marker stays local. It is never present in the request.
    pub fn vision_probe(
        &mut self,
        c: &Connection,
        t: Target,
        r: &Route,
        id: u64,
        png: Vec<u8>,
        marker: &str,
    ) -> Result<Probe, String> {
        if marker.trim().chars().count() < 3
            || marker.len() > 128
            || marker.contains(char::is_control)
        {
            return Err("请使用至少三个字符的已知图片内容".into());
        }
        let image = Material::png(id, t, "视觉能力测试", png)?;
        let preview = self.preview(c, t, r, "只回答测试图上的文字，不要猜测。", &[image])?;
        Ok(Probe {
            preview,
            capability: Capability::Vision,
            marker: Some(marker.trim().into()),
        })
    }
    pub fn start_probe(
        &mut self,
        probe: Probe,
        c: &Connection,
        r: &Route,
        key: Option<&Credential>,
    ) -> Result<PendingProbe, String> {
        let p = probe.preview;
        let proof = FeatureProof {
            owner: p.owner,
            target: p.target,
            capability: probe.capability,
            connection: c.clone(),
            route: r.clone(),
            epochs: p.epochs.clone(),
        };
        let request = self.send(p, c, r, key)?;
        Ok(PendingProbe {
            request,
            proof,
            marker: probe.marker,
        })
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    pub selected: Option<u64>,
    pub workspace_action: Option<u64>,
    pub action: Option<u64>,
    pub workspace: Option<u64>,
    pub personal: Option<u64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceReason {
    Session,
    ThisTime,
    WorkspaceAction,
    Action,
    Workspace,
    Personal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub id: u64,
    pub reason: ChoiceReason,
    pub fork_required: bool,
}
pub struct Candidate<'a> {
    pub connection: &'a Connection,
    pub route: &'a Route,
    pub authorized: bool,
    pub available: bool,
    pub proofs: &'a [FeatureProof],
}
impl Candidate<'_> {
    fn eligible(&self, ai: &Research, t: Target, local: bool, requires: &[Capability]) -> bool {
        let c = self.connection;
        self.authorized
            && self.available
            && c.validate(false).is_ok()
            && self.route.label().is_ok()
            && (!(local || c.local_only)
                || (c.local_only && c.is_local() && self.route == &Route::Direct))
            && requires.iter().all(|cap| {
                self.proofs
                    .iter()
                    .any(|p| p.capability == *cap && p.valid(ai, c, t, self.route))
            })
    }
}

impl Preferences {
    pub fn select(
        &self,
        ai: &Research,
        t: Target,
        candidates: &[Candidate<'_>],
        previous: Option<&Connection>,
        local_only: bool,
        requires: &[Capability],
    ) -> Result<Choice, String> {
        let mut available = BTreeMap::new();
        for s in candidates
            .iter()
            .filter(|s| s.eligible(ai, t, local_only, requires))
        {
            if available.insert(s.connection.id, s.connection).is_some() {
                return Err("连接编号重复，请先处理配置冲突".into());
            }
        }
        // Never silently substitute for an explicit choice or a current chat.
        if let Some(id) = self.selected {
            let c = available.get(&id).ok_or("本次指定服务不可用，请重新选择")?;
            return Ok(Choice {
                id,
                reason: ChoiceReason::ThisTime,
                fork_required: previous.is_some_and(|p| p != *c),
            });
        }
        if let Some(c) = previous {
            if available.get(&c.id).is_none_or(|previous| *previous != c) {
                return Err("原会话服务已失效或变更，已暂停。请核对或预览后另开会话".into());
            }
            return Ok(Choice {
                id: c.id,
                reason: ChoiceReason::Session,
                fork_required: false,
            });
        }
        for (option, reason) in [
            (self.workspace_action, ChoiceReason::WorkspaceAction),
            (self.action, ChoiceReason::Action),
            (self.workspace, ChoiceReason::Workspace),
            (self.personal, ChoiceReason::Personal),
        ] {
            if let Some(id) = option
                && available.contains_key(&id)
            {
                return Ok(Choice {
                    id,
                    reason,
                    fork_required: false,
                });
            }
        }
        Err("请选择符合资料范围、网络和能力要求的模型，或继续本地整理".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataScope {
    Question,
    Selection,
    Page,
    Chosen,
    Image,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
    Paragraphs,
    List,
    Table,
    Json,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Destination {
    Conversation,
    NoteDraft,
    ReportDraft,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionTemplate {
    pub name: String,
    pub explanation: String,
    pub icon: String,
    pub instruction: String,
    pub scope: DataScope,
    pub connection: Option<u64>,
    pub model: Option<String>,
    pub provider_search: bool,
    pub output: Output,
    pub destination: Destination,
    pub context_menu: bool,
    pub shortcut: Option<String>,
    pub version: u64,
}
impl ActionTemplate {
    pub fn presets() -> Vec<Self> {
        use DataScope::*;
        use Output::*;
        [
            (
                "省流版本",
                "总结全文",
                "摘",
                "提炼核心问题、主要结论和限制，回链关键原文。",
                Page,
                Paragraphs,
            ),
            (
                "丁真一下",
                "核查事实",
                "核",
                "逐项列出主张、原句、支持证据、冲突和无法验证的部分。",
                Chosen,
                Table,
            ),
            (
                "全网通缉",
                "联网补充资料",
                "搜",
                "围绕已公开的主题查找外部来源，比较时间和可信度，不复述私人字段。",
                Chosen,
                List,
            ),
            (
                "大司马模式",
                "反方观点",
                "辩",
                "构造最有力的反方观点，标注哪些证据会动摇原结论。",
                Chosen,
                Paragraphs,
            ),
            (
                "你问我答",
                "生成问答",
                "问",
                "把重要概念整理为问答，每条回答附原文位置。",
                Chosen,
                List,
            ),
            (
                "提炼要点",
                "关键结论与证据",
                "要",
                "列出要点、依据与适用范围。",
                Chosen,
                List,
            ),
            (
                "划词翻译",
                "翻译所选文字",
                "译",
                "忠实翻译选段为中文，保留专名、数字和代码。",
                Selection,
                Paragraphs,
            ),
            (
                "划词解释",
                "解释所选文字",
                "释",
                "解释选段内的术语和上下文，说明缺失信息。",
                Selection,
                Paragraphs,
            ),
            (
                "选段摘要",
                "总结所选文字",
                "简",
                "简要概括选段，保留原意。",
                Selection,
                Paragraphs,
            ),
            (
                "问选段",
                "就选段提问",
                "问",
                "仅以所选片段回答附加问题。",
                Selection,
                Paragraphs,
            ),
            (
                "看图提问",
                "分析已预览的截图",
                "图",
                "根据可见内容回答问题，说明被遮挡或无法辨认的部分。",
                Image,
                Paragraphs,
            ),
            (
                "技术架构审查",
                "分析系统设计",
                "构",
                "审查依赖、信任边界、失败恢复和可维护性，按风险排序。",
                Chosen,
                List,
            ),
            (
                "产品负责人评审",
                "评估目标与验收",
                "产",
                "从用户目标、关键路径、成本和验收证据评估方案。",
                Chosen,
                List,
            ),
            (
                "美术总监评审",
                "评估视觉与交互",
                "美",
                "评估构图、材质、字号、层次和反馈，区分观察与推测。",
                Chosen,
                List,
            ),
            (
                "资料对比",
                "逐项核对不同来源",
                "比",
                "列明不同来源的一致与分歧、原文位置和待确认事项。",
                Chosen,
                Table,
            ),
            (
                "对话",
                "直接提问",
                "聊",
                "根据用户问题作答，无法核实时明确说明。",
                Question,
                Paragraphs,
            ),
        ]
        .into_iter()
        .map(
            |(name, explanation, icon, instruction, scope, output)| Self {
                name: name.into(),
                explanation: explanation.into(),
                icon: icon.into(),
                instruction: instruction.into(),
                scope,
                connection: None,
                model: None,
                provider_search: name == "全网通缉",
                output,
                destination: Destination::Conversation,
                context_menu: true,
                shortcut: None,
                version: 1,
            },
        )
        .collect()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version == 0
            || self.connection == Some(0)
            || self.name.trim().is_empty()
            || self.name.len() > 180
            || self.name.contains(char::is_control)
            || self.explanation.len() > 600
            || self.icon.len() > 64
            || self.instruction.trim().is_empty()
            || self.instruction.len() > 16_384
            || self.instruction.contains('\0')
            || self
                .model
                .as_ref()
                .is_some_and(|s| s.len() > 512 || s.contains(char::is_control))
            || self
                .shortcut
                .as_ref()
                .is_some_and(|s| s.len() > 64 || s.contains(char::is_control))
            || self.provider_search && self.output == Output::Json
        {
            return Err(
                "请核对动作名称、提示词、版本和输出要求。联网引用与严格 JSON 须分别请求".into(),
            );
        }
        Ok(())
    }
    pub fn edit(&self, mut next: Self) -> Result<Self, String> {
        next.version = self.version.checked_add(1).ok_or("版本号耗尽")?;
        next.validate()?;
        Ok(next)
    }
    pub fn preview(
        &self,
        ai: &mut Research,
        t: Target,
        selected: &Candidate<'_>,
        extra: &str,
        items: &[Material],
    ) -> Result<Preview, String> {
        self.validate()?;
        let c = selected.connection;
        if self.connection.is_some_and(|id| id != c.id)
            || self.model.as_ref().is_some_and(|m| *m != c.model)
        {
            return Err("动作指定的模型已更改，请先核对动作设置".into());
        }
        let valid = match self.scope {
            DataScope::Question => items.is_empty() && !extra.trim().is_empty(),
            DataScope::Selection => items.len() == 1 && items[0].kind == Kind::Selection,
            DataScope::Page => items.len() == 1 && items[0].kind == Kind::Page,
            DataScope::Image => items.len() == 1 && items[0].kind == Kind::Image,
            DataScope::Chosen => !items.is_empty(),
        };
        if !valid {
            return Err("只可提供此动作已明确选择的资料类型与数量".into());
        }
        let mut requires = vec![];
        if self.provider_search {
            if !search_allowed(c) {
                return Err("该接收方未支持原生联网检索".into());
            }
            requires.push(Capability::ProviderSearch);
        }
        if self.output == Output::Json {
            requires.push(Capability::Json);
        }
        if items.iter().any(|m| m.kind == Kind::Image) {
            requires.push(Capability::Vision);
        }
        if !selected.eligible(ai, t, false, &requires) {
            return Err("请先确认连接、线路、授权与所需能力测试".into());
        }
        let output = match self.output {
            Output::Paragraphs => "使用短段落。",
            Output::List => "分项列出。",
            Output::Table => "使用 Markdown 表格。",
            Output::Json => "只返回一个 JSON 对象，唯一字段 answer 的值为字符串。",
        };
        let prompt = format!("{}\n{}\n{}", self.instruction, output, extra);
        let mut p = ai.preview(c, t, selected.route, &prompt, items)?;
        p.structured = self.output == Output::Json;
        p.search = self.provider_search;
        Ok(p)
    }
}
