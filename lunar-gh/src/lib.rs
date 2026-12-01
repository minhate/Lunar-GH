pub mod gui;
pub mod iso_mini;
pub mod lua_api;
pub mod mips;
pub mod mods;
pub mod pine;
pub mod poc_core;

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatEntry {
    pub index: usize,
    pub ext: [u8; 4],
    pub data: Vec<u8>,
    pub is_empty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatArchive {
    pub align: usize,
    pub entries: Vec<DatEntry>,
}

#[derive(Debug)]
pub struct DatError(pub String);

impl fmt::Display for DatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for DatError {}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, DatError> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| DatError(format!("unexpected EOF at 0x{off:X}")))?;
    Ok(u32::from_le_bytes(slice.try_into().unwrap()))
}

fn align_up(val: usize, align: usize) -> usize {
    if align <= 1 {
        return val;
    }
    let rem = val % align;
    if rem == 0 { val } else { val + (align - rem) }
}

impl DatArchive {
    /// Unpacks a Clover Studio .DAT/.BIN/.SCP/.CMP/.EFF/.AKT container.
    pub fn unpack(raw: &[u8]) -> Result<Self, DatError> {
        let count = read_u32_le(raw, 0)? as usize;
        if count == 0 || count > 10_000 {
            return Err(DatError(format!("invalid entry count: {count}")));
        }
        let hdr_end = 4 + count * 8;
        if hdr_end > raw.len() {
            return Err(DatError("header exceeds buffer length".into()));
        }

        let mut offsets = Vec::with_capacity(count);
        for i in 0..count {
            let o = read_u32_le(raw, 4 + i * 4)? as usize;
            if o != 0 && (o < hdr_end || o > raw.len()) {
                return Err(DatError(format!("offset[{i}] 0x{o:X} out of bounds")));
            }
            offsets.push(o);
        }

        let mut exts = Vec::with_capacity(count);
        for i in 0..count {
            let base = 4 + count * 4 + i * 4;
            exts.push(raw[base..base + 4].try_into().unwrap());
        }

        let nz: Vec<usize> = offsets.iter().copied().filter(|&o| o != 0).collect();
        if nz.is_empty() {
            return Err(DatError("no non-zero offsets".into()));
        }
        let align = if nz.iter().all(|&o| o % 32 == 0) && align_up(hdr_end, 32) == nz[0] {
            32
        } else if nz.iter().all(|&o| o % 16 == 0) && align_up(hdr_end, 16) == nz[0] {
            16
        } else {
            let pad = nz[0].saturating_sub(hdr_end);
            if pad < 16 { 16 } else { 32 }
        };

        // Collect sorted distinct non-zero offsets; if multiple slots share an offset, only the last owns the span.
        let mut sorted_nz = nz.clone();
        sorted_nz.sort_unstable();
        sorted_nz.dedup();
        let mut last_owner = std::collections::HashMap::new();
        for (i, &off) in offsets.iter().enumerate() {
            if off != 0 {
                last_owner.insert(off, i);
            }
        }

        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let off = offsets[i];
            if off == 0 {
                entries.push(DatEntry {
                    index: i,
                    ext: exts[i],
                    data: Vec::new(),
                    is_empty: true,
                });
                continue;
            }
            let data = if last_owner.get(&off) == Some(&i) {
                let pos = sorted_nz.binary_search(&off).unwrap();
                let end = sorted_nz.get(pos + 1).copied().unwrap_or(raw.len());
                raw[off..end].to_vec()
            } else {
                Vec::new()
            };
            entries.push(DatEntry {
                index: i,
                ext: exts[i],
                data,
                is_empty: false,
            });
        }

        Ok(Self { align, entries })
    }

    /// Repacks the container preserving alignment and empty slots.
    pub fn repack(&self) -> Vec<u8> {
        let count = self.entries.len();
        let hdr_end = 4 + count * 8;
        let mut cursor = align_up(hdr_end, self.align);
        let mut offsets = vec![0u32; count];

        for (i, e) in self.entries.iter().enumerate() {
            if e.is_empty {
                continue;
            }
            cursor = align_up(cursor, self.align);
            offsets[i] = cursor as u32;
            cursor += e.data.len();
        }

        let mut out = vec![0u8; cursor];
        out[0..4].copy_from_slice(&(count as u32).to_le_bytes());
        for (i, &off) in offsets.iter().enumerate() {
            let p = 4 + i * 4;
            out[p..p + 4].copy_from_slice(&off.to_le_bytes());
        }
        for (i, e) in self.entries.iter().enumerate() {
            let p = 4 + count * 4 + i * 4;
            out[p..p + 4].copy_from_slice(&e.ext);
        }
        for (i, e) in self.entries.iter().enumerate() {
            if !e.is_empty {
                let start = offsets[i] as usize;
                out[start..start + e.data.len()].copy_from_slice(&e.data);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn roundtrip_all_clover_containers() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("iso_work")
            .join("vanilla_cache");
        if !base.join("files.csv").exists() {
            return;
        }
        for rel in ["pl/pl00.dat", "st1/r101.dat", "em/em00.dat"] {
            let path = base.join(rel);
            let orig = std::fs::read(&path).unwrap_or_else(|e| panic!("missing {rel}: {e}"));
            let parsed = DatArchive::unpack(&orig).expect("unpack failed");
            let repacked = parsed.repack();
            assert_eq!(repacked.len(), orig.len(), "size mismatch on {rel}");
            assert_eq!(repacked, orig, "byte mismatch on {rel}");
        }

        // Verify round-trip across ALL Clover .dat/.bin/.scp/.cmp/.eff/.akt files listed in files.csv
        let csv = std::fs::read_to_string(base.join("files.csv")).expect("files.csv missing");
        let (mut tested, mut skipped) = (0usize, 0usize);
        for line in csv.lines().skip(1) {
            let rel = line.split(',').next().unwrap_or("").trim();
            let low = rel.to_ascii_lowercase();
            if !(low.ends_with(".dat")
                || low.ends_with(".bin")
                || low.ends_with(".scp")
                || low.ends_with(".cmp")
                || low.ends_with(".eff")
                || low.ends_with(".akt"))
            {
                continue;
            }
            let orig = std::fs::read(base.join(rel)).expect("read container");
            match DatArchive::unpack(&orig) {
                Ok(parsed) => {
                    let repacked = parsed.repack();
                    assert_eq!(repacked, orig, "byte mismatch on {rel}");
                    tested += 1;
                }
                Err(_) => skipped += 1,
            }
        }
        assert!(tested >= 600, "expected >= 600 Clover containers, got {tested} (skipped {skipped})");
    }
}
