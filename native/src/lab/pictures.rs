//! Re-encode only pixels. Never keep the unredacted screenshot in a draft
//! after a crop or cover has replaced it, and never transmit a local path.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, Rgba, RgbaImage, imageops};
use std::{
    io::{Cursor, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, Prefix},
};

pub(super) fn make_png(id: Id, target: Target, encoded: &str) -> Fallible<Paper> {
    if encoded.len() > 29 * 1024 * 1024 {
        return Err("截图文件过大，请框选较小范围".into());
    }
    let raw = STANDARD.decode(encoded).map_err(|_| "截图传输不完整")?;
    prepare_png(id, target, &raw)
}
pub(super) fn prepare_png(id: Id, target: Target, raw: &[u8]) -> Fallible<Paper> {
    let mut img = decode(raw)?;
    let max = img.width().max(img.height());
    if max > 2560 {
        let w = img.width() * 2560 / max;
        let h = img.height() * 2560 / max;
        img = imageops::resize(&img, w.max(1), h.max(1), imageops::FilterType::Triangle);
    }
    encode(img, id, target)
}
fn decode(data: &[u8]) -> Fallible<RgbaImage> {
    if data.is_empty() || data.len() > 21 * 1024 * 1024 {
        return Err("请缩小截图范围".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(data), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(160 * 1024 * 1024);
    reader.limits(limits);
    let mut pixels = reader
        .decode()
        .map(|v| v.into_rgba8())
        .map_err(|_| "无法解码本次 PNG 截图")?;
    // Flatten before either resize or crop. Fully transparent RGB can
    // otherwise survive a model request despite being absent in preview.
    for pixel in pixels.pixels_mut() {
        if pixel.0[3] != 255 {
            *pixel = Rgba([23, 31, 46, 255]);
        }
    }
    Ok(pixels)
}
/// A transparent pixel must never carry hidden data in its RGB channels.
/// The panel previews these exact flattened pixels, also re-encoded without
/// the source image's metadata. Never return the original PNG to a client.
pub(crate) fn agent_png(data: &[u8]) -> Fallible<(Vec<u8>, RgbaImage)> {
    let mut pixels = decode(data)?;
    let mut edge = 1280;
    loop {
        let max = pixels.width().max(pixels.height());
        if max > edge {
            pixels = imageops::resize(
                &pixels,
                (pixels.width() * edge / max).max(1),
                (pixels.height() * edge / max).max(1),
                imageops::FilterType::Triangle,
            );
        }
        let mut buffer = Cursor::new(Vec::new());
        pixels
            .write_to(&mut buffer, ImageFormat::Png)
            .map_err(|_| "无法生成截图预览")?;
        let encoded = buffer.into_inner();
        if encoded.len() <= 448 * 1024 {
            return Ok((encoded, pixels));
        }
        edge = edge * 3 / 4;
        if edge < 192 {
            return Err("图片过大，请只选择所需范围".into());
        }
    }
}
fn encode(mut img: RgbaImage, id: Id, t: Target) -> Fallible<Paper> {
    loop {
        let (width, height) = img.dimensions();
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)
            .map_err(|_| "截图无法编码")?;
        let png = out.into_inner();
        if png.len() <= 4 * 1024 * 1024 {
            let item = Material::png(id, t, "所选截图", png)?;
            let aspect = width as f32 / height as f32;
            let max = width.max(height).max(900);
            let thumbnail = imageops::thumbnail(
                &img,
                (width * 900 / max).max(1),
                (height * 900 / max).max(1),
            );
            let raster = crate::paint::raster(thumbnail);
            return Ok(Paper {
                item,
                thumbnail: Some(Picture {
                    raster,
                    aspect,
                    width,
                    height,
                }),
                stamp: None,
            });
        }
        if width.max(height) < 256 {
            return Err("截图过大，请重新选择".into());
        }
        img = imageops::resize(
            &img,
            (width * 3 / 4).max(1),
            (height * 3 / 4).max(1),
            imageops::FilterType::Triangle,
        );
    }
}
pub(super) fn rect(text: &str) -> Fallible<[u32; 4]> {
    let values = text
        .split([',', '，', ' '])
        .filter(|s| !s.is_empty())
        .map(|s| number::<u32>(s, "矩形百分比"))
        .collect::<Fallible<Vec<_>>>()?;
    let [x, y, w, h]: [u32; 4] = values
        .try_into()
        .map_err(|_| "请填写四项百分比，例如 0,0,100,50")?;
    if w == 0 || h == 0 || x.saturating_add(w) > 100 || y.saturating_add(h) > 100 {
        return Err("矩形超出截图，请核对百分比与范围".into());
    }
    Ok([x, y, w, h])
}
pub(super) fn edit(
    raw: &[u8],
    id: Id,
    t: Target,
    percent: [u32; 4],
    cover: bool,
) -> Fallible<Paper> {
    let mut img = decode(raw)?;
    let (w, h) = img.dimensions();
    let [x, y, rw, rh] = percent;
    let (left, top) = (x * w / 100, y * h / 100);
    let (right, bottom) = (((x + rw) * w).div_ceil(100), ((y + rh) * h).div_ceil(100));
    if right > w || bottom > h || right <= left || bottom <= top {
        return Err("裁剪尺寸无效".into());
    }
    if cover {
        for y in top..bottom {
            for x in left..right {
                img.put_pixel(x, y, Rgba([23, 31, 46, 255]));
            }
        }
    } else {
        img = imageops::crop_imm(&img, left, top, right - left, bottom - top).to_image();
    }
    encode(img, id, t)
}

pub(super) fn local_file(path: &Path, allowed: &[&str], max: u64) -> Fallible<Vec<u8>> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    const BLOCKED: &str = "请选择本机已有的普通文件，不接受网络位置、设备或目录链接";
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err(BLOCKED.into());
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(BLOCKED.into());
    };
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| allowed.iter().any(|s| ext.eq_ignore_ascii_case(s)))
    {
        return Err(BLOCKED.into());
    }
    let drive = [letter as u16, 58, 92, 0];
    // SAFETY: drive is a valid null-terminated root, no network probing.
    if !matches!(
        unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(drive.as_ptr()) },
        2 | 3 | 6
    ) {
        return Err(BLOCKED.into());
    }
    let mut current = PathBuf::new();
    let mut held = Vec::new();
    let mut components = path.components().peekable();
    while let Some(part) = components.next() {
        current.push(part);
        match part {
            Component::ParentDir => return Err(BLOCKED.into()),
            Component::Normal(s) => {
                if s.to_string_lossy().contains(':') || s.to_string_lossy().ends_with([' ', '.']) {
                    return Err(BLOCKED.into());
                }
                if components.peek().is_none() {
                    break;
                }
                // Hold parent directories until the read finishes, refusing
                // replacement with a junction between validation and open.
                let parent = std::fs::OpenOptions::new()
                    .read(true)
                    .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .open(&current)
                    .map_err(|_| BLOCKED)?;
                let meta = parent.metadata().map_err(|_| BLOCKED)?;
                if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(BLOCKED.into());
                }
                held.push(parent);
            }
            _ => {}
        }
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| "无法打开所选文件，可能正被写入")?;
    let metadata = file.metadata().map_err(err)?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(BLOCKED.into());
    }
    let mut bytes = vec![];
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "未能完整读取所选文件")?;
    if bytes.len() as u64 > max {
        return Err("文件超过大小上限，请先选择较小的片段".into());
    }
    Ok(bytes)
}
pub(super) fn article(path: &Path, id: Id, t: Target) -> Fallible<Paper> {
    let bytes = local_file(path, &["txt", "csv", "md", "tsv"], 1024 * 1024)?;
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if bytes.len() % 2 != 0 {
            return Err("UTF-16 文档已截断".into());
        }
        let units = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                if bytes[0] == 0xff {
                    u16::from_le_bytes(*b)
                } else {
                    u16::from_be_bytes(*b)
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&units).map_err(|_| "UTF-16 文档编码无效")?
    } else {
        std::str::from_utf8(&bytes)
            .map_err(|_| "请选择 UTF-8 或带字节序标记的 UTF-16 文档")?
            .trim_start_matches('\u{feff}')
            .to_string()
    };
    if text.trim().is_empty() || text.contains('\0') {
        return Err("所选文件没有可用正文".into());
    }
    Ok(Paper {
        item: Material::text(id, t, "所选本地文件", "", &text).kind(Kind::File),
        thumbnail: None,
        stamp: None,
    })
}
pub(super) fn preview(m: &mut Panel, p: &Paper) {
    if let Some(pic) = &p.thumbnail {
        show(m, &p.item, pic);
    }
}
pub(super) fn show(m: &mut Panel, item: &Material, pic: &Picture) {
    m.image(pic.raster.clone(), pic.aspect, 312.);
    m.label(format!(
        "实际发送图像  {} × {}  ·  {} KiB",
        pic.width,
        pic.height,
        item.image_bytes().map_or(0, |b| b.len().div_ceil(1024))
    ));
}

