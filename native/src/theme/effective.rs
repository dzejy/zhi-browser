use super::*;
use std::{
    collections::{HashMap, VecDeque},
    sync::mpsc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Graphics::Gdi::{COLOR_WINDOW, GetSysColor},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SystemParametersInfoW,
        },
    },
};

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct System {
    pub high: Option<bool>,
    pub reduce: bool,
}
impl System {
    fn read() -> Self {
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let mut animate = 1i32;
        // SAFETY: read-only queries with stack buffers of the documented sizes.
        unsafe {
            let high = if SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                (&mut contrast as *mut HIGHCONTRASTW).cast(),
                0,
            ) != 0
                && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
            {
                let c = GetSysColor(COLOR_WINDOW);
                let y = (c & 255) * 2126 + ((c >> 8) & 255) * 7152 + ((c >> 16) & 255) * 722;
                Some(y < 128 * 10000)
            } else {
                None
            };
            let reduce = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut animate as *mut i32).cast(),
                0,
            ) != 0
                && animate == 0;
            Self { high, reduce }
        }
    }
    pub fn resolve(self, mut look: Look, dark: bool) -> Look {
        if look.system {
            look.dark = dark
        }
        if let Some(dark) = self.high {
            look.dark = dark;
            look.solid = true;
            look.contrast = true
        }
        look.reduced |= self.reduce;
        look
    }
}
#[derive(Default)]
pub struct Images {
    ready: HashMap<String, (Rc<Wallpaper>, Instant)>,
    pub(super) errors: HashMap<String, String>,
    waiting: HashMap<String, mpsc::Receiver<Fallible<Wallpaper>>>,
    retired: VecDeque<Rc<Wallpaper>>,
    pub(super) system: System,
    sampled: Option<Instant>,
}
impl Images {
    fn sweep(&mut self, w: &mut Window, cx: &mut Cx) {
        // Do not drop an atlas entry while a second preview still references
        // the same decoded picture. Each wallpaper has only these three layers.
        let n = self.retired.len();
        for _ in 0..n {
            let picture = self.retired.pop_front().unwrap();
            if Rc::strong_count(&picture) > 1 {
                self.retired.push_back(picture);
                continue;
            }
            for layer in [&picture.photo, &picture.frost, &picture.veil] {
                cx.drop_image(layer.clone(), Some(w))
            }
        }
    }
    pub(super) fn retire(&mut self, photo: Rc<Wallpaper>) {
        if self.ready.values().any(|(r, _)| Rc::ptr_eq(r, &photo))
            || self.retired.iter().any(|r| Rc::ptr_eq(r, &photo))
        {
            return;
        }
        self.retired.push_back(photo)
    }
    pub(super) fn add(&mut self, key: String, photo: Rc<Wallpaper>) {
        self.errors.remove(&key);
        if let Some((old, _)) = self.ready.insert(key, (photo, Instant::now())) {
            self.retire(old)
        }
        while self.ready.len() > 4 {
            let Some(k) = self
                .ready
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            let (old, _) = self.ready.remove(&k).unwrap();
            self.retire(old)
        }
    }
    pub fn lookup(&self, key: Option<&str>) -> Option<Rc<Wallpaper>> {
        self.ready.get(key?).map(|v| v.0.clone())
    }
}
impl Core {
    pub fn project(&self, raw: Look, w: &Window) -> Look {
        let dark = matches!(
            w.appearance(),
            g::WindowAppearance::Dark | g::WindowAppearance::VibrantDark
        );
        self.skin.images.system.resolve(raw, dark)
    }
    pub fn colors(&self, ws: Id, w: &Window) -> Palette {
        Palette::from_look(&self.project(self.b.look(ws), w))
    }
    pub(super) fn prepare_picture(&mut self, key: Option<String>, w: &mut Window, cx: &mut Cx) {
        let mut refresh = false;
        let images = &mut self.skin.images;
        if images
            .sampled
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            let current = System::read();
            refresh = current.high != images.system.high || current.reduce != images.system.reduce;
            images.system = current;
            images.sampled = Some(Instant::now())
        }
        let mut done = vec![];
        for (id, rx) in &images.waiting {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(_) => done.push((id.clone(), Err("读取壁纸的后台任务已停止".into()))),
                Ok(answer) => done.push((id.clone(), answer)),
            }
        }
        for (id, answer) in done {
            images.waiting.remove(&id);
            match answer {
                Ok(image) => images.add(id, Rc::new(image)),
                Err(e) => {
                    images.errors.insert(id, e);
                }
            }
            refresh = true
        }
        images.sweep(w, cx);
        if let Some(key) = key {
            if let Some((_, at)) = images.ready.get_mut(&key) {
                *at = Instant::now()
            } else if !images.errors.contains_key(&key)
                && !images.waiting.contains_key(&key)
                && images.waiting.len() < 2
                && (images.ready.len() < 4
                    || images
                        .ready
                        .values()
                        .any(|(_, t)| t.elapsed().as_secs() >= 4))
            {
                let (tx, rx) = mpsc::sync_channel(1);
                images.waiting.insert(key.clone(), rx);
                let root = self.root.clone();
                self.tasks.spawn_blocking(move || {
                    let _ = tx.send(files::load(&root, &key));
                });
            }
        }
        if refresh {
            self.repaint()
        }
    }
}
/// Effective preferences are a projection for this paint only. Shared state is
/// never swapped for rendering.
impl Shell {
    pub fn previewing(&self) -> bool {
        self.stack
            .iter()
            .rev()
            .take_while(|l| l.target.workspace == self.ws)
            .any(|l| is_editor(&l.what))
            && self
                .workshop
                .draft
                .as_ref()
                .is_some_and(|d| d.base.ws == self.ws)
    }
    pub(crate) fn display_look(&self, c: &Core, w: &Window) -> Look {
        let preview = if self.previewing() {
            self.workshop
                .draft
                .as_ref()
                .filter(|d| d.preview)
                .map(|d| d.trial.look.clone())
        } else {
            None
        };
        c.project(preview.unwrap_or_else(|| c.b.look(self.ws)), w)
    }
    pub fn appearance(&self, c: &Core, w: &Window) -> (Look, Layout, Rc<Wallpaper>) {
        let mut look = c.b.look(self.ws);
        let mut layout = c.b.layout(self.ws).clone();
        let mut staged = None;
        if self.previewing()
            && let Some(edit) = &self.workshop.draft
            && edit.preview
        {
            layout = edit.trial.layout.clone();
            look = edit.trial.look.clone();
            if let Some(photo) = &self.workshop.photo
                && Some(&photo.stored.key) == look.wallpaper.as_ref()
            {
                staged = Some(photo.image.clone())
            }
        }
        let image = staged
            .or_else(|| c.skin.images.lookup(look.wallpaper.as_deref()))
            .unwrap_or_else(|| c.wallpaper.clone());
        (c.project(look, w), layout, image)
    }
}
