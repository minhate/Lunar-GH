use std::collections::HashMap;

/// Minimal MIPS R5900 (PS2 EE) instruction encoders & SLUS_215.03 hook constants.
pub mod addr {
    pub const ELF_BASE_VA: u32 = 0x0010_0000;
    pub const ELF_FILE_OFF: usize = 0x1000;

    // Boot & gap sites inside SLUS_215.03 PT_LOAD
    pub const BOOT_HOOK_SITE: u32 = 0x002B_E1AC;       // startup jal 0x00200AC0 (cDvd_init) in System_bringUp
    pub const BOOT_CAVE_VA: u32 = 0x003B_BF1C;         // 100B zero gap (.text -> .data, after jr ra + delay slot)
    pub const BOOT_PATH_VA: u32 = 0x0046_0BA0;         // 96B zero gap (.rodata -> .gcc_except_table)

    // Verified SDK / game hooks (SLUS-21503)
    pub const CDVD_INIT: u32 = 0x0020_0AC0;
    pub const GAME_LOOP: u32 = 0x002A_6690;            // orig: 27BDFFC0 3C021000
    pub const SNDLL_PRE_HOOK: u32 = 0x0039_4E88;       // orig: 3C020040 8C438528
    pub const CDVD_READ_TO_BUF: u32 = 0x0020_0B88;     // orig: 27BDFF70 7FB10070
    pub const CDVD_READ_ALLOC: u32 = 0x0020_0CB0;      // orig: 27BDFF60 7FBE0010
    pub const CDVD_READ_ALLOC_SZ: u32 = 0x0020_0DF8;   // orig: 27BDFF60 7FBE0010
    pub const CDVD_FILE_EXIST: u32 = 0x0020_11F8;      // orig: 27BDFFF0 3C040058

    pub const SCE_OPEN: u32 = 0x003B_4220;
    pub const SCE_CLOSE: u32 = 0x003B_44B0;
    pub const SCE_LSEEK: u32 = 0x003B_4628;
    pub const SCE_READ: u32 = 0x003B_4868;
    pub const MEM_ALLOC: u32 = 0x0030_EE08;
    pub const FLUSH_CACHE: u32 = 0x003A_FF20;          // syscall 0x64 (0=DCache WB, 2=ICache inv)
    pub const CDVD_CB_DISPATCH: u32 = 0x002A_9648;

    // 128 MB EE RAM virgin region (PCSX2 ExtraMemory = true)
    pub const GHMODS_CORE_BASE: u32 = 0x0200_0000;
    pub const GHMODS_SHARED: u32 = 0x0201_0000;
    pub const GHMODS_PATH_BUF: u32 = 0x0201_1000;
    pub const GHMODS_MANIFEST: u32 = 0x0201_2000;
    pub const GHMODS_RUNTIME: u32 = 0x0201_6000;
    pub const GHMODS_CMD: u32 = 0x0201_8000;
    pub const GHMODS_SNAPSHOT: u32 = 0x0201_A000; // "GHSP", count, cEm* ptrs[32]
    pub const GHMODS_GS_UI: u32 = 0x0202_0000;    // Ally state at +0x1F00
    pub const GHMODS_UI_BUF: u32 = 0x0202_4000;   // 64 GS UI cmds (+0x0000), strings (+0x1100), 48 em bars (+0x2200)
    pub const GHMODS_TABLES_BASE: u32 = 0x0210_0000;
}

pub mod reg {
    pub const ZERO: u8 = 0;
    pub const AT: u8 = 1;
    pub const V0: u8 = 2;
    pub const V1: u8 = 3;
    pub const A0: u8 = 4;
    pub const A1: u8 = 5;
    pub const A2: u8 = 6;
    pub const A3: u8 = 7;
    pub const T0: u8 = 8;
    pub const T1: u8 = 9;
    pub const T2: u8 = 10;
    pub const T3: u8 = 11;
    pub const T4: u8 = 12;
    pub const T5: u8 = 13;
    pub const S0: u8 = 16;
    pub const S1: u8 = 17;
    pub const S2: u8 = 18;
    pub const S3: u8 = 19;
    pub const S4: u8 = 20;
    pub const S5: u8 = 21;
    pub const S6: u8 = 22;
    pub const S7: u8 = 23;
    pub const SP: u8 = 29;
    pub const RA: u8 = 31;
}

