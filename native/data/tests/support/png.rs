//! Tiny synthetic PNG fixture shared by the data and recovery rehearsals.
use flate2::{Compression, Crc, write::ZlibEncoder};
use std::io::Write;

fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

pub fn png(width: u32, height: u32, rows: &[u8], comment: bool, tail: bool) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut bytes, b"IHDR", &header);
    if comment {
        chunk(&mut bytes, b"tEXt", b"private\0metadata");
    }
    let mut encoded = ZlibEncoder::new(Vec::new(), Compression::default());
    encoded.write_all(rows).unwrap();
    let mut raw = encoded.finish().unwrap();
    if tail {
        raw.extend_from_slice(b"unexpected data");
    }
    for piece in raw.chunks(5) {
        chunk(&mut bytes, b"IDAT", piece);
    }
    chunk(&mut bytes, b"IEND", &[]);
    bytes
}

pub fn sample() -> Vec<u8> {
    png(
        1,
        2,
        &[0, 16, 64, 128, 255, 1, 20, 42, 86, 255],
        false,
        false,
    )
}
