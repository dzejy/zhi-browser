//! Snapshot only. No media source, title, transcript or continuous timeline
//! is saved. A resume point needs a deliberate action on the same webpage.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct Mark {
    pub key: [u8; 32],
    pub index: u16,
    pub duration: u32,
    pub position: u32,
}
impl Mark {
    pub fn valid(&self) -> bool {
        (1..=128).contains(&self.index)
            && self.duration <= 604800
            && self.position > 0
            && self.position < self.duration
    }
}
pub(super) fn key(url: &str) -> [u8; 32] {
    Sha256::digest(url.as_bytes()).into()
}
pub(super) fn next_midnight() -> u64 {
    let stamp = now();
    let offset = time::UtcOffset::current_local_offset().map_or(0, |v| v.whole_seconds()) as i64;
    stamp + (86_400_000 - (stamp as i64 + offset * 1000).rem_euclid(86_400_000)) as u64
}
pub(super) fn clock(seconds: u32) -> String {
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    if minutes < 60 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{}:{:02}:{seconds:02}", minutes / 60, minutes % 60)
    }
}
#[derive(Default)]
pub(super) struct State {
    pub ready: bool,
    pub playing: bool,
    pub count: u16,
    pub index: u16,
    pub duration: u32,
    pub position: u32,
    pub captions: u16,
    pub protected: bool,
    pub error: u8,
    pub pip: (u32, u32),
}
impl State {
    pub fn mark(&self, key: [u8; 32]) -> Fallible<Mark> {
        let point = Mark {
            key,
            index: self.index,
            duration: self.duration,
            position: self.position,
        };
        if !self.ready || self.protected || !point.valid() {
            return Err("仅可记录普通、已播放且时长已知的媒体进度".into());
        }
        Ok(point)
    }
    pub fn problem(&self) -> Option<&'static str> {
        Some(match self.error {
            1 => "网页中断了播放，请回到播放器重新开始。",
            2 => "媒体网络中断。请先核对原环境的线路。",
            3 => "媒体解码失败。请核对编码格式和当前设备支持。",
            4 => "无法读取媒体来源或格式。请核对当前线路，再到原站选择可用格式。",
            _ => return None,
        })
    }
}
impl Live {
    pub(super) fn update_media(&mut self, v: &Value) {
        if !v["media_count"].is_number() {
            return;
        }
        let read = |key: &str, max: u64| number(&v[key]).min(max);
        let count = read("media_count", 128) as u16;
        self.active = flag(&v["playing"]);
        self.media_seen = count > 0;
        self.pip = flag(&v["pip"]);
        self.captions = flag(&v["captions"]);
        self.player = State {
            count,
            ready: flag(&v["media_ready"]),
            playing: flag(&v["selected_playing"]),
            protected: flag(&v["protected_media"]),
            index: read("media_index", count as u64) as u16,
            duration: read("media_duration", 604800) as u32,
            position: read("media_position", 604800) as u32,
            captions: read("caption_count", 128) as u16,
            error: read("media_error", 4) as u8,
            pip: (
                read("pip_width", 65535) as u32,
                read("pip_height", 65535) as u32,
            ),
        };
        self.media = Playback {
            volume: read("volume", 100) as u8,
            rate: read("rate", 400).max(25) as u16,
            subtitle: (self.player.captions > 0)
                .then(|| read("caption_index", self.player.captions as u64) as u16),
        };
    }
}
