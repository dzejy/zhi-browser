//! Local CRX3 reader. Only authenticated bytes from the same in-memory image
//! reach the manifest parser. No extraction, update fetches or shell handlers.
//! Format: https://chromium.googlesource.com/chromium/src/+/main/components/crx_file/crx3.proto
//! Algorithm selection: components/crx_file/crx_verifier.cc (RSA PKCS#1, not PSS).
mod signatures;
#[cfg(test)]
mod tests;
mod zip;

use super::{Fallible, rules};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_IMAGE: usize = 32 * 1024 * 1024;
const HEADER_LIMIT: usize = 512 * 1024;
// Production publisher SPKI hash in Chromium's verifier. Never accept its test key.
// This is an additional proof on these bytes, not a current listing or safety verdict.
const PUBLISHER: &str = "61f7f2a6bfcf74cd0bc1fe2497cc9b04254c658f79f2145392867ea8366367cf";

#[derive(Clone, Serialize, Deserialize)]
pub struct Signature {
    pub id: String,
    pub developer_hash: String,
    pub image_hash: String,
    pub publisher: bool,
}

pub struct Archive<'a> {
    pub signature: Signature,
    entries: zip::Entries<'a>,
}
impl<'a> Archive<'a> {
    pub fn open(image: &'a [u8]) -> Fallible<Self> {
        if image.len() > MAX_IMAGE || image.len() < 12 || !image.starts_with(b"Cr24") {
            return Err("CRX 文件头错误或超过 32 MiB，未安装".into());
        }
        if image[4..8] != 3u32.to_le_bytes() {
            return Err("仅支持带签名的 CRX3。较早格式未安装".into());
        }
        let n = u32::from_le_bytes(image[8..12].try_into().unwrap()) as usize;
        if n == 0 || n > HEADER_LIMIT || n + 12 >= image.len() {
            return Err("CRX3 清单头长度异常".into());
        }
        let (header, archive) = image[12..].split_at(n);
        if header
            .windows(4)
            .any(|chunk| chunk == b"PK\x05\x06" || chunk == b"PK\x06\x06" || chunk == b"PK\x06\x07")
        {
            return Err("CRX3 包头包含歧义的存档标记".into());
        }
        let (developer, publisher) = authenticate(header, archive, false)
            .ok_or("CRX3 开发者签名、公钥或扩展标识无法核验。已阻止加载")?;
        let signature = Signature {
            id: developer[..16]
                .iter()
                .flat_map(|n| [char::from(b'a' + (*n >> 4)), char::from(b'a' + (*n & 15))])
                .collect(),
            developer_hash: hex(&developer),
            image_hash: rules::digest(image),
            publisher,
        };
        let entries =
            zip::Entries::parse(archive).ok_or("CRX3 内部文件名、压缩方式或大小不受支持")?;
        Ok(Self { signature, entries })
    }
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains(name)
    }
    pub fn image(&self, name: &str, limit: usize) -> Fallible<Vec<u8>> {
        self.entries
            .read(name, limit)
            .ok_or_else(|| "签名包中的图片缺失、校验错误或超过上限".into())
    }
    pub fn text(&self, name: &str, limit: usize) -> Fallible<String> {
        let content = self
            .entries
            .read(name, limit)
            .ok_or("签名包中的资源缺失、校验错误或超过上限")?;
        let source = String::from_utf8(content).map_err(|_| "签名包中的文本必须使用 UTF-8")?;
        if source.contains('\0') {
            return Err("签名包中的文本含二进制内容".into());
        }
        Ok(source.trim_start_matches('\u{feff}').to_owned())
    }
}
fn hex(value: &[u8]) -> String {
    let mut result = String::with_capacity(value.len() * 2);
    for &n in value {
        const CHARS: &[u8; 16] = b"0123456789abcdef";
        result.push(CHARS[(n >> 4) as usize] as char);
        result.push(CHARS[(n & 15) as usize] as char);
    }
    result
}

