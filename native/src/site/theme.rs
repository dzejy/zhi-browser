//! Chrome and 4.0 data-only themes. Convert the selected bytes to a preview
//! offer for the native theme editor. No extension is installed or executed.
use super::*;
use image::{ImageFormat, ImageReader};
use std::io::Cursor;

const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_PIXELS: u64 = 24_000_000;
const COLORS: [(&str, &str); 10] = [
    ("frame", "窗口边框"),
    ("toolbar", "工具栏"),
    ("ntp_background", "新标签页"),
    ("ntp_link", "新标签页链接"),
    ("button_background", "按钮底色"),
    ("tab_text", "标签文字"),
    ("tab_background_text", "后台标签文字"),
    ("bookmark_text", "书签文字"),
    ("ntp_text", "正文文字"),
    ("toolbar_button_icon", "工具图标"),
];
const IMAGES: [(&str, &str); 4] = [
    ("theme_ntp_background", "首页背景"),
    ("theme_frame", "窗口边框图"),
    ("theme_toolbar", "工具栏图"),
    ("theme_ntp_attribution", "来源标识"),
];

struct Color {
    key: &'static str,
    label: &'static str,
    rgb: u32,
}
struct Picture {
    label: &'static str,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}
pub(super) struct Offer {
    title: String,
    version: String,
    source: String,
    signature: Option<crx::Signature>,
    colors: Vec<Color>,
    images: Vec<Picture>,
    base: Option<usize>,
    accent: Option<usize>,
    wallpaper: Option<usize>,
    notices: Vec<String>,
}

fn rgb(value: &Value) -> Option<u32> {
    let channels = value.as_array()?;
    if !(3..=4).contains(&channels.len()) {
        return None;
    }
    if let Some(a) = channels.get(3)
        && !(0.0..=1.0).contains(&a.as_f64()?)
    {
        return None;
    }
    let mut result = 0;
    for channel in &channels[..3] {
        let n = channel.as_f64()?;
        if !(0.0..=255.0).contains(&n) {
            return None;
        }
        result = (result << 8) | n.round() as u32;
    }
    Some(result)
}

fn picture(label: &'static str, name: &str, bytes: Vec<u8>, pixels: u64) -> Fallible<Picture> {
    let expected = match name
        .rsplit_once('.')
        .map(|v| v.1.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => ImageFormat::Png,
        Some("jpg" | "jpeg") => ImageFormat::Jpeg,
        Some("webp") => ImageFormat::WebP,
        _ => return Err("图片类型不受支持".into()),
    };
    if bytes.len() > MAX_BYTES || image::guess_format(&bytes).ok() != Some(expected) {
        return Err("文件内容与图片类型不符".into());
    }
    let (w, h) = ImageReader::with_format(Cursor::new(&bytes), expected)
        .into_dimensions()
        .map_err(|_| "无法读取图像尺寸")?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 || u64::from(w) * u64::from(h) > pixels {
        return Err("图片尺寸或整组像素数超过限制".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), expected);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    reader.decode().map_err(|_| "图片损坏或解码超出限制")?;
    Ok(Picture {
        label,
        width: w,
        height: h,
        bytes,
    })
}

pub(super) fn offer(
    profile: Bundle,
    json: &Value,
    read: impl Fn(&str, usize) -> Fallible<Vec<u8>>,
) -> Fallible<Offer> {
    let theme = &json["theme"];
    if !theme.is_object() || !matches!(json["manifest_version"].as_u64(), Some(2 | 3)) {
        return Err("仅支持本机第二或第三版清单中的独立主题".into());
    }
    for key in [
        "permissions",
        "optional_permissions",
        "host_permissions",
        "optional_host_permissions",
        "content_scripts",
        "background",
        "action",
        "browser_action",
        "page_action",
        "options_page",
        "options_ui",
        "web_accessible_resources",
        "externally_connectable",
        "chrome_url_overrides",
        "declarative_net_request",
        "devtools_page",
        "commands",
        "oauth2",
    ] {
        if !json[key].is_null() && !json[key].as_array().is_some_and(Vec::is_empty) {
            return Err("该主题额外请求权限或执行代码，未读取资源".into());
        }
    }
    let mut colors = vec![];
    let mut notices = vec![];
    for (key, label) in COLORS {
        let value = &theme["colors"][key];
        if value.is_null() {
            continue;
        }
        if let Some(rgb) = rgb(value) {
            colors.push(Color { key, label, rgb })
        } else {
            notices.push(format!("{label}颜色格式不受支持"))
        }
    }
    let mut images = vec![];
    let mut remaining = MAX_BYTES;
    let mut pixels = MAX_PIXELS;
    let mut wallpaper = None;
    for (key, label) in IMAGES {
        let image = &theme["images"][key];
        if image.is_null() {
            continue;
        }
        let Some(raw) = image
            .as_str()
            .or_else(|| image["200"].as_str())
            .or_else(|| image["100"].as_str())
        else {
            notices.push(format!("无法识别{label}的分辨率设置"));
            continue;
        };
        // A Chrome path may be relative with forward or backward slashes.
        // Validation happens before any disk or archive read.
        let normalized = raw.replace('\\', "/");
        let name = normalized.strip_prefix("./").unwrap_or(&normalized);
        if name.len() > 256 || name.split('/').any(|part| !rules::ordinary_name(part)) {
            notices.push(format!("{label}超出允许目录或路径无效"));
            continue;
        }
        let data = read(name, remaining).and_then(|bytes| {
            if bytes.len() > remaining {
                return Err("图片总量超过 20 MiB".into());
            }
            picture(label, name, bytes, pixels)
        });
        match data {
            Ok(image) => {
                pixels -= u64::from(image.width) * u64::from(image.height);
                remaining -= image.bytes.len();
                if key == "theme_ntp_background" {
                    wallpaper = Some(images.len())
                }
                images.push(image);
            }
            Err(reason) => notices.push(format!("{label}未读入。{reason}")),
        }
    }
    if colors.is_empty() && images.is_empty() {
        return Err(notices
            .into_iter()
            .next()
            .unwrap_or_else(|| "没有识别到可预览的主题色或背景图片".into()));
    }
    let first = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| colors.iter().position(|color| color.key == *key))
    };
    let base = first(&["frame", "toolbar", "ntp_background"]);
    let accent = first(&["ntp_link", "button_background", "toolbar_button_icon"]);
    Ok(Offer {
        title: profile.title,
        version: profile.version,
        source: profile.source,
        signature: profile.signature,
        colors,
        images,
        base,
        accent,
        wallpaper,
        notices,
    })
}