/// Never substitute a newly edited screenshot for an older review, even if
/// the host id is the same. Failure to reconstruct the preview blocks send.
pub(super) fn reviewed(c: &Core, p: &Prepared) -> Fallible<HashMap<Id, Picture>> {
    let mut images = HashMap::new();
    let parent = match &p.plan {
        Plan::Round(r) => r.parent().and_then(|id| c.lab.run(p.key, id).ok()),
        Plan::Test(..) => None,
    };
    let first = p.previews().first().ok_or("缺少接收方")?;
    for item in first.materials().iter().filter(|v| v.kind == Kind::Image) {
        let pic = c
            .lab
            .drafts
            .get(&p.key)
            .and_then(|d| {
                d.papers
                    .iter()
                    .find(|v| v.item.id == item.id && v.item.same_image(item))
            })
            .and_then(|p| p.thumbnail.as_ref())
            .or_else(|| {
                let old = parent?;
                old.study
                    .materials()
                    .iter()
                    .find(|v| v.id == item.id && v.same_image(item))?;
                old.images.get(&item.id)
            })
            .ok_or("原图已变化或不再可见，请重新选择")?;
        images.insert(item.id, pic.clone());
    }
    if !images.is_empty() && matches!(&p.plan, Plan::Round(_)) {
        for preview in p.previews() {
            let cfg = c.lab_provider(preview.connection().id)?;
            let route = c.lab_route(p.key.target, cfg)?;
            if !c.lab.profiles.get(&cfg.id).is_some_and(|s| {
                s.proofs.iter().any(|proof| {
                    proof.capability() == Capability::Vision
                        && proof.valid(&c.research, cfg, p.key.target, &route)
                })
            }) {
                return Err(format!("请先在此项目验证 {} 的图片识别能力", cfg.name));
            }
        }
    }
    Ok(images)
}

