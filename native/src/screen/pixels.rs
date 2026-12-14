//! One input format. Only the reconstructed, flattened RGBA image leaves the editor.
//! The pixel reservation is shared with pins until the last consumer lets go.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageDecoder, ImageEncoder, Rgba, RgbaImage, codecs::png, imageops};
use std::{
    io::Cursor,
    sync::atomic::{AtomicUsize, Ordering},
};

const LIMIT: usize = 32 * 1024 * 1024;
const MAX_AREA: u64 = 32_000_000;
static IN_USE: AtomicUsize = AtomicUsize::new(0);

pub(super) struct Reservation(usize);
impl Reservation {
    pub fn claim(area: u64) -> Fallible<Arc<Self>> {
        // Immutable source, a working plane and codec scratch, two encoded
        // versions, texture tiles and upload. Reserve before decoding.
        let bytes = area as usize * 12
            + (area.min(5_000_000) as usize * 12)
            + ((area as usize * 5 + 65536).min(LIMIT)) * 2;
        IN_USE
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes)
                    .filter(|&size| size <= 768 * 1024 * 1024)
            })
            .map_err(|_| "截图内存已满，请先关闭其他贴图或清理草稿")?;
        Ok(Arc::new(Self(bytes)))
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        IN_USE.fetch_sub(self.0, Ordering::AcqRel);
    }
}
pub(super) struct Raw {
    pub img: RgbaImage,
    pub memory: Arc<Reservation>,
}
pub(super) struct Output {
    pub original: Arc<Raw>,
    pub w: u32,
    pub h: u32,
    pub png: Arc<[u8]>,
    pub tiles: Vec<(Rect, RgbaImage)>,
    pub marks: Vec<Mark>,
    pub redo: Vec<Mark>,
}
pub(super) fn decode(source: Input) -> Fallible<Output> {
    let data = match source {
        Input::Body(encoded) => {
            if encoded.len() > 28 * 1024 * 1024 {
                return Err("截图结果超过内核上限".into());
            }
            STANDARD
                .decode(encoded)
                .map_err(|_| "截图编码无效，请在网页加载完成后重试")?
        }
        Input::Note(bytes) => bytes,
    };
    if data.len() > LIMIT {
        return Err("图片过大，请截取更小区域".into());
    }
    let mut decoder = png::PngDecoder::new(Cursor::new(data)).map_err(|_| "没有收到完整的 PNG")?;
    let (w, h) = decoder.dimensions();
    let area = w as u64 * h as u64;
    if w > 32767 || h > 32767 || area == 0 || area > MAX_AREA {
        return Err("图像超过 3200 万像素或单边 32767，请缩小范围".into());
    }
    let memory = Reservation::claim(area)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(160 * 1024 * 1024);
    limits.max_image_height = Some(h);
    limits.max_image_width = Some(w);
    decoder.set_limits(limits).map_err(|_| "图片大小不支持")?;
    let mut img = image::DynamicImage::from_decoder(decoder)
        .map_err(|_| "图片数据不完整")?
        .into_rgba8();
    // Composite transparent pixels. No hidden RGB survives the capture.
    for pixel in img.pixels_mut() {
        let a = pixel[3] as u16;
        if a != 255 {
            for c in 0..3 {
                pixel[c] = ((pixel[c] as u16 * a + 255 * (255 - a) + 127) / 255) as u8
            }
            pixel[3] = 255;
        }
    }
    flatten(Arc::new(Raw { img, memory }), vec![], vec![])
}
pub(super) fn flatten(original: Arc<Raw>, marks: Vec<Mark>, redo: Vec<Mark>) -> Fallible<Output> {
    if marks.len() > 64 || marks.iter().map(|m| m.path.len()).sum::<usize>() > 16000 {
        return Err("本图标注已达上限，先保存或撤销一部分".into());
    }
    let (mut w, mut h) = original.img.dimensions();
    let mut img = None;
    if !marks.is_empty() {
        let mut edited = original.img.clone();
        let mut origin = (0u32, 0u32);
        for mark in &marks {
            let (a, b, l, t, r, d) = points(mark, w, h)?;
            if mark.brush == Brush::Crop {
                if r - l < 2 || d - t < 2 {
                    return Err("裁剪范围过小，请重新拖动".into());
                }
                origin = (origin.0 + l, origin.1 + t);
                w = r - l;
                h = d - t;
            } else {
                let mut ink = Surface {
                    buffer: &mut edited,
                    w,
                    h,
                    x: origin.0,
                    y: origin.1,
                };
                ink.draw(mark, a, b, l, t, r, d)?
            }
        }
        img = Some(if origin == (0, 0) && (w, h) == edited.dimensions() {
            edited
        } else {
            imageops::crop_imm(&edited, origin.0, origin.1, w, h).to_image()
        })
    }
    let image = img.as_ref().unwrap_or(&original.img);
    let mut bytes = Vec::new();
    png::PngEncoder::new_with_quality(
        &mut bytes,
        png::CompressionType::Fast,
        png::FilterType::Adaptive,
    )
    .write_image(image.as_raw(), w, h, image::ExtendedColorType::Rgba8)
    .map_err(|_| "PNG 生成失败，已保留原图")?;
    if bytes.len() > LIMIT {
        return Err("编码结果超过 32 MiB。请先减小截图范围".into());
    }
    let scale = (5_000_000.0 / (w as f64 * h as f64)).sqrt().min(1.);
    let scaled;
    let preview = if scale < 1. {
        scaled = imageops::resize(
            image,
            ((w as f64 * scale) as u32).max(1),
            ((h as f64 * scale) as u32).max(1),
            imageops::FilterType::Triangle,
        );
        &scaled
    } else {
        image
    };
    let (pw, ph) = preview.dimensions();
    let mut tiles = vec![];
    let unit = 1536;
    for y in (0..ph).step_by(unit) {
        for x in (0..pw).step_by(unit) {
            let tw = (pw - x).min(unit as u32);
            let th = (ph - y).min(unit as u32);
            let region = rect(
                x as f32 / pw as f32,
                y as f32 / ph as f32,
                tw as f32 / pw as f32,
                th as f32 / ph as f32,
            );
            tiles.push((region, imageops::crop_imm(preview, x, y, tw, th).to_image()))
        }
    }
    Ok(Output {
        original,
        w,
        h,
        png: Arc::from(bytes),
        tiles,
        marks,
        redo,
    })
}
type Bounds = (Pt, Pt, u32, u32, u32, u32);
fn points(mark: &Mark, w: u32, h: u32) -> Fallible<Bounds> {
    let a = *mark.path.first().ok_or("空标注")?;
    let b = *mark.path.last().ok_or("空标注")?;
    if mark.path.iter().any(|p| p.0 >= w || p.1 >= h) {
        return Err("画布已调整，请在图片内重新标注".into());
    }
    Ok((
        a,
        b,
        a.0.min(b.0),
        a.1.min(b.1),
        a.0.max(b.0) + 1,
        a.1.max(b.1) + 1,
    ))
}
struct Surface<'a> {
    buffer: &'a mut RgbaImage,
    w: u32,
    h: u32,
    x: u32,
    y: u32,
}
impl Surface<'_> {
    fn paint(&mut self, x: i32, y: i32, rgb: u32, amount: u32) {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return;
        }
        let p = self
            .buffer
            .get_pixel_mut(self.x + x as u32, self.y + y as u32);
        for c in 0..3 {
            p[c] = ((p[c] as u32 * (255 - amount) + ((rgb >> (16 - c * 8)) & 255) * amount + 127)
                / 255) as u8
        }
    }
    fn line(&mut self, a: (i32, i32), b: (i32, i32), size: i32, c: u32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n = dx.abs().max(dy.abs()).max(1);
        let radius = size / 2;
        for step in 0..=n {
            let (x, y) = (a.0 + step * dx / n, a.1 + step * dy / n);
            for i in -radius..=radius {
                for j in -radius..=radius {
                    if i * i + j * j <= radius * radius {
                        self.paint(x + i, y + j, c, 255)
                    }
                }
            }
        }
    }
    fn draw(&mut self, mark: &Mark, a: Pt, b: Pt, l: u32, t: u32, r: u32, d: u32) -> Fallible {
        let size = mark.weight.clamp(2, 12) as i32;
        let color = mark.rgb;
        let pt = |(x, y): Pt| (x as i32, y as i32);
        let (start, end) = (pt(a), pt(b));
        match mark.brush {
            Brush::Pixel => {
                let step = (size * 5).clamp(18, 60) as u32;
                for y in (t..d).step_by(step as usize) {
                    for x in (l..r).step_by(step as usize) {
                        let mut avg = [0u32; 3];
                        let end_x = (x + step).min(r);
                        let end_y = (y + step).min(d);
                        for j in y..end_y {
                            for i in x..end_x {
                                let p = self.buffer.get_pixel(self.x + i, self.y + j);
                                for c in 0..3 {
                                    avg[c] += p[c] as u32
                                }
                            }
                        }
                        let area = (end_y - y) * (end_x - x);
                        let mean = avg.map(|v| ((v / area) & 0xf8) as u8);
                        for j in y..end_y {
                            for i in x..end_x {
                                self.buffer.put_pixel(
                                    self.x + i,
                                    self.y + j,
                                    Rgba([mean[0], mean[1], mean[2], 255]),
                                )
                            }
                        }
                    }
                }
            }
            Brush::Mask | Brush::Light => {
                for j in t..d {
                    for i in l..r {
                        if mark.brush == Brush::Mask {
                            self.buffer
                                .put_pixel(self.x + i, self.y + j, Rgba([29, 33, 43, 255]))
                        } else {
                            self.paint(i as i32, j as i32, color, 76)
                        }
                    }
                }
            }
            Brush::Frame => {
                let mid = (start.0, end.1);
                let other = (end.0, start.1);
                for (from, to) in [(start, mid), (mid, end), (end, other), (other, start)] {
                    self.line(from, to, size, color)
                }
            }
            Brush::Pen => {
                self.line(start, start, size, color);
                for p in mark.path.windows(2) {
                    self.line(pt(p[0]), pt(p[1]), size, color)
                }
            }
            Brush::Arrow => {
                self.line(start, end, size, color);
                let angle = ((end.1 - start.1) as f32).atan2((end.0 - start.0) as f32);
                let wing = (size * 6) as f32;
                for a in [angle - 0.48, angle + 0.48] {
                    self.line(
                        end,
                        (
                            end.0 - (wing * a.cos()) as i32,
                            end.1 - (wing * a.sin()) as i32,
                        ),
                        size,
                        color,
                    )
                }
            }
            Brush::Text => {
                let width = if r - l < 24 { self.w - l } else { r - l };
                let (width, height, mask) =
                    labels(&mark.text, size, width.min(2048), (self.h - t).min(600))?;
                for y in 0..height {
                    for x in 0..width {
                        let coverage = mask[(y * width + x) as usize] as u32;
                        if coverage > 0 {
                            self.paint((l + x) as i32, (t + y) as i32, color, coverage)
                        }
                    }
                }
            }
            Brush::Crop | Brush::Hand => return Err("请先选择标注工具".into()),
        }
        Ok(())
    }
}

