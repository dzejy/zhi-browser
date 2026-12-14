//! Convert a deliberately small DER subset to Windows CNG PUBLIC key blobs.
//! Windows performs key validation and signature verification. No private key,
//! certificate store, network retrieval or external executable is involved.
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::*;

const RSA_ALGORITHM: &[u8] = b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x01\x05\x00";
const P256_ALGORITHM: &[u8] =
    b"\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07";

fn der<'a>(data: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    let (&kind, remaining) = data.split_first()?;
    if kind != tag {
        return None;
    }
    let (&first, mut tail) = remaining.split_first()?;
    let len = match first {
        0..=127 => usize::from(first),
        0x81 => {
            let (&n, next) = tail.split_first()?;
            if n < 128 {
                return None;
            }
            tail = next;
            usize::from(n)
        }
        0x82 => {
            let (size, next) = tail.split_at_checked(2)?;
            if size[0] == 0 {
                return None;
            }
            tail = next;
            usize::from(u16::from_be_bytes([size[0], size[1]]))
        }
        _ => return None,
    };
    let (value, next) = tail.split_at_checked(len)?;
    *data = next;
    Some(value)
}
fn sequence(mut input: &[u8]) -> Option<&[u8]> {
    let result = der(&mut input, 0x30)?;
    input.is_empty().then_some(result)
}
fn integer<'a>(seq: &mut &'a [u8]) -> Option<&'a [u8]> {
    let bytes = der(seq, 2)?;
    match *bytes.first()? {
        0 if *bytes.get(1)? >= 128 => Some(&bytes[1..]),
        1..=127 => Some(bytes),
        _ => None,
    }
}
fn parse(kind: u32, spki: &[u8], sig: &[u8], pinned_legacy: bool) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut seq = sequence(spki)?;
    let alg = der(&mut seq, 0x30)?;
    let point = der(&mut seq, 3)?.strip_prefix(&[0])?;
    if !seq.is_empty() {
        return None;
    }
    let mut blob = Vec::with_capacity(544);
    if kind == 2 && alg == RSA_ALGORITHM {
        let mut key = sequence(point)?;
        let n = integer(&mut key)?;
        let e = integer(&mut key)?;
        if !key.is_empty()
            || !(matches!(n.len(), 256 | 384 | 512) || pinned_legacy && n.len() == 128)
            || n[0] < 128
            || n.last()? & 1 == 0
            || e.len() > 4
            || e.last()? & 1 == 0
            || e == [1]
            || sig.len() != n.len()
        {
            return None;
        }
        // BCRYPT_RSAKEY_BLOB contains little-endian header words, followed by
        // the big-endian public exponent and modulus with no DER sign byte.
        for word in [
            BCRYPT_RSAPUBLIC_MAGIC,
            n.len() as u32 * 8,
            e.len() as u32,
            n.len() as u32,
            0,
            0,
        ] {
            blob.extend_from_slice(&word.to_le_bytes());
        }
        blob.extend_from_slice(e);
        blob.extend_from_slice(n);
        Some((blob, sig.to_vec()))
    } else if kind == 3 && alg == P256_ALGORITHM {
        if point.len() != 65 || point[0] != 4 {
            return None;
        }
        blob.extend_from_slice(&BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
        blob.extend_from_slice(&32u32.to_le_bytes());
        blob.extend_from_slice(&point[1..]);
        let mut pair = sequence(sig)?;
        let mut raw = vec![0u8; 64];
        for dest in raw.as_chunks_mut::<32>().0 {
            let n = integer(&mut pair)?;
            if n.len() > 32 {
                return None;
            }
            dest[32 - n.len()..].copy_from_slice(n);
        }
        pair.is_empty().then_some((blob, raw))
    } else {
        None
    }
}

pub(super) fn verify(
    kind: u32,
    spki: &[u8],
    sig: &[u8],
    digest: &[u8; 32],
    pinned_legacy: bool,
) -> bool {
    let Some((key, signature)) = parse(kind, spki, sig, pinned_legacy) else {
        return false;
    };
    let rsa = kind == 2;
    let (algorithm, format) = if rsa {
        (BCRYPT_RSA_ALGORITHM, BCRYPT_RSAPUBLIC_BLOB)
    } else {
        (BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_ECCPUBLIC_BLOB)
    };
    let mut provider = null_mut();
    let mut public = null_mut();
    let padding = BCRYPT_PKCS1_PADDING_INFO {
        pszAlgId: BCRYPT_SHA256_ALGORITHM,
    };
    // SAFETY: constant algorithm names are NUL-terminated by windows-sys.
    // Inputs and padding remain live throughout synchronous calls. Both
    // handles are process-local and released exactly once on every path.
    unsafe {
        if BCryptOpenAlgorithmProvider(&mut provider, algorithm, null(), 0) != 0 {
            return false;
        }
        let imported = BCryptImportKeyPair(
            provider,
            null_mut(),
            format,
            &mut public,
            key.as_ptr(),
            key.len() as u32,
            0,
        ) == 0;
        let verified = imported
            && BCryptVerifySignature(
                public,
                if rsa {
                    std::ptr::from_ref(&padding).cast()
                } else {
                    null()
                },
                digest.as_ptr(),
                32,
                signature.as_ptr(),
                signature.len() as u32,
                if rsa { BCRYPT_PAD_PKCS1 } else { 0 },
            ) == 0;
        if imported {
            BCryptDestroyKey(public);
        }
        BCryptCloseAlgorithmProvider(provider, 0);
        verified
    }
}
