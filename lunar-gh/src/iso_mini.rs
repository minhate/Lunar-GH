use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const SECTOR: usize = 2048;

fn sectors_for(len: usize) -> usize {
    len.div_ceil(SECTOR).max(1)
}

fn write_both_u16(buf: &mut [u8], val: u16) {
    buf[0..2].copy_from_slice(&val.to_le_bytes());
    buf[2..4].copy_from_slice(&val.to_be_bytes());
}

fn write_both_u32(buf: &mut [u8], val: u32) {
    buf[0..4].copy_from_slice(&val.to_le_bytes());
    buf[4..8].copy_from_slice(&val.to_be_bytes());
}

fn dir_record(name: &[u8], lba: u32, size: u32, is_dir: bool) -> Vec<u8> {
    let rec_len = (33 + name.len() + if (33 + name.len()) % 2 == 1 { 1 } else { 0 }) as u8;
    let mut rec = vec![0u8; rec_len as usize];
    rec[0] = rec_len;
    write_both_u32(&mut rec[2..10], lba);
    write_both_u32(&mut rec[10..18], size);
    // Recording date: 2006-10-10 00:00:00 GMT
    rec[18..25].copy_from_slice(&[106, 10, 10, 0, 0, 0, 0]);
    rec[25] = if is_dir { 0x02 } else { 0x00 };
    write_both_u16(&mut rec[28..32], 1);
    rec[32] = name.len() as u8;
    rec[33..33 + name.len()].copy_from_slice(name);
    rec
}

/// Builds a minimal PS2 Boot ISO-9660 image containing SYSTEM.CNF and SLUS_215.03.
pub fn build_boot_iso_mini(system_cnf: &[u8], boot_elf: &[u8]) -> Vec<u8> {
    let root_lba: u32 = 18;
    let path_l_lba: u32 = 19;
    let path_m_lba: u32 = 20;
    let elf_lba: u32 = 21;
    let elf_secs = sectors_for(boot_elf.len()) as u32;
    let cnf_lba: u32 = elf_lba + elf_secs;
    let cnf_secs = sectors_for(system_cnf.len()) as u32;
    let total_secs: u32 = cnf_lba + cnf_secs;

    let mut root_dir = Vec::new();
    root_dir.extend_from_slice(&dir_record(&[0], root_lba, SECTOR as u32, true));
    root_dir.extend_from_slice(&dir_record(&[1], root_lba, SECTOR as u32, true));
    root_dir.extend_from_slice(&dir_record(b"SLUS_215.03;1", elf_lba, boot_elf.len() as u32, false));
    root_dir.extend_from_slice(&dir_record(b"SYSTEM.CNF;1", cnf_lba, system_cnf.len() as u32, false));
    assert!(root_dir.len() <= SECTOR);
    root_dir.resize(SECTOR, 0);

    let mut img = vec![0u8; total_secs as usize * SECTOR];

    // Sector 16: Primary Volume Descriptor
    let pvd = &mut img[16 * SECTOR..17 * SECTOR];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[8..40].fill(b' ');
    pvd[8..19].copy_from_slice(b"PLAYSTATION");
    pvd[40..72].fill(b' ');
    pvd[40..47].copy_from_slice(b"GODHAND");
    write_both_u32(&mut pvd[80..88], total_secs);
    write_both_u16(&mut pvd[120..124], 1);
    write_both_u16(&mut pvd[124..128], 1);
    write_both_u16(&mut pvd[128..132], SECTOR as u16);
    write_both_u32(&mut pvd[132..140], 10);
    pvd[140..144].copy_from_slice(&path_l_lba.to_le_bytes());
    pvd[148..152].copy_from_slice(&path_m_lba.to_be_bytes());
    let root_ent = dir_record(&[0], root_lba, SECTOR as u32, true);
    pvd[156..156 + root_ent.len()].copy_from_slice(&root_ent);
    pvd[881] = 1;

    // Sector 17: Volume Descriptor Set Terminator
    let vdst = &mut img[17 * SECTOR..18 * SECTOR];
    vdst[0] = 255;
    vdst[1..6].copy_from_slice(b"CD001");
    vdst[6] = 1;

    // Sector 18: Root directory
    img[18 * SECTOR..19 * SECTOR].copy_from_slice(&root_dir);

    // Sector 19 & 20: L & M Path tables
    let pl = &mut img[19 * SECTOR..20 * SECTOR];
    pl[0] = 1;
    pl[2..6].copy_from_slice(&root_lba.to_le_bytes());
    pl[6..8].copy_from_slice(&1u16.to_le_bytes());

    let pm = &mut img[20 * SECTOR..21 * SECTOR];
    pm[0] = 1;
    pm[2..6].copy_from_slice(&root_lba.to_be_bytes());
    pm[6..8].copy_from_slice(&1u16.to_be_bytes());

    // Payloads
    let elf_off = elf_lba as usize * SECTOR;
    img[elf_off..elf_off + boot_elf.len()].copy_from_slice(boot_elf);
    let cnf_off = cnf_lba as usize * SECTOR;
    img[cnf_off..cnf_off + system_cnf.len()].copy_from_slice(system_cnf);

    img
}

