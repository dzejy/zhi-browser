//! No wall image is needed for an exported layout. Importing a layout cannot
//! cause the application to open or fetch a referenced file. Wallpaper bytes
//! are normalized in the background before the first frame or disk write.
use super::*;
use image::{ImageFormat, ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read},
};

const IMAGE_MAX: usize = 20 * 1024 * 1024;
const MANIFEST_MAX: usize = 128 * 1024;
const FORMAT: &str = "zhi-layout-v1";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    format: String,
    plan: Design,
}
pub fn valid_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn key_path(root: &Path, key: &str) -> Fallible<PathBuf> {
    if !valid_key(key) {
        return Err("壁纸标识无效".into());
    }
    Ok(root.join("Appearance").join(format!("{key}.jpg")))
}
fn input(path: &Path, max: usize) -> Fallible<Vec<u8>> {
    let file = zhi_data::open_local(path).map_err(|e| e.to_string())?;
    let mut bytes = vec![];
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取本机文件失败")?;
    if bytes.is_empty() || bytes.len() > max {
        return Err("文件为空或超过大小限制".into());
    }
    Ok(bytes)
}
pub fn directory(root: &Path, key: &str) -> Fallible<PathBuf> {
    let dir = root.join(key);
    zhi_data::check_local(&dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|_| "无法创建本地目录")?;
    zhi_data::check_local(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}
fn decode(raw: &[u8]) -> Fallible<image::DynamicImage> {
    if raw.len() > IMAGE_MAX {
        return Err("图片不能超过 20 MiB".into());
    }
    let format = image::guess_format(raw).map_err(|_| "请选择 PNG、JPG 或 WebP 图片")?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err("不支持该图片格式".into());
    }
    let (w, h) = ImageReader::with_format(Cursor::new(raw), format)
        .into_dimensions()
        .map_err(|_| "无法读取图片尺寸")?;
    if w == 0 || h == 0 || w.max(h) > 8192 || w as u64 * h as u64 > 24_000_000 {
        return Err("图片超过 2400 万像素或单边 8192 像素".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(raw), format);
    let mut limit = image::Limits::default();
    limit.max_alloc = Some(144 * 1024 * 1024);
    limit.max_image_width = Some(8192);
    limit.max_image_height = Some(8192);
    reader.limits(limit);
    let img = reader
        .decode()
        .map_err(|_| "图片不完整或已损坏，保留原壁纸")?;
    Ok(if w.max(h) > 3200 {
        img.resize(3200, 3200, FilterType::Triangle)
    } else {
        img
    })
}
#[derive(Clone)]
pub(super) struct Stored {
    pub key: String,
    pub bytes: Arc<[u8]>,
}
impl Stored {
    pub fn save(&self, root: &Path) -> Fallible {
        let path = key_path(root, &self.key)?;
        directory(root, "Appearance")?;
        if digest(&self.bytes) != self.key {
            return Err("壁纸内容在预览后发生异常".into());
        }
        if path.try_exists().map_err(|_| "无法检查本地壁纸")? {
            if digest(&input(&path, IMAGE_MAX)?) != self.key {
                return Err("已有壁纸文件发生变化，已保留原件。请改用另一张图片".into());
            }
        } else {
            zhi_data::write_local_new(&path, &self.bytes).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
pub(super) struct Picture {
    pub contents: Stored,
    pub surface: Wallpaper,
}
pub(super) fn wallpaper(bytes: Vec<u8>) -> Fallible<Picture> {
    let raw = decode(&bytes)?.into_rgb8();
    let mut jpeg = vec![];
    JpegEncoder::new_with_quality(&mut jpeg, 94)
        .encode_image(&raw)
        .map_err(|_| "无法处理这张壁纸")?;
    let surface = Wallpaper::from_image(decode(&jpeg)?);
    let key = digest(&jpeg);
    Ok(Picture {
        surface,
        contents: Stored {
            key,
            bytes: jpeg.into(),
        },
    })
}
pub(super) fn file(path: &Path) -> Fallible<Picture> {
    wallpaper(input(path, IMAGE_MAX)?)
}
pub(super) fn load(root: &Path, key: &str) -> Fallible<Wallpaper> {
    let bytes = input(&key_path(root, key)?, IMAGE_MAX)?;
    if digest(&bytes) != key {
        return Err("壁纸校验不符，暂用内置背景".into());
    }
    Ok(Wallpaper::from_image(decode(&bytes)?))
}
pub(super) fn serialize(mut plan: Design) -> Fallible<Vec<u8>> {
    plan.look.wallpaper = None;
    plan.layout.variant = None;
    if !plan.valid() {
        return Err("请检查布局名称与尺寸".into());
    }
    serde_json::to_vec_pretty(&Bundle {
        format: FORMAT.to_owned(),
        plan,
    })
    .map_err(|_| "布局编码失败".into())
}
pub(super) fn export(root: &Path, plan: Design) -> Fallible<PathBuf> {
    let data = serialize(plan)?;
    let path = directory(root, "Exports")?.join(format!("Zhi-Layout-{}.zhilayout", now()));
    zhi_data::write_local_new(&path, &data).map_err(|e| e.to_string())?;
    Ok(path)
}
pub(super) fn parse(bytes: &[u8]) -> Fallible<Design> {
    if bytes.len() > MANIFEST_MAX {
        return Err("布局文件超过 128 KiB".into());
    }
    let record: Bundle =
        serde_json::from_slice(bytes).map_err(|_| "请使用智浏览器导出的 .zhilayout 文件")?;
    let source: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "布局格式错误")?;
    if source != serde_json::to_value(&record).map_err(|_| "布局格式错误")?
        || record.format != FORMAT
        || !record.plan.valid()
        || record.plan.look.wallpaper.is_some()
    {
        return Err("此文件含未知设置、不在范围内的值或外部资源，已取消导入".into());
    }
    Ok(record.plan)
}
pub(super) fn import(path: &Path) -> Fallible<Design> {
    parse(&input(path, MANIFEST_MAX)?)
}
