//! Java LZ4BlockInputStream framing (Anvil scheme 4). Each block has
//! its own token, lengths and checksum. This differs from an LZ4 frame.
//! Format reference: https://github.com/lz4/lz4-java/tree/master/src/java/net/jpountz
use xxhash_rust::xxh32::xxh32;

const HEADER: usize = 21;
const RAW: u8 = 0x10;
const LZ4: u8 = 0x20;
const SEED: u32 = 0x9747_b28c;

/// Decode a complete chunk stream, including its mandatory empty last block.
pub fn decode(mut input: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let (header, rest) = input
            .split_at_checked(HEADER)
            .ok_or("truncated LZ4Block header")?;
        if &header[..8] != b"LZ4Block" {
            return Err("invalid LZ4Block magic".into());
        }
        let method = header[8] & 0xf0;
        let capacity = 1_usize << (10 + (header[8] & 15));
        let word = |i| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
        let packed = word(9) as usize;
        let size = word(13) as usize;
        let checksum = word(17);
        if packed == 0 && size == 0 {
            if method != RAW || checksum != 0 || !rest.is_empty() {
                return Err("invalid LZ4Block terminator or trailing bytes".into());
            }
            return Ok(out);
        }
        if size == 0 || packed == 0 || size > capacity || size > limit - out.len() {
            return Err("invalid or excessive LZ4Block length".into());
        }
        let (data, tail) = rest
            .split_at_checked(packed)
            .ok_or("truncated LZ4Block data")?;
        let start = out.len();
        match method {
            RAW if packed == size => out.extend_from_slice(data),
            LZ4 if packed < size && size <= packed.saturating_mul(255) => {
                out.resize(start + size, 0);
                let actual = lz4_flex::block::decompress_into(data, &mut out[start..])
                    .map_err(|e| format!("invalid LZ4 block: {e}"))?;
                if actual != size {
                    return Err(format!("expected {size} LZ4 bytes, decoded {actual}"));
                }
            }
            _ => return Err("invalid LZ4Block method or size pair".into()),
        }
        // StreamingXXHash32.asChecksum() in lz4-java uses the low 28 bits.
        // Confirmed with streams produced by both 1.8.0 and 1.10.1.
        if xxh32(&out[start..], SEED) & 0x0fff_ffff != checksum {
            return Err("LZ4Block checksum mismatch".into());
        }
        input = tail;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::region::{
        EXTERNAL_FLAG, HEADER_BYTES, REGION_SCHEME_LZ4, RegionError, RegionFile, SECTOR_BYTES,
    };
    use omt_nbt::Tag;
    use std::path::Path;

    // Generated with LZ4BlockOutputStream(blockSize=65536, syncFlush=true)
    // for synthetic NBT {foo:[B; 300 zeroes]}. A flush just before TAG_End
    // exercises a compressed block followed by a one-byte raw block.
    const JAVA_STREAM: &[u8] = &[
        76, 90, 52, 66, 108, 111, 99, 107, 38, 25, 0, 0, 0, 57, 1, 0, 0, 98, 47, 251, 10, 239, 10,
        0, 0, 7, 0, 3, 102, 111, 111, 0, 0, 1, 44, 0, 1, 0, 255, 20, 80, 0, 0, 0, 0, 0, 76, 90, 52,
        66, 108, 111, 99, 107, 22, 1, 0, 0, 0, 1, 0, 0, 0, 185, 207, 42, 10, 0, 76, 90, 52, 66,
        108, 111, 99, 107, 22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];

    fn region_bytes(scheme: u8, bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![0; HEADER_BYTES];
        out[..4].copy_from_slice(&[0, 0, 2, 1]);
        out.extend_from_slice(&((bytes.len() + 1) as u32).to_be_bytes());
        out.push(scheme);
        out.extend_from_slice(bytes);
        out.resize(HEADER_BYTES + SECTOR_BYTES, 0);
        out
    }

    #[test]
    fn java_blocks_inline_and_external() {
        let dir = std::env::temp_dir().join(format!("omt-lz4-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("r.0.0.mca");
        for external in [false, true] {
            let bytes = if external {
                std::fs::write(dir.join("c.0.0.mcc"), JAVA_STREAM).unwrap();
                region_bytes(REGION_SCHEME_LZ4 | EXTERNAL_FLAG, &[])
            } else {
                region_bytes(REGION_SCHEME_LZ4, JAVA_STREAM)
            };
            std::fs::write(&path, &bytes).unwrap();
            let region = RegionFile::open(&path).unwrap();
            let nbt = region.read_chunk_from_file(0, 0).unwrap();
            assert_eq!(nbt.tag.get("foo"), Some(&Tag::ByteArray(vec![0; 300])));
            assert_eq!(region.read_chunk(&bytes, 0, 0).unwrap(), nbt);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bad_header_lengths_and_checksums_are_rejected() {
        assert_eq!(decode(JAVA_STREAM, 314).unwrap().len(), 314);
        assert!(decode(JAVA_STREAM, 313).is_err());
        for n in 0..JAVA_STREAM.len() {
            assert!(decode(&JAVA_STREAM[..n], 314).is_err(), "truncation at {n}");
        }
        for i in [0, 8, 9, 13, 17, 20, 55, 59, 63, 67, 85] {
            let mut data = JAVA_STREAM.to_vec();
            data[i] ^= 0x80;
            let bytes = region_bytes(REGION_SCHEME_LZ4, &data);
            let r = RegionFile::from_bytes(Path::new("r.0.0.mca"), &bytes).unwrap();
            assert!(
                matches!(r.read_raw(&bytes, 0, 0), Err(RegionError::Corrupt { .. })),
                "offset {i}"
            );
        }
        let mut data = JAVA_STREAM.to_vec();
        data.push(0);
        assert!(decode(&data, 314).is_err());
    }
}