pub fn write_boot_iso_mini(out_path: &Path, system_cnf: &[u8], boot_elf: &[u8]) -> io::Result<usize> {
    let img = build_boot_iso_mini(system_cnf, boot_elf);
    std::fs::write(out_path, &img)?;
    Ok(img.len())
}

/// Non-destructively extracts a single file (e.g. `"SLUS_215.03"`, `"etc/core.bin"`) from a PS2 ISO-9660 image.
pub fn extract_iso_file(iso_path: &Path, rel_path: &str) -> Result<Vec<u8>, String> {
    let mut f = File::open(iso_path).map_err(|e| format!("open ISO {}: {}", iso_path.display(), e))?;
    extract_iso_file_from_reader(&mut f, rel_path)
}

pub fn extract_iso_file_from_reader<R: Read + Seek>(r: &mut R, rel_path: &str) -> Result<Vec<u8>, String> {
    let mut pvd = [0u8; SECTOR];
    r.seek(SeekFrom::Start(16 * SECTOR as u64)).map_err(|e| e.to_string())?;
    r.read_exact(&mut pvd).map_err(|e| format!("read ISO PVD: {}", e))?;
    if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return Err("not a valid ISO-9660 image (missing CD001 PVD)".into());
    }
    let mut cur_lba = u32::from_le_bytes(pvd[156 + 2..156 + 6].try_into().unwrap());
    let mut cur_size = u32::from_le_bytes(pvd[156 + 10..156 + 14].try_into().unwrap());

    let parts: Vec<String> = rel_path
        .replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase())
        .collect();
    if parts.is_empty() {
        return Err("empty ISO path".into());
    }

    for (idx, part) in parts.iter().enumerate() {
        let want_dir = idx + 1 < parts.len();
        let mut dir_buf = vec![0u8; cur_size as usize];
        r.seek(SeekFrom::Start(cur_lba as u64 * SECTOR as u64)).map_err(|e| e.to_string())?;
        r.read_exact(&mut dir_buf).map_err(|e| format!("read ISO dir: {}", e))?;

        let mut pos = 0usize;
        let mut found = None;
        while pos < dir_buf.len() {
            let rec_len = dir_buf[pos] as usize;
            if rec_len == 0 {
                let next_sector = ((pos / SECTOR) + 1) * SECTOR;
                if next_sector >= dir_buf.len() { break; }
                pos = next_sector;
                continue;
            }
            if pos + rec_len > dir_buf.len() || rec_len < 34 { break; }
            let flags = dir_buf[pos + 25];
            let name_len = dir_buf[pos + 32] as usize;
            if 33 + name_len <= rec_len {
                let raw_name = String::from_utf8_lossy(&dir_buf[pos + 33..pos + 33 + name_len]);
                let clean = raw_name.split(';').next().unwrap_or("").to_ascii_uppercase();
                let is_dir = (flags & 0x02) != 0;
                if clean == *part && is_dir == want_dir {
                    let lba = u32::from_le_bytes(dir_buf[pos + 2..pos + 6].try_into().unwrap());
                    let sz = u32::from_le_bytes(dir_buf[pos + 10..pos + 14].try_into().unwrap());
                    found = Some((lba, sz));
                    break;
                }
            }
            pos += rec_len;
        }
        let (lba, sz) = found.ok_or_else(|| format!("ISO entry '{}' not found", rel_path))?;
        cur_lba = lba;
        cur_size = sz;
    }

    let mut out = vec![0u8; cur_size as usize];
    r.seek(SeekFrom::Start(cur_lba as u64 * SECTOR as u64)).map_err(|e| e.to_string())?;
    r.read_exact(&mut out).map_err(|e| format!("read ISO file '{}': {}", rel_path, e))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn iso_roundtrip_extract() {
        let cnf = b"BOOT2 = cdrom0:\\SLUS_215.03;1\r\n";
        let elf = b"FAKE_ELF_PAYLOAD_1234";
        let img = build_boot_iso_mini(cnf, elf);
        let mut cur = Cursor::new(img);
        assert_eq!(extract_iso_file_from_reader(&mut cur, "system.cnf").unwrap(), cnf);
        assert_eq!(extract_iso_file_from_reader(&mut cur, "SLUS_215.03").unwrap(), elf);
        assert!(extract_iso_file_from_reader(&mut cur, "missing.bin").is_err());
    }
}