impl Offer {
    pub(super) fn color(&mut self, accent: bool, index: Option<usize>) -> Fallible {
        if index.is_some_and(|i| i >= self.colors.len()) {
            return Err("配色已改变，请重新核对".into());
        }
        if accent {
            self.accent = index
        } else {
            self.base = index
        }
        Ok(())
    }
    pub(super) fn image(&mut self, index: Option<usize>) -> Fallible {
        if index.is_some_and(|i| i >= self.images.len()) {
            return Err("图片已改变，请重新核对".into());
        }
        self.wallpaper = index;
        Ok(())
    }
    fn ready(&self) -> bool {
        self.wallpaper.is_some() || self.base.is_some() || self.accent.is_some()
    }
    pub(super) fn panel(&self, m: &mut Panel, t: Target, tool: Tool, lumen: bool) {
        let go = |task| intent(t, tool, task);
        m.section(format!("{}  ·  {}", self.title, self.version));
        if let Some(sig) = &self.signature {
            let label = if sig.publisher {
                "商店与开发者签名"
            } else {
                "开发者签名"
            };
            m.status(format!("{} · 已核对{label}", self.source), Tone::Good);
            m.paragraph(format!("扩展 ID  {}\nSHA-256  {}", sig.id, sig.image_hash));
        } else {
            m.status("本机解包主题 · 未核验开发者签名", Tone::Warn)
        }
        m.explain(
            if lumen {
                "炫保留雪山首页与玻璃层次，以选定颜色调整底色与光彩。"
            } else {
                "雅沿用清晰的分区与细边，将主色用于选中项和重点控件。"
            },
            Tone::Subtle,
        );
        m.explain("只使用选中的颜色和一张图片。其余纹理、透明度、文字对比、对齐与平铺由当前外观决定。不会安装扩展。",Tone::Subtle);
        if !self.colors.is_empty() {
            for (accent, index, label) in [(false, self.base, "底色"), (true, self.accent, "主色")]
            {
                let choice = index.and_then(|i| self.colors.get(i)).map_or_else(
                    || "不导入".to_string(),
                    |c| format!("{}  #{:06X}", c.label, c.rgb),
                );
                m.section(format!("{label}  ·  {choice}"));
                m.palette(
                    self.colors
                        .iter()
                        .enumerate()
                        .map(|(i, color)| {
                            (
                                format!("{}作为{label}  #{:06X}", color.label, color.rgb),
                                (color.rgb << 8) | 255,
                                go(Task::ThemeColor(accent, Some(i))),
                                Some(i) == index,
                            )
                        })
                        .collect(),
                );
                if index.is_some() {
                    m.key(
                        &format!("不导入{label}"),
                        go(Task::ThemeColor(accent, None)),
                    );
                }
            }
        }
        if !self.images.is_empty() {
            m.section("选一张作为首页壁纸");
            for (i, image) in self.images.iter().enumerate() {
                m.button(
                    if self.wallpaper == Some(i) {
                        "✓"
                    } else {
                        "▧"
                    },
                    image.label,
                    format!("{} × {}", image.width, image.height),
                    go(Task::ThemeImage(Some(i))),
                );
            }
            m.key("不导入图片", go(Task::ThemeImage(None)));
        }
        for note in &self.notices {
            m.explain(note, Tone::Warn)
        }
        if self.ready() {
            m.action("在主题编辑器中预览", go(Task::PreviewTheme))
        } else {
            m.status("先选择一种颜色或图片", Tone::Subtle)
        }
    }
    pub(super) fn take(self) -> (String, Option<u32>, Option<u32>, Option<Vec<u8>>) {
        let base = self.base.map(|i| self.colors[i].rgb);
        let accent = self.accent.map(|i| self.colors[i].rgb);
        let wallpaper = self
            .wallpaper
            .and_then(|index| self.images.into_iter().nth(index))
            .map(|v| v.bytes);
        (self.title, base, accent, wallpaper)
    }
}
