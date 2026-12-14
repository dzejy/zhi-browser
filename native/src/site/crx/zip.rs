//! Bounded read-only ZIP subset for signed packages. Never creates a file.
//! Only the manifest, selected locale and explicitly supported assets are
//! inflated, into caller-limited buffers. Duplicate or ambiguous names fail.
use flate2::{Decompress, FlushDecompress, Status};
use std::collections::{BTreeMap, BTreeSet};

struct Entry<'a> {
    method: u16,
    crc: u32,
    uncompressed: usize,
    body: &'a [u8],
}
pub(super) struct Entries<'a>(BTreeMap<&'a str, Entry<'a>>);

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn take<'a>(bytes: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
    let (value, next) = bytes.split_at_checked(length)?;
    *bytes = next;
    Some(value)
}
fn extra(mut bytes: &[u8]) -> Option<()> {
    if bytes.len() > 8192 {
        return None;
    }
    while !bytes.is_empty() {
        let head = take(&mut bytes, 4)?;
        // No zip64, alternate names, patching or encryption extensions.
        if matches!(u16_at(head, 0)?, 1 | 0x000f | 0x0017 | 0x7075 | 0x9901) {
            return None;
        }
        take(&mut bytes, u16_at(head, 2)? as usize)?;
    }
    Some(())
}
fn safe(name: &str) -> bool {
    if name.is_empty() || name.len() > 256 {
        return false;
    }
    let key = name.strip_suffix('/').unwrap_or(name);
    key.split('/')
        .enumerate()
        .all(|(i, part)| i < 16 && super::rules::ordinary_name(part))
}

impl<'a> Entries<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        Self::bounded(bytes, super::MAX_IMAGE, 64 * 1024 * 1024)
    }
    pub(super) fn paths(&self) -> impl Iterator<Item = &&'a str> {
        self.0.keys()
    }
    pub(super) fn bounded(bytes: &'a [u8], limit: usize, budget: usize) -> Option<Self> {
        if bytes.len() > limit || bytes.len() < 22 {
            return None;
        }
        let start = bytes.len().saturating_sub(65535 + 22);
        let end = (start..=bytes.len() - 22)
            .rev()
            .find(|&i| bytes[i..].starts_with(b"PK\x05\x06"))?;
        let tail = &bytes[end..];
        let count = u16_at(tail, 10)?;
        if u32_at(tail, 4)? != 0
            || u16_at(tail, 8)? != count
            || !(1..=2048).contains(&count)
            || u16_at(tail, 20)? as usize != tail.len() - 22
        {
            return None;
        }
        let index = u32_at(tail, 16)? as usize;
        let mut directory = bytes.get(index..end)?;
        if u32_at(tail, 12)? as usize != directory.len() {
            return None;
        }
        let mut paths = BTreeSet::new();
        let mut result = BTreeMap::new();
        let mut regions = Vec::with_capacity(count as usize);
        let mut total = 0usize;
        for _ in 0..count {
            let head = take(&mut directory, 46)?;
            if !head.starts_with(b"PK\x01\x02") || u16_at(head, 34)? != 0 {
                return None;
            }
            let flags = u16_at(head, 8)?;
            let method = u16_at(head, 10)?;
            if flags & !0x080e != 0 || !matches!(method, 0 | 8) || (method == 0 && flags & 6 != 0) {
                return None;
            }
            let crc = u32_at(head, 16)?;
            let compressed = u32_at(head, 20)? as usize;
            let plain = u32_at(head, 24)? as usize;
            if method == 0 && compressed != plain || plain > 20 * 1024 * 1024 {
                return None;
            }
            total = total.checked_add(plain)?;
            if total > budget {
                return None;
            }
            let raw = take(&mut directory, u16_at(head, 28)? as usize)?;
            let name = std::str::from_utf8(raw).ok()?;
            if !safe(name)
                || flags & 0x800 == 0 && !name.is_ascii()
                || !paths.insert(name.trim_end_matches('/').to_lowercase())
            {
                return None;
            }
            extra(take(&mut directory, u16_at(head, 30)? as usize)?)?;
            take(&mut directory, u16_at(head, 32)? as usize)?;
            let attrs = u32_at(head, 38)?;
            let kind = (attrs >> 16) & 0xf000;
            if !matches!(kind, 0 | 0x4000 | 0x8000)
                || attrs & 0x400 != 0
                || (kind == 0x4000 || attrs & 16 != 0) && !name.ends_with('/')
                || name.ends_with('/') && (plain != 0 || kind == 0x8000)
            {
                return None;
            }
            let offset = u32_at(head, 42)? as usize;
            let mut item = bytes.get(offset..index)?;
            let local = take(&mut item, 30)?;
            if !local.starts_with(b"PK\x03\x04")
                || local[4..12] != head[6..14]
                || local[12..14] != head[14..16]
                || take(&mut item, u16_at(local, 26)? as usize)? != raw
            {
                return None;
            }
            // Local size and CRC must agree, or be blank before a descriptor.
            let fields = &head[16..28];
            if &local[14..26] != fields && !(flags & 8 != 0 && local[14..26] == [0; 12]) {
                return None;
            }
            extra(take(&mut item, u16_at(local, 28)? as usize)?)?;
            let body = take(&mut item, compressed)?;
            if flags & 8 != 0 {
                if item.starts_with(b"PK\x07\x08") {
                    take(&mut item, 4)?;
                }
                if take(&mut item, 12)? != fields {
                    return None;
                }
            }
            regions.push((offset, index - item.len()));
            if !name.ends_with('/') {
                result.insert(
                    name,
                    Entry {
                        method,
                        crc,
                        uncompressed: plain,
                        body,
                    },
                );
            }
        }
        if !directory.is_empty() || !result.contains_key("manifest.json") {
            return None;
        }
        regions.sort_unstable();
        let mut next = 0;
        for (start, end) in regions {
            if start != next || end <= start {
                return None;
            }
            next = end;
        }
        (next == index).then_some(Self(result))
    }
    pub(super) fn contains(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    pub(super) fn read(&self, path: &str, limit: usize) -> Option<Vec<u8>> {
        let entry = self.0.get(path)?;
        if entry.uncompressed > limit {
            return None;
        }
        let content = if entry.method == 0 {
            entry.body.to_vec()
        } else {
            let mut decoder = Decompress::new(false);
            let mut buf = vec![0u8; entry.uncompressed + 1];
            if decoder
                .decompress(entry.body, &mut buf, FlushDecompress::Finish)
                .ok()?
                != Status::StreamEnd
                || decoder.total_in() != entry.body.len() as u64
                || decoder.total_out() != entry.uncompressed as u64
            {
                return None;
            }
            buf.truncate(entry.uncompressed);
            buf
        };
        (crc32fast::hash(&content) == entry.crc).then_some(content)
    }
}