pub mod freg {
    pub const F0: u8 = 0;
    pub const F1: u8 = 1;
    pub const F2: u8 = 2;
    pub const F3: u8 = 3;
    pub const F4: u8 = 4;
    pub const F5: u8 = 5;
    pub const F6: u8 = 6;
    pub const F7: u8 = 7;
    pub const F12: u8 = 12;
    pub const F13: u8 = 13;
    pub const F14: u8 = 14;
    pub const F15: u8 = 15;
    pub const F16: u8 = 16;
    pub const F20: u8 = 20;
    pub const F21: u8 = 21;
    pub const F22: u8 = 22;
}

pub const NOP: u32 = 0x0000_0000;
pub const JR_RA: u32 = 0x03E0_0008;

pub const fn j(target: u32) -> u32 { 0x0800_0000 | ((target >> 2) & 0x03FF_FFFF) }
pub const fn jal(target: u32) -> u32 { 0x0C00_0000 | ((target >> 2) & 0x03FF_FFFF) }
pub const fn jalr(rd: u8, rs: u8) -> u32 { ((rs as u32) << 21) | ((rd as u32) << 11) | 0x09 }
pub const fn jr(rs: u8) -> u32 { ((rs as u32) << 21) | 0x08 }
pub const fn lui(rt: u8, imm: u16) -> u32 { (0x0F << 26) | ((rt as u32) << 16) | (imm as u32) }
pub const fn ori(rt: u8, rs: u8, imm: u16) -> u32 { (0x0D << 26) | ((rs as u32) << 21) | ((rt as u32) << 16) | (imm as u32) }
pub const fn andi(rt: u8, rs: u8, imm: u16) -> u32 { (0x0C << 26) | ((rs as u32) << 21) | ((rt as u32) << 16) | (imm as u32) }
pub const fn addiu(rt: u8, rs: u8, imm: i16) -> u32 { (0x09 << 26) | ((rs as u32) << 21) | ((rt as u32) << 16) | ((imm as u16) as u32) }
pub const fn daddu(rd: u8, rs: u8, rt: u8) -> u32 { ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x2D }
pub const fn addu(rd: u8, rs: u8, rt: u8) -> u32 { ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x21 }
pub const fn subu(rd: u8, rs: u8, rt: u8) -> u32 { ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x23 }
pub const fn slt(rd: u8, rs: u8, rt: u8) -> u32 { ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x2A }
pub const fn sltu(rd: u8, rs: u8, rt: u8) -> u32 { ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x2B }
pub const fn slti(rt: u8, rs: u8, imm: i16) -> u32 { (0x0A << 26) | ((rs as u32) << 21) | ((rt as u32) << 16) | ((imm as u16) as u32) }
pub const fn sltiu(rt: u8, rs: u8, imm: u16) -> u32 { (0x0B << 26) | ((rs as u32) << 21) | ((rt as u32) << 16) | (imm as u32) }
pub const fn sll(rd: u8, rt: u8, sa: u8) -> u32 { ((rt as u32) << 16) | ((rd as u32) << 11) | (((sa as u32) & 31) << 6) }
pub const fn srl(rd: u8, rt: u8, sa: u8) -> u32 { ((rt as u32) << 16) | ((rd as u32) << 11) | (((sa as u32) & 31) << 6) | 0x02 }
pub const fn lw(rt: u8, off: i16, base: u8) -> u32 { (0x23 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn sw(rt: u8, off: i16, base: u8) -> u32 { (0x2B << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn lh(rt: u8, off: i16, base: u8) -> u32 { (0x21 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn lhu(rt: u8, off: i16, base: u8) -> u32 { (0x25 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn sh(rt: u8, off: i16, base: u8) -> u32 { (0x29 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn lb(rt: u8, off: i16, base: u8) -> u32 { (0x20 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn lbu(rt: u8, off: i16, base: u8) -> u32 { (0x24 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn sb(rt: u8, off: i16, base: u8) -> u32 { (0x28 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn sq(rt: u8, off: i16, base: u8) -> u32 { (0x1F << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn lq(rt: u8, off: i16, base: u8) -> u32 { (0x1E << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn sd(rt: u8, off: i16, base: u8) -> u32 { (0x3F << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn ld(rt: u8, off: i16, base: u8) -> u32 { (0x37 << 26) | ((base as u32) << 21) | ((rt as u32) << 16) | ((off as u16) as u32) }
pub const fn lwc1(ft: u8, off: i16, base: u8) -> u32 { (0x31 << 26) | ((base as u32) << 21) | ((ft as u32) << 16) | ((off as u16) as u32) }
pub const fn swc1(ft: u8, off: i16, base: u8) -> u32 { (0x39 << 26) | ((base as u32) << 21) | ((ft as u32) << 16) | ((off as u16) as u32) }
pub const fn mtc1(rt: u8, fs: u8) -> u32 { (0x11 << 26) | (0x04 << 21) | ((rt as u32) << 16) | ((fs as u32) << 11) }
pub const fn cvt_s_w(fd: u8, fs: u8) -> u32 { (0x11 << 26) | (0x14 << 21) | ((fs as u32) << 11) | ((fd as u32) << 6) | 0x20 }
pub const fn fp_op(fd: u8, fs: u8, ft: u8, funct: u32) -> u32 { (0x11 << 26) | (0x10 << 21) | ((ft as u32) << 16) | ((fs as u32) << 11) | ((fd as u32) << 6) | funct }
pub const fn c_lt_s(fs: u8, ft: u8) -> u32 { (0x11 << 26) | (0x10 << 21) | ((ft as u32) << 16) | ((fs as u32) << 11) | 0x34 }
pub const fn and_reg(rd: u8, rs: u8, rt: u8) -> u32 { ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x24 }
pub const fn or_reg(rd: u8, rs: u8, rt: u8) -> u32 { ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x25 }

enum Fixup {
    Branch { word_idx: usize, op_base: u32, target: String },
    Jmp { word_idx: usize, op_base: u32, target: String },
    Li32 { lui_idx: usize, ori_idx: usize, reg: u8, target: String },
}

/// Programmatic MIPS R5900 assembler with label resolution (no hand-encoded branches).
pub struct Asm {
    base_va: u32,
    words: Vec<u32>,
    labels: HashMap<String, u32>,
    fixups: Vec<Fixup>,
    data_blobs: Vec<(String, Vec<u8>)>,
}

impl Asm {
    pub fn new(base_va: u32) -> Self {
        Self {
            base_va,
            words: Vec::new(),
            labels: HashMap::new(),
            fixups: Vec::new(),
            data_blobs: Vec::new(),
        }
    }

    pub fn pc(&self) -> u32 {
        self.base_va + (self.words.len() as u32) * 4
    }

    pub fn label(&mut self, name: &str) {
        let prev = self.labels.insert(name.to_string(), self.pc());
        assert!(prev.is_none(), "duplicate label {name}");
    }

    pub fn emit(&mut self, word: u32) {
        self.words.push(word);
    }

    pub fn li(&mut self, rt: u8, val: u32) {
        self.emit(lui(rt, (val >> 16) as u16));
        self.emit(ori(rt, rt, (val & 0xFFFF) as u16));
    }

    pub fn li_label(&mut self, rt: u8, target: &str) {
        let lui_idx = self.words.len();
        self.emit(lui(rt, 0));
        let ori_idx = self.words.len();
        self.emit(ori(rt, rt, 0));
        self.fixups.push(Fixup::Li32 { lui_idx, ori_idx, reg: rt, target: target.to_string() });
    }

    pub fn beq(&mut self, rs: u8, rt: u8, target: &str) {
        let word_idx = self.words.len();
        self.emit(0);
        self.fixups.push(Fixup::Branch {
            word_idx,
            op_base: (0x04 << 26) | ((rs as u32) << 21) | ((rt as u32) << 16),
            target: target.to_string(),
        });
    }

    pub fn bne(&mut self, rs: u8, rt: u8, target: &str) {
        let word_idx = self.words.len();
        self.emit(0);
        self.fixups.push(Fixup::Branch {
            word_idx,
            op_base: (0x05 << 26) | ((rs as u32) << 21) | ((rt as u32) << 16),
            target: target.to_string(),
        });
    }

    pub fn bltz(&mut self, rs: u8, target: &str) {
        self.branch_fixup((0x01 << 26) | ((rs as u32) << 21), target);
    }

    pub fn bgez(&mut self, rs: u8, target: &str) {
        self.branch_fixup((0x01 << 26) | ((rs as u32) << 21) | (0x01 << 16), target);
    }

    pub fn blez(&mut self, rs: u8, target: &str) {
        self.branch_fixup((0x06 << 26) | ((rs as u32) << 21), target);
    }

    pub fn bgtz(&mut self, rs: u8, target: &str) {
        self.branch_fixup((0x07 << 26) | ((rs as u32) << 21), target);
    }

    pub fn bc1f(&mut self, target: &str) {
        self.branch_fixup(0x4500_0000, target);
    }

    pub fn bc1t(&mut self, target: &str) {
        self.branch_fixup(0x4501_0000, target);
    }

    pub fn j_rel(&mut self, target: &str) {
        self.beq(reg::ZERO, reg::ZERO, target);
    }

    fn branch_fixup(&mut self, op_base: u32, target: &str) {
        let word_idx = self.words.len();
        self.emit(0);
        self.fixups.push(Fixup::Branch {
            word_idx,
            op_base,
            target: target.to_string(),
        });
    }

    pub fn jal_label(&mut self, target: &str) {
        let word_idx = self.words.len();
        self.emit(0);
        self.fixups.push(Fixup::Jmp { word_idx, op_base: 0x0C00_0000, target: target.to_string() });
    }

    pub fn add_cstr(&mut self, label: &str, text: &str) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        self.data_blobs.push((label.to_string(), bytes));
    }

    pub fn label_addr(&self, name: &str) -> Option<u32> {
        self.labels.get(name).copied()
    }

    pub fn finish(mut self) -> (Vec<u8>, HashMap<String, u32>) {
        // Place data blobs after code words, 4-byte aligned.
        let mut data_bytes = Vec::new();
        let data_base = self.pc();
        for (lbl, blob) in &self.data_blobs {
            let va = data_base + data_bytes.len() as u32;
            let prev = self.labels.insert(lbl.clone(), va);
            assert!(prev.is_none(), "duplicate data label {lbl}");
            data_bytes.extend_from_slice(blob);
        }

        for fx in self.fixups {
            match fx {
                Fixup::Branch { word_idx, op_base, target } => {
                    let tgt = *self.labels.get(&target).unwrap_or_else(|| panic!("missing label {target}"));
                    let src_next = self.base_va + ((word_idx as u32 + 1) * 4);
                    let disp = (tgt as i64 - src_next as i64) / 4;
                    assert!((-32768..=32767).contains(&disp), "branch out of range to {target}");
                    self.words[word_idx] = op_base | ((disp as i16 as u16) as u32);
                }
                Fixup::Jmp { word_idx, op_base, target } => {
                    let tgt = *self.labels.get(&target).unwrap_or_else(|| panic!("missing label {target}"));
                    self.words[word_idx] = op_base | ((tgt >> 2) & 0x03FF_FFFF);
                }
                Fixup::Li32 { lui_idx, ori_idx, reg, target } => {
                    let tgt = *self.labels.get(&target).unwrap_or_else(|| panic!("missing label {target}"));
                    self.words[lui_idx] = lui(reg, (tgt >> 16) as u16);
                    self.words[ori_idx] = ori(reg, reg, (tgt & 0xFFFF) as u16);
                }
            }
        }

        let mut out = Vec::with_capacity(self.words.len() * 4 + data_bytes.len());
        for w in &self.words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&data_bytes);
        (out, self.labels)
    }
}

pub fn patch_elf_u32(elf: &mut [u8], va: u32, word: u32) -> Result<(), String> {
    if va < addr::ELF_BASE_VA {
        return Err(format!("VA 0x{va:08X} below ELF base"));
    }
    let off = addr::ELF_FILE_OFF + (va - addr::ELF_BASE_VA) as usize;
    let slot = elf.get_mut(off..off + 4).ok_or_else(|| format!("VA 0x{va:08X} out of file bounds"))?;
    slot.copy_from_slice(&word.to_le_bytes());
    Ok(())
}

pub fn patch_elf_bytes(elf: &mut [u8], va: u32, data: &[u8]) -> Result<(), String> {
    if va < addr::ELF_BASE_VA {
        return Err(format!("VA 0x{va:08X} below ELF base"));
    }
    let off = addr::ELF_FILE_OFF + (va - addr::ELF_BASE_VA) as usize;
    let slot = elf.get_mut(off..off + data.len()).ok_or_else(|| format!("VA 0x{va:08X} out of file bounds"))?;
    slot.copy_from_slice(data);
    Ok(())
}
