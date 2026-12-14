//! Synthetic archives only. CNG creates disposable, process-local test keys.
//! No certificate store, user credentials or installed extension is consulted.
use super::*;
use std::{
    io::Write,
    ptr::{null, null_mut},
};
use windows_sys::Win32::Security::Cryptography::*;

fn archive(files: &[(&str, &[u8])], compress: bool) -> Vec<u8> {
    let mut body = vec![];
    let mut index = vec![];
    let word = |buf: &mut Vec<u8>, v: u16| buf.extend(v.to_le_bytes());
    let dword = |buf: &mut Vec<u8>, v: u32| buf.extend(v.to_le_bytes());
    for &(name, plain) in files {
        let bytes = if compress {
            let mut writer =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
            writer.write_all(plain).unwrap();
            writer.finish().unwrap()
        } else {
            plain.to_vec()
        };
        let mut common = vec![];
        for value in [20, 0x800, if compress { 8 } else { 0 }, 0, 0] {
            word(&mut common, value)
        }
        dword(&mut common, crc32fast::hash(plain));
        dword(&mut common, bytes.len() as u32);
        dword(&mut common, plain.len() as u32);
        word(&mut common, name.len() as u16);
        word(&mut common, 0);
        index.extend(b"PK\x01\x02");
        word(&mut index, 20);
        index.extend_from_slice(&common);
        index.extend([0u8; 10]);
        dword(&mut index, body.len() as u32);
        index.extend(name.as_bytes());
        body.extend(b"PK\x03\x04");
        body.extend(common);
        body.extend(name.as_bytes());
        body.extend(bytes);
    }
    let offset = body.len() as u32;
    body.extend_from_slice(&index);
    body.extend(b"PK\x05\x06");
    dword(&mut body, 0);
    word(&mut body, files.len() as u16);
    word(&mut body, files.len() as u16);
    dword(&mut body, index.len() as u32);
    dword(&mut body, offset);
    word(&mut body, 0);
    body
}

#[test]
fn zip_names_bounds_and_both_headers_must_agree() {
    for compressed in [false, true] {
        let mut bytes = archive(
            &[("manifest.json", b"{}"), ("lib/test.js", b"void 0")],
            compressed,
        );
        let files = zip::Entries::parse(&bytes).unwrap();
        assert_eq!(files.read("manifest.json", 2).unwrap(), b"{}");
        assert_eq!(files.read("lib/test.js", 12).unwrap(), b"void 0");
        assert!(files.read("lib/test.js", 3).is_none());
        assert!(files.read("other.js", 32).is_none());
        bytes[43] ^= 1;
        assert!(
            zip::Entries::parse(&bytes)
                .unwrap()
                .read("manifest.json", 24)
                .is_none()
        );
        bytes[30] = b'z';
        assert!(zip::Entries::parse(&bytes).is_none());
    }
    for name in [
        "../lib.js",
        "/script.js",
        "x\\test.js",
        "script.js:code",
        "MANIFEST.json",
        "file./a.js",
    ] {
        assert!(
            zip::Entries::parse(&archive(&[("manifest.json", b"{}"), (name, b"")], false))
                .is_none()
        );
    }
    let bytes = archive(&[("manifest.json", b"{}")], false);
    for n in 0..bytes.len() {
        assert!(zip::Entries::parse(&bytes[..n]).is_none())
    }
}

fn asn(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = body.len();
    if n < 128 {
        out.push(n as u8)
    } else if n < 256 {
        out.extend([0x81, n as u8])
    } else {
        out.push(0x82);
        out.extend((n as u16).to_be_bytes())
    }
    out.extend(body);
    out
}
fn number(bytes: &[u8]) -> Vec<u8> {
    let slice = &bytes[bytes.iter().position(|v| *v != 0).unwrap()..];
    if slice[0] >= 128 {
        asn(2, &[&[0u8][..], slice].concat())
    } else {
        asn(2, slice)
    }
}
fn message(n: u32, data: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    for mut value in [n * 8 + 2, data.len() as u32] {
        while value >= 128 {
            out.push((value as u8) | 128);
            value >>= 7;
        }
        out.push(value as u8)
    }
    out.extend(data);
    out
}

