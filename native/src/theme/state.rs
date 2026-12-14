//! Edit only a projection of ordinary display preferences. A saved layout has
//! no field capable of holding a profile path, site data or authority.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    pub style: Style,
    pub base: usize,
    pub accent: usize,
    pub base_rgb: Option<u32>,
    pub accent_rgb: Option<u32>,
    pub dark: bool,
    pub system: bool,
    pub density: usize,
    pub contrast: bool,
    pub solid: bool,
    pub reduced: bool,
    pub font: usize,
    pub note_font: usize,
    pub code_font: usize,
    pub reader_font: usize,
    pub snow: u8,
    pub paused: bool,
    pub banks: u8,
    pub glass: u8,
    pub wallpaper: Option<String>,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            style: Style::Lumen,
            base: 0,
            accent: prefs::DEFAULT_ACCENT,
            base_rgb: None,
            accent_rgb: None,
            dark: true,
            system: false,
            density: 1,
            contrast: false,
            solid: false,
            reduced: false,
            font: 0,
            note_font: 0,
            code_font: 0,
            reader_font: 0,
            snow: 2,
            paused: false,
            banks: 2,
            glass: 100,
            wallpaper: None,
        }
    }
}
impl Look {
    pub fn global(p: &Prefs) -> Self {
        Self {
            style: p.style,
            base: p.base,
            accent: p.accent,
            base_rgb: p.base_rgb,
            accent_rgb: p.accent_rgb,
            dark: p.dark,
            system: p.system,
            density: p.density,
            contrast: p.contrast,
            solid: p.solid,
            reduced: p.reduced,
            font: p.font,
            note_font: p.note_font,
            code_font: p.code_font,
            reader_font: p.reader_font,
            snow: p.snow,
            paused: p.paused,
            banks: p.banks,
            glass: p.glass,
            wallpaper: p.wallpaper.clone(),
        }
    }
    pub fn write(&self, p: &mut Prefs) {
        macro_rules! set {($($key:ident),+)=>{$(p.$key=self.$key.clone();)+}}
        set!(
            style,
            base,
            accent,
            base_rgb,
            accent_rgb,
            dark,
            system,
            density,
            contrast,
            solid,
            reduced,
            font,
            note_font,
            code_font,
            reader_font,
            snow,
            paused,
            banks,
            glass,
            wallpaper
        );
    }
    pub fn valid(&self) -> bool {
        self.base < BASES.len()
            && self.accent < ACCENTS.len()
            && self.density <= 2
            && self.font < FONTS.len()
            && self.code_font < CODE_FONTS.len()
            && self.note_font < FONTS.len()
            && self.reader_font < FONTS.len()
            && (40..=200).contains(&self.glass)
            && self.snow <= 3
            && self.banks <= 2
            && self.wallpaper.as_deref().is_none_or(files::valid_key)
            && [self.base_rgb, self.accent_rgb]
                .into_iter()
                .flatten()
                .all(|c| c <= 0xffffff)
    }
    pub fn base(&self) -> u32 {
        self.base_rgb.unwrap_or(BASES[self.base].1)
    }
    pub fn accent(&self) -> u32 {
        self.accent_rgb.unwrap_or(ACCENTS[self.accent].1)
    }
}
/// Both a preview and a portable layout are projections, never a copy of the
/// browser's persisted record. On export strip wallpaper keys as well.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Design {
    pub layout: Layout,
    pub look: Look,
}
impl Design {
    pub fn from(layout: &Layout, global: &Look) -> Self {
        let mut layout = layout.clone();
        let look = layout.variant.take().unwrap_or_else(|| global.clone());
        Self { layout, look }
    }
    pub fn valid(&self) -> bool {
        self.look.valid() && self.layout.valid() && self.layout.variant.is_none()
    }
    pub fn materialize(&self, own_look: bool) -> Layout {
        let mut layout = self.layout.clone();
        if own_look {
            layout.variant = Some(self.look.clone())
        }
        layout
    }
}
impl Browser {
    pub fn look(&self, ws: Id) -> Look {
        self.layout(ws)
            .variant
            .clone()
            .unwrap_or_else(|| Look::global(&self.prefs))
    }
    pub fn edit_layout(&mut self, ws: Id) -> &mut Layout {
        if self.space(ws).is_some_and(|s| s.layout.is_some()) {
            self.space_mut(ws).unwrap().layout.as_mut().unwrap()
        } else {
            self.prefs.current_mut()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct State {
    pub ws: Id,
    pub index: usize,
    pub local: Option<Layout>,
    pub personal: Vec<Layout>,
    pub global: Look,
}
impl State {
    pub fn read(b: &Browser, ws: Id) -> Fallible<Self> {
        let space = b.space(ws).ok_or("原工作区已关闭，草稿仍可另存")?;
        if b.env(space.environment).is_none_or(|e| e.private) {
            return Err("请在普通工作区保存布局和主题".into());
        }
        Ok(Self {
            ws,
            index: b.prefs.layout,
            local: space.layout.clone(),
            personal: b.prefs.layouts.clone(),
            global: Look::global(&b.prefs),
        })
    }
    pub fn profile(&self) -> &Layout {
        &self.personal[self.index]
    }
    pub fn layout(&self) -> &Layout {
        self.local.as_ref().unwrap_or_else(|| self.profile())
    }
    pub fn design(&self) -> Design {
        Design::from(self.layout(), &self.global)
    }
    pub fn valid(&self) -> bool {
        self.index < self.personal.len()
            && self.personal.len() <= 64
            && self.personal.iter().all(Layout::valid)
            && self.local.as_ref().is_none_or(Layout::valid)
            && self.global.valid()
    }
    pub fn apply(&self, b: &mut Browser) -> Fallible {
        if !self.valid() {
            return Err("这份配置不满足布局范围，已保留原值".into());
        }
        let space = b.space_mut(self.ws).ok_or("原工作区已经移除")?;
        space.layout = self.local.clone();
        b.prefs.layouts = self.personal.clone();
        b.prefs.layout = self.index;
        self.global.write(&mut b.prefs);
        Ok(())
    }
    fn unique(&self, name: &str, ignore: Option<usize>) -> Fallible {
        if name.is_empty()
            || name.trim() != name
            || name.chars().count() > 36
            || name.chars().any(|v| {
                v.is_control() || matches!(v,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
        {
            return Err("布局名称应为 1 至 36 个可见字符".into());
        }
        if self
            .personal
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != ignore && p.name.eq_ignore_ascii_case(name))
        {
            return Err("个人布局已有此名称，请换一个名字".into());
        }
        Ok(())
    }
    pub fn expected(&self, draft: &Design, goal: &Goal) -> Fallible<Self> {
        if !draft.valid() {
            return Err("布局名称、尺寸、颜色或按键顺序需要检查".into());
        }
        let mut out = self.clone();
        match goal {
            Goal::Workspace => {
                out.local = Some(draft.materialize(
                    self.local.as_ref().is_some_and(|v| v.variant.is_some())
                        || draft.look != self.design().look,
                ))
            }
            Goal::Follow => out.local = None,
            Goal::Personal | Goal::Switch(_) => {
                let index = if let Goal::Switch(i) = goal {
                    *i
                } else {
                    self.index
                };
                let old = self.personal.get(index).ok_or("原布局已移除")?;
                let own = old.variant.is_some();
                if draft.layout.name != old.name {
                    self.unique(&draft.layout.name, Some(index))?
                }
                let mut next = draft.clone();
                if self.local.is_some() && matches!(goal, Goal::Personal) {
                    // Propagate only explicit edits from a local override.
                    let baseline = self.design();
                    let inherited = Design::from(old, &self.global);
                    next = merge_design(&baseline, draft, &inherited)?;
                }
                if !own {
                    out.global = next.look.clone()
                }
                out.personal[index] = next.materialize(own);
                out.index = index;
                if matches!(goal, Goal::Switch(_)) {
                    out.local = None
                }
            }
            Goal::Copy(name) => {
                if self.personal.len() >= 64 {
                    return Err("个人布局已满，可先移除一份未使用的副本".into());
                }
                self.unique(name, None)?;
                let mut copy = draft.materialize(true);
                copy.name = name.clone();
                out.index = out.personal.len();
                out.personal.push(copy);
                out.local = None;
            }
            Goal::Remove(index) => {
                if *index == self.index || *index >= self.personal.len() {
                    return Err("正在使用或已移除的布局不能删除".into());
                }
                out.personal.remove(*index);
                if *index < out.index {
                    out.index -= 1
                }
            }
        }
        if !out.valid() {
            return Err("未能生成有效的显示方案".into());
        }
        Ok(out)
    }
}
fn label(property: &str) -> &str {
    match property {
        "base" | "base_rgb" => "底色",
        "accent" | "accent_rgb" => "强调色",
        "dark" | "system" => "明暗",
        "style" => "炫雅风格",
        "glass" => "玻璃着色",
        "density" => "密度",
        "left" => "左侧按键",
        "right" => "右侧按键",
        "title" => "顶栏按键",
        "pinned" => "固定顺序",
        "rail" => "竖栏宽度",
        "bar" => "书签栏",
        "name" => "布局名",
        "docks" => "停靠位置",
        "dock_width" => "面板宽度",
        "address" => "地址栏宽度",
        "solid" => "减少透明",
        "reduced" => "动效",
        "font" => "界面字体",
        "reader_font" => "阅读字体",
        "note_font" => "笔记字体",
        "code_font" => "代码字体",
        "wallpaper" => "壁纸",
        "contrast" => "高对比",
        "vertical" => "竖排标签",
        "tabs" => "标签宽度",
        other => other,
    }
}
fn describe(property: &str, v: &Value) -> String {
    if property == "wallpaper" {
        return if v.is_null() {
            "内置"
        } else {
            "自选图片"
        }
        .into();
    }
    match v {
        Value::Bool(true) => "开".into(),
        Value::Bool(false) => "关".into(),
        Value::Null => "默认".into(),
        Value::Array(a) => {
            let names = a
                .iter()
                .filter_map(|v| serde_json::from_value::<Tool>(v.clone()).ok())
                .map(Tool::label)
                .collect::<Vec<_>>();
            if names.is_empty() {
                "空".into()
            } else {
                names.join("、")
            }
        }
        Value::Number(n) if property.ends_with("_rgb") => {
            format!("#{:06X}", n.as_u64().unwrap_or(0))
        }
        Value::Number(n) if property == "base" => BASES
            .get(n.as_u64().unwrap_or(99) as usize)
            .map_or("其他", |v| v.0)
            .into(),
        Value::Number(n) if property == "accent" => ACCENTS
            .get(n.as_u64().unwrap_or(99) as usize)
            .map_or("其他", |v| v.0)
            .into(),
        Value::String(v) => v.clone(),
        _ => v.to_string().chars().take(100).collect(),
    }
}
fn conflict(key: &str, trial: &Value, current: &Value) -> String {
    format!(
        "另一窗口也改了{}。这份预览为「{}」，现值为「{}」。已保留预览，可另存为副本。",
        label(key),
        describe(key, trial),
        describe(key, current)
    )
}
fn merge_field(start: &Value, draft: &Value, live: &mut Value, k: &str) -> Fallible {
    if start == draft {
        return Ok(());
    }
    if *live == *start || *live == *draft {
        *live = draft.clone();
        return Ok(());
    }
    if let (Some(first), Some(ours), Some(now)) =
        (start.as_object(), draft.as_object(), live.as_object_mut())
    {
        let keys = first
            .keys()
            .chain(ours.keys())
            .collect::<std::collections::BTreeSet<_>>();
        for child in keys {
            let mut field = now.get(child).cloned().unwrap_or(Value::Null);
            merge_field(&start[child], &draft[child], &mut field, child)?;
            if field.is_null() && !ours.contains_key(child) {
                now.remove(child);
            } else {
                now.insert(child.to_owned(), field);
            }
        }
        return Ok(());
    }
    Err(conflict(k, draft, live))
}
fn patch<T: Serialize + for<'a> Deserialize<'a>>(start: &T, draft: &T, live: &T) -> Fallible<T> {
    let json = |v: &T| serde_json::to_value(v).expect("design serializes");
    let mut value = json(live);
    merge_field(&json(start), &json(draft), &mut value, "布局")?;
    serde_json::from_value(value).map_err(|_| "显示配置格式异常".into())
}
fn merge_design(a: &Design, d: &Design, c: &Design) -> Fallible<Design> {
    let draft: Design = patch(a, d, c)?;
    if !draft.valid() {
        return Err("工具顺序与另一份调整冲突，已保留两份内容".into());
    }
    Ok(draft)
}

#[derive(Clone, Debug)]
pub(super) struct Change {
    pub before: State,
    pub after: State,
}
impl Change {
    pub fn reverse(&self) -> Self {
        Self {
            before: self.after.clone(),
            after: self.before.clone(),
        }
    }
    pub fn rebase(&self, now: &State) -> Fallible<Self> {
        let old = &self.before;
        let wanted = &self.after;
        if old.ws != now.ws || wanted.ws != old.ws {
            return Err("这次调整属于另一个工作区".into());
        }
        let mut after = now.clone();
        if old.index != wanted.index {
            if now.index != old.index && now.index != wanted.index {
                return Err("另一窗口已切换个人布局，原预览仍保留".into());
            }
            after.index = wanted.index
        }
        if now.index != old.index && old.index == wanted.index && old.personal != wanted.personal {
            return Err("已切换个人布局。请重新选定目标，草稿已保留".into());
        }
        if old.personal.len() == wanted.personal.len() {
            for (i, (a, d)) in old.personal.iter().zip(&wanted.personal).enumerate() {
                if a == d {
                    continue;
                }
                let c = now.personal.get(i).ok_or("另一窗口已删除布局")?;
                if a.name != c.name && now.personal.len() != old.personal.len() {
                    return Err("个人布局顺序已变化，暂不合并".into());
                }
                after.personal[i] = patch(a, d, c)?;
            }
        } else if wanted.personal.len() == old.personal.len() + 1
            && wanted.personal.starts_with(&old.personal)
            && old.personal.len() == now.personal.len()
        {
            let copy = wanted.personal.last().unwrap().clone();
            now.unique(&copy.name, None)?;
            after.personal.push(copy)
        } else if old.personal.len() == wanted.personal.len() + 1
            && old.personal.starts_with(&wanted.personal)
            && old.personal.len() == now.personal.len()
            && old.personal.last() == now.personal.last()
        {
            after.personal.pop();
        } else if now.personal == old.personal {
            after.personal = wanted.personal.clone()
        } else {
            return Err("其他窗口已经编辑个人布局，撤销不会覆盖这些变化".into());
        }
        after.global = patch(&old.global, &wanted.global, &now.global)?;
        after.local = if old.local.is_none() && wanted.local.is_some() && now.local.is_some() {
            let mut start = old.profile().clone();
            if wanted.layout().variant.is_some()
                && now.layout().variant.is_some()
                && start.variant.is_none()
            {
                start.variant = Some(old.global.clone())
            }
            Some(patch(&start, wanted.layout(), now.layout())?)
        } else {
            patch(&old.local, &wanted.local, &now.local)?
        };
        if !after.valid() {
            return Err("合并后的工具位置冲突，预览已保留".into());
        }
        Ok(Self {
            before: now.clone(),
            after,
        })
    }
}