fn labels(text: &str, weight: i32, width: u32, height: u32) -> Fallible<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};
    if text.trim().is_empty() || text.chars().count() > 140 || text.contains('\0') {
        return Err("文字标注需要 1 至 140 个字".into());
    }
    let utf = text.encode_utf16().collect::<Vec<_>>();
    let family = "Microsoft YaHei UI\0".encode_utf16().collect::<Vec<_>>();
    let mut header = BITMAPINFO::default();
    header.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    header.bmiHeader.biWidth = width as i32;
    header.bmiHeader.biHeight = -(height as i32);
    header.bmiHeader.biPlanes = 1;
    header.bmiHeader.biBitCount = 32;
    header.bmiHeader.biCompression = BI_RGB;
    let mut pixels = std::ptr::null_mut();
    // SAFETY: memory-only DC, private top-down 32bpp DIB, bounded dimensions.
    // GDI is flushed before reading. Restore selected objects before deletion.
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return Err("系统字体服务忙".into());
        }
        let bmp = CreateDIBSection(
            dc,
            &header,
            DIB_RGB_COLORS,
            &mut pixels,
            std::ptr::null_mut(),
            0,
        );
        let font = CreateFontW(
            -(weight * 4 + 12),
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            family.as_ptr(),
        );
        let result = if !bmp.is_null() && !font.is_null() && !pixels.is_null() {
            let prior = SelectObject(dc, bmp);
            let old = SelectObject(dc, font);
            let count = (width * height) as usize;
            std::ptr::write_bytes(pixels.cast::<u32>(), 0, count);
            let mut box_ = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            SetTextColor(dc, 0xffffff);
            SetBkMode(dc, TRANSPARENT as i32);
            let flags = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
            let measured = DrawTextW(
                dc,
                utf.as_ptr(),
                utf.len() as i32,
                &mut box_,
                flags | DT_CALCRECT,
            );
            let fits = measured > 0 && box_.bottom <= height as i32 && box_.right <= width as i32;
            box_.right = width as i32;
            box_.bottom = height as i32;
            let drawn = fits && DrawTextW(dc, utf.as_ptr(), utf.len() as i32, &mut box_, flags) > 0;
            let done = GdiFlush() != 0;
            SelectObject(dc, old);
            SelectObject(dc, prior);
            if drawn && done {
                let alpha = std::slice::from_raw_parts(pixels.cast::<u32>(), count)
                    .iter()
                    .map(|p| *p as u8)
                    .collect();
                Ok((width, height, alpha))
            } else {
                Err("此处放不下整段文字，请换个位置或减小字号".into())
            }
        } else {
            Err("无法分配文字图层".into())
        };
        if !font.is_null() {
            DeleteObject(font);
        }
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        result
    }
}