// All fields accepted in this version are length-delimited protobuf fields.
// Reject overlong varints, duplicate singular fields and unknown wire types.
fn varint(bytes: &mut &[u8]) -> Option<u32> {
    let mut v = 0;
    for shift in (0..=28).step_by(7) {
        let (&n, tail) = bytes.split_first()?;
        *bytes = tail;
        if shift == 28 && n > 15 || shift > 0 && n == 0 {
            return None;
        }
        v |= u32::from(n & 127) << shift;
        if n < 128 {
            return Some(v);
        }
    }
    None
}
fn field<'a>(bytes: &mut &'a [u8]) -> Option<(u32, &'a [u8])> {
    let tag = varint(bytes)?;
    if tag < 10 || tag & 7 != 2 {
        return None;
    }
    let n = varint(bytes)? as usize;
    let (value, tail) = bytes.split_at_checked(n)?;
    *bytes = tail;
    Some((tag >> 3, value))
}
fn proof(mut input: &[u8]) -> Option<(&[u8], &[u8])> {
    let (mut key, mut signature) = (None, None);
    while !input.is_empty() {
        match field(&mut input)? {
            (1, v) if key.is_none() && (48..=4096).contains(&v.len()) => key = Some(v),
            (2, v) if signature.is_none() && (8..=512).contains(&v.len()) => signature = Some(v),
            _ => return None,
        }
    }
    Some((key?, signature?))
}
fn signed_digest(signed: &[u8], archive: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"CRX3 SignedData\0");
    hash.update((signed.len() as u32).to_le_bytes());
    hash.update(signed);
    hash.update(archive);
    hash.finalize().into()
}
fn authenticate(mut header: &[u8], archive: &[u8], tampermonkey: bool) -> Option<([u8; 32], bool)> {
    let mut proofs = vec![];
    let mut signed = None;
    let mut has_catalog = false;
    while !header.is_empty() {
        match field(&mut header)? {
            (kind @ (2 | 3), v) if proofs.len() < 8 => proofs.push((kind, proof(v)?)),
            (4, _) if !has_catalog => has_catalog = true, // unsigned catalog never used
            (10000, v) if signed.is_none() => signed = Some(v),
            _ => return None,
        }
    }
    let signed = signed?;
    let mut ids = signed;
    let (number, id) = field(&mut ids)?;
    if number != 1 || id.len() != 16 || !ids.is_empty() {
        return None;
    }
    let digest = signed_digest(signed, archive);
    let mut developer = None;
    let mut publisher = false;
    for (kind, (spki, sig)) in proofs {
        let key: [u8; 32] = Sha256::digest(spki).into();
        // Only inside the store catalogue, with the independent pinned
        // P-256 publisher proof required by catalogue() below.
        let legacy = tampermonkey
            && key[..16] == *id
            && hex(&key) == "373655aa417ca59e949cf1b3cfe15a5e0b3b21f464932156359f705531029c93";
        if !signatures::verify(kind, spki, sig, &digest, legacy) {
            return None;
        }
        if key[..16] == *id && developer.replace(key).is_some() {
            return None;
        }
        if kind == 3 && hex(&key) == PUBLISHER {
            publisher = true
        }
    }
    Some((developer?, publisher))
}

/// The larger bound applies only to the built-in catalogue after both proofs
/// and the exact public key have been authenticated. Regular imports keep
/// their existing limits. Chrome derives the unpacked ID from the public key.
pub(super) fn catalogue<'a>(image: &'a [u8], expected: &str) -> Fallible<(Archive<'a>, String)> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    const LIMIT: usize = 48 * 1024 * 1024;
    if image.len() > LIMIT || image.len() < 12 || !image.starts_with(b"Cr24\x03\0\0\0") {
        return Err("扩展签名包头无效".into());
    }
    let n = u32::from_le_bytes(image[8..12].try_into().unwrap()) as usize;
    if n == 0 || n > HEADER_LIMIT || 12 + n >= image.len() {
        return Err("扩展签名包不完整".into());
    }
    let (mut header, zip) = image[12..].split_at(n);
    let (developer, true) =
        authenticate(header, zip, expected == "dhdgffkkebhmkfjojejmpbldmpobfkfo")
            .ok_or("扩展签名核验未通过")?
    else {
        return Err("没有有效的商店发布证明".into());
    };
    let id: String = developer[..16]
        .iter()
        .flat_map(|n| [char::from(b'a' + (*n >> 4)), char::from(b'a' + (*n & 15))])
        .collect();
    if id != expected {
        return Err("扩展 ID 与所选官方应用不一致".into());
    }
    let mut key = None;
    while !header.is_empty() {
        let (kind, value) = field(&mut header).ok_or("扩展签名字段异常")?;
        if matches!(kind, 2 | 3) {
            let (spki, _) = proof(value).ok_or("开发者公钥缺失")?;
            if <[u8; 32]>::from(Sha256::digest(spki)) == developer {
                key = Some(STANDARD.encode(spki));
            }
        }
    }
    let entries = zip::Entries::bounded(zip, LIMIT, 160 * 1024 * 1024)
        .ok_or("签名目录包含异常文件或超出容量")?;
    let signature = Signature {
        id,
        developer_hash: hex(&developer),
        image_hash: rules::digest(image),
        publisher: true,
    };
    Ok((
        Archive { signature, entries },
        key.ok_or("无匹配的发布者公钥")?,
    ))
}
impl<'a> Archive<'a> {
    pub(super) fn paths(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.entries.paths().copied()
    }
}