struct TestKey {
    rsa: bool,
    provider: BCRYPT_ALG_HANDLE,
    key: BCRYPT_KEY_HANDLE,
    spki: Vec<u8>,
}
impl Drop for TestKey {
    fn drop(&mut self) {
        // SAFETY: the fixture is the sole owner of the two ephemeral handles.
        unsafe {
            BCryptDestroyKey(self.key);
            BCryptCloseAlgorithmProvider(self.provider, 0);
        }
    }
}
impl TestKey {
    fn new(rsa: bool) -> Self {
        let (alg, format, bits) = if rsa {
            (BCRYPT_RSA_ALGORITHM, BCRYPT_RSAPUBLIC_BLOB, 2048)
        } else {
            (BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_ECCPUBLIC_BLOB, 256)
        };
        let mut provider = null_mut();
        let mut key = null_mut();
        let mut output = vec![0u8; 640];
        let mut count = 0;
        // SAFETY: all names are Win32 constants and only the public half is exported.
        unsafe {
            assert_eq!(
                BCryptOpenAlgorithmProvider(&mut provider, alg, null(), 0),
                0
            );
            assert_eq!(BCryptGenerateKeyPair(provider, &mut key, bits, 0), 0);
            assert_eq!(BCryptFinalizeKeyPair(key, 0), 0);
            assert_eq!(
                BCryptExportKey(
                    key,
                    null_mut(),
                    format,
                    output.as_mut_ptr(),
                    output.len() as u32,
                    &mut count,
                    0
                ),
                0
            );
        }
        output.truncate(count as usize);
        let spki = if rsa {
            let exp = u32::from_le_bytes(output[8..12].try_into().unwrap()) as usize;
            let alg = b"\x30\x0d\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x01\x05\x00";
            let public = asn(
                0x30,
                &[number(&output[24 + exp..]), number(&output[24..24 + exp])].concat(),
            );
            let bits = asn(3, &[vec![0], public].concat());
            asn(0x30, &[alg.to_vec(), bits].concat())
        } else {
            let mut spki=b"\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00\x04".to_vec();
            spki.extend(&output[8..]);
            spki
        };
        Self {
            rsa,
            provider,
            key,
            spki,
        }
    }
    fn image(&self, zip: &[u8], different_id: bool) -> Vec<u8> {
        let mut id = Sha256::digest(&self.spki)[..16].to_vec();
        if different_id {
            id[4] ^= 1
        }
        let header = message(1, &id);
        let digest = signed_digest(&header, zip);
        let padding = BCRYPT_PKCS1_PADDING_INFO {
            pszAlgId: BCRYPT_SHA256_ALGORITHM,
        };
        let mut output = [0u8; 512];
        let mut count = 0;
        // SAFETY: this test key remains live and output is large enough for both test algorithms.
        unsafe {
            assert_eq!(
                BCryptSignHash(
                    self.key,
                    if self.rsa {
                        std::ptr::from_ref(&padding).cast()
                    } else {
                        null()
                    },
                    digest.as_ptr(),
                    32,
                    output.as_mut_ptr(),
                    512,
                    &mut count,
                    if self.rsa { BCRYPT_PAD_PKCS1 } else { 0 }
                ),
                0
            );
        }
        let sig = if self.rsa {
            output[..count as usize].to_vec()
        } else {
            assert_eq!(count, 64);
            asn(
                0x30,
                &[number(&output[..32]), number(&output[32..64])].concat(),
            )
        };
        let proof = [message(1, &self.spki), message(2, &sig)].concat();
        let body = [
            message(if self.rsa { 2 } else { 3 }, &proof),
            message(10000, &header),
        ]
        .concat();
        [
            b"Cr24\x03\0\0\0".to_vec(),
            (body.len() as u32).to_le_bytes().to_vec(),
            body,
            zip.to_vec(),
        ]
        .concat()
    }
}

#[test]
fn signed_packages_check_id_payload_and_update_key_without_extraction() {
    let fixture = super::super::tests::fixture();
    let file = fixture.join("local.crx");
    let make = |version: &str| {
        let manifest =
            serde_json::json!({"name":"合成阅读工具","manifest_version":3,"version":version,
            "content_scripts":[{"matches":["https://example.test/*"],"js":["read.js"]}]})
            .to_string();
        archive(
            &[
                ("manifest.json", manifest.as_bytes()),
                ("read.js", b"void 0"),
            ],
            true,
        )
    };
    let mut previous = None;
    for rsa in [false, true] {
        let key = TestKey::new(rsa);
        let zip = make("1.0");
        let mut image = key.image(&zip, false);
        let parsed = Archive::open(&image).unwrap();
        assert_eq!(parsed.signature.id.len(), 32);
        assert!(!parsed.signature.publisher);
        assert_eq!(parsed.text("read.js", 12).unwrap(), "void 0");
        std::fs::write(&file, &image).unwrap();
        let first = rules::import(file.to_str().unwrap(), true).unwrap();
        assert!(first.verify() && first.signature.is_some());
        if let Some(ref other) = previous {
            assert!(first.can_replace(other).is_err())
        }
        std::fs::write(&file, key.image(&make("1.1"), false)).unwrap();
        let second = rules::import(file.to_str().unwrap(), true).unwrap();
        assert!(second.can_replace(&first).is_ok());
        assert!(first.can_replace(&second).is_err());
        assert!(Archive::open(&key.image(&zip, true)).is_err());
        let offset = image.len() - zip.len();
        image[offset + 44] ^= 1;
        assert!(Archive::open(&image).is_err());
        image[offset + 44] ^= 1;
        image[offset - 32] ^= 1;
        assert!(Archive::open(&image).is_err());
        let theme=archive(&[("manifest.json",br#"{"name":"Palette","version":"1","manifest_version":3,"theme":{"colors":{"toolbar":[7,11,14]}}}"#)],true);
        std::fs::write(&file, key.image(&theme, false)).unwrap();
        let rules::Selection::Theme(offer) = rules::select(file.to_str().unwrap(), true).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (*offer).take(),
            ("Palette".into(), Some(0x070b0e), None, None)
        );
        previous = Some(first);
    }
    assert_eq!(std::fs::read_dir(&fixture).unwrap().count(), 1);
}