impl Core {
    pub(super) fn lab_receive_image(&mut self, k: Key, id: Id, result: Fallible<Paper>) {
        if let Some(index) = self
            .lab
            .drafts
            .get(&k)
            .and_then(|d| d.papers.iter().position(|p| p.item.id == id))
        {
            let d = self.lab.draft(k);
            d.pending = d.pending.saturating_sub(1);
            match result {
                Ok(mut p) => {
                    p.item.version = d.papers[index].item.version.saturating_add(1);
                    d.papers[index] = p;
                    self.research.revoke_source(id);
                    self.lab
                        .msg(k, "已生成新截图，仅保留处理后的像素", Tone::Good);
                }
                Err(e) => self.lab.msg(k, e, Tone::Bad),
            }
        } else {
            self.lab_finish_grab(k, result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: Target = Target {
        workspace: 1,
        environment: 1,
        tab: 1,
        document: 1,
    };
    #[test]
    fn only_visible_pixels_reach_model_and_agent() {
        let mut source = RgbaImage::from_pixel(32, 16, Rgba([200, 99, 1, 255]));
        source.put_pixel(1, 1, Rgba([99, 42, 18, 0]));
        source.put_pixel(2, 1, Rgba([99, 42, 18, 50]));
        let mut png = Cursor::new(Vec::new());
        source.write_to(&mut png, ImageFormat::Png).unwrap();
        let paper = prepare_png(4, T, png.get_ref()).unwrap();
        let (agent, _) = agent_png(png.get_ref()).unwrap();
        for data in [paper.item.image_bytes().unwrap(), agent.as_slice()] {
            // Inspect the payload directly. Using decode() would perform
            // the same redaction again and could conceal a regression.
            let out = image::load_from_memory_with_format(data, ImageFormat::Png)
                .unwrap()
                .into_rgba8();
            assert_eq!(out.get_pixel(0, 0).0, [200, 99, 1, 255]);
            assert_eq!(out.get_pixel(1, 1).0, [23, 31, 46, 255]);
            assert_eq!(out.get_pixel(2, 1).0, [23, 31, 46, 255]);
        }
    }
    #[test]
    fn actual_crop_and_opaque_cover() {
        let img = RgbaImage::from_pixel(100, 40, Rgba([212, 111, 30, 255]));
        let source = encode(img, 9, T).unwrap();
        let covered = edit(
            source.item.image_bytes().unwrap(),
            9,
            T,
            rect("10，20，30，40").unwrap(),
            true,
        )
        .unwrap();
        let out = decode(covered.item.image_bytes().unwrap()).unwrap();
        assert_eq!(out.get_pixel(10, 8).0, [23, 31, 46, 255]);
        assert_eq!(out.get_pixel(9, 8).0, [212, 111, 30, 255]);
        let cropped = edit(
            covered.item.image_bytes().unwrap(),
            9,
            T,
            [10, 20, 30, 40],
            false,
        )
        .unwrap();
        let out = decode(cropped.item.image_bytes().unwrap()).unwrap();
        assert_eq!(out.dimensions(), (30, 16));
        assert!(out.pixels().all(|p| p.0 == [23, 31, 46, 255]));
        for bad in ["0,0,0,2", "20,0,99,90", "0,-2,1,1", "4294967295,0,1,1"] {
            assert!(rect(bad).is_err())
        }
    }
}
