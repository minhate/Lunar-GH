use crate::mips::{
    addiu, addu, andi, c_lt_s, daddu, fp_op, freg, j, jal, lb, lbu, ld, lh, lhu, lq, lui,
    lw, lwc1, mtc1, or_reg, ori, patch_elf_bytes, patch_elf_u32, sb, sd, sh, sll, slti, sltiu,
    sltu, sq, subu, sw, swc1, addr, reg, Asm, JR_RA, NOP,
};

fn li_f32(a: &mut Asm, rt: u8, v: f32) {
    a.li(rt, v.to_bits());
}

pub const RUNTIME_FLAG_INF_HEALTH: u32 = 1 << 0;
pub const RUNTIME_FLAG_INF_ROULETTE: u32 = 1 << 1;

/// Builds `mods_merged/_runtime.bin` loaded to `GHMODS_RUNTIME` (`0x02016000`).
/// Header (16B): flags, min_roulette_orbs (1..6), op_count, reserved; followed by `{kind, addr, val}` ops.
pub fn build_runtime_bin(flags: u32, min_orbs: u32, ops: &[(u32, u32, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + ops.len() * 12);
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&min_orbs.clamp(1, 6).to_le_bytes());
    out.extend_from_slice(&(ops.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for &(kind, va, val) in ops {
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&va.to_le_bytes());
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

const fn and_reg(rd: u8, rs: u8, rt: u8) -> u32 {
    ((rs as u32) << 21) | ((rt as u32) << 16) | ((rd as u32) << 11) | 0x24
}

fn emit_patch_jump(a: &mut Asm, site_va: u32, target_label: &str) {
    a.li_label(reg::T1, target_label);
    a.emit(0x0009_4882); // srl t1, t1, 2
    a.li(reg::T2, 0x0800_0000);
    a.emit(((reg::T1 as u32) << 21) | ((reg::T2 as u32) << 16) | ((reg::T1 as u32) << 11) | 0x25); // or t1, t1, t2
    a.li(reg::T0, site_va);
    a.emit(sw(reg::T1, 0, reg::T0));
    a.emit(sw(reg::ZERO, 4, reg::T0));
}

fn emit_patch_jal_single(a: &mut Asm, site_va: u32, target_label: &str) {
    a.li_label(reg::T1, target_label);
    a.emit(0x0009_4882); // srl t1, t1, 2
    a.li(reg::T2, 0x0C00_0000);
    a.emit(((reg::T1 as u32) << 21) | ((reg::T2 as u32) << 16) | ((reg::T1 as u32) << 11) | 0x25); // or t1, t1, t2
    a.li(reg::T0, site_va);
    a.emit(sw(reg::T1, 0, reg::T0));
}

fn emit_read_alloc_variant(a: &mut Asm, entry_lbl: &str, miss_lbl: &str, oom_lbl: &str, ret_lbl: &str, resume_va: u32) {
    a.label(entry_lbl);
    a.emit(addiu(reg::SP, reg::SP, -64));
    a.emit(sw(reg::RA, 0, reg::SP));
    a.emit(sw(reg::S0, 4, reg::SP));
    a.emit(sw(reg::S1, 8, reg::SP));
    a.emit(sw(reg::S2, 12, reg::SP));
    a.emit(sw(reg::A0, 16, reg::SP));
    a.emit(sw(reg::A1, 20, reg::SP));
    a.emit(sw(reg::A2, 24, reg::SP));
    a.emit(sw(reg::A3, 28, reg::SP));
    a.emit(sw(reg::T0, 32, reg::SP));
    a.emit(sw(reg::T1, 36, reg::SP));
    a.emit(sw(reg::T2, 40, reg::SP));
    a.emit(sw(reg::T3, 44, reg::SP));

    a.jal_label("try_open_host");
    a.emit(daddu(reg::A0, reg::A1, reg::ZERO));
    a.bltz(reg::V0, miss_lbl);
    a.emit(daddu(reg::S0, reg::V0, reg::ZERO));

    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::A1, reg::ZERO, reg::ZERO));
    a.emit(jal(addr::SCE_LSEEK));
    a.emit(addiu(reg::A2, reg::ZERO, 2));
    a.emit(daddu(reg::S1, reg::V0, reg::ZERO));
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::A1, reg::ZERO, reg::ZERO));
    a.emit(jal(addr::SCE_LSEEK));
    a.emit(daddu(reg::A2, reg::ZERO, reg::ZERO));

    a.emit(addiu(reg::A0, reg::S1, 2047));
    a.emit(lui(reg::T0, 0xFFFF));
    a.emit(ori(reg::T0, reg::T0, 0xF800));
    a.emit(and_reg(reg::A0, reg::A0, reg::T0));
    a.emit(addiu(reg::A1, reg::ZERO, 128));
    a.emit(jal(addr::MEM_ALLOC));
    a.emit(lw(reg::A2, 28, reg::SP));
    a.emit(daddu(reg::S2, reg::V0, reg::ZERO));
    a.beq(reg::S2, reg::ZERO, oom_lbl);
    a.emit(NOP);

    a.emit(lw(reg::T0, 24, reg::SP));
    a.emit(sw(reg::S2, 0, reg::T0));
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::A1, reg::S2, reg::ZERO));
    a.emit(jal(addr::SCE_READ));
    a.emit(daddu(reg::A2, reg::S1, reg::ZERO));
    a.emit(jal(addr::SCE_CLOSE));
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(jal(addr::FLUSH_CACHE));
    a.emit(daddu(reg::A0, reg::ZERO, reg::ZERO));

    a.emit(lw(reg::V0, 32, reg::SP));
    a.bne(reg::V0, reg::ZERO, ret_lbl);
    a.emit(NOP);
    a.emit(addiu(reg::V0, reg::ZERO, 1));
    a.label(ret_lbl);
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(lw(reg::S0, 4, reg::SP));
    a.emit(lw(reg::S1, 8, reg::SP));
    a.emit(lw(reg::S2, 12, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 64));

    a.label(oom_lbl);
    a.emit(jal(addr::SCE_CLOSE));
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::V0, reg::ZERO, reg::ZERO));
    a.beq(reg::ZERO, reg::ZERO, ret_lbl);
    a.emit(NOP);

    a.label(miss_lbl);
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(lw(reg::S0, 4, reg::SP));
    a.emit(lw(reg::S1, 8, reg::SP));
    a.emit(lw(reg::S2, 12, reg::SP));
    a.emit(lw(reg::A0, 16, reg::SP));
    a.emit(lw(reg::A1, 20, reg::SP));
    a.emit(lw(reg::A2, 24, reg::SP));
    a.emit(lw(reg::A3, 28, reg::SP));
    a.emit(lw(reg::T0, 32, reg::SP));
    a.emit(lw(reg::T1, 36, reg::SP));
    a.emit(lw(reg::T2, 40, reg::SP));
    a.emit(lw(reg::T3, 44, reg::SP));
    a.emit(addiu(reg::SP, reg::SP, 64));
    a.emit(addiu(reg::SP, reg::SP, -160));
    a.emit(j(resume_va + 8));
    a.emit(0x7FBE_0010); // sq fp, 0x10(sp)
}

/// Normalized DJB2 32-bit hash shared between host `_manifest.bin` and in-guest MIPS `try_open_host`.
pub fn djb2_path_hash(path: &str) -> u32 {
    let mut h: u32 = 5381;
    for b in path.bytes() {
        let b = if b == b'\\' { b'/' } else { b };
        let c = if b.is_ascii_uppercase() { b + 32 } else { b };
        h = h.wrapping_shl(5).wrapping_add(h).wrapping_add(c as u32);
    }
    h
}

/// Builds `mods_merged/_manifest.bin` (`[u32 count][u32 hashes...]`) for 0-ms vanilla miss bypass.
pub fn build_manifest_bin(rel_paths: &[String]) -> Vec<u8> {
    let mut hashes: Vec<u32> = rel_paths.iter().map(|p| djb2_path_hash(p)).collect();
    hashes.sort_unstable();
    hashes.dedup();
    let mut out = Vec::with_capacity(4 + hashes.len() * 4);
    out.extend_from_slice(&(hashes.len() as u32).to_le_bytes());
    for h in hashes {
        out.extend_from_slice(&h.to_le_bytes());
    }
    out
}

/// Generates the `ghmods_core.bin` payload designed to reside at `0x02000000` (128 MB EE RAM).
pub fn build_ghmods_core_bin() -> Vec<u8> {
    let mut a = Asm::new(addr::GHMODS_CORE_BASE);
    a.add_cstr("str_prefix", "host0:mods_merged/");
    a.add_cstr("str_manifest", "host0:mods_merged/_manifest.bin");
    a.add_cstr("str_tables", "host0:mods_merged/_tables.bin");
    a.add_cstr("str_runtime", "host0:mods_merged/_runtime.bin");

    // ---- Entry: ghmods_init() @ 0x02000000 ----
    a.label("ghmods_init");
    a.emit(addiu(reg::SP, reg::SP, -32));
    a.emit(sw(reg::RA, 0, reg::SP));

    a.li(reg::T0, addr::GHMODS_SHARED);
    a.li(reg::T1, addr::GHMODS_SHARED + 0x800);
    a.label("clr_loop");
    a.emit(sw(reg::ZERO, 0, reg::T0));
    a.emit(addiu(reg::T0, reg::T0, 4));
    a.bne(reg::T0, reg::T1, "clr_loop");
    a.emit(NOP);

    a.li(reg::T0, addr::GHMODS_SHARED);
    a.li(reg::T1, 0x444D_4847); // "GHMD"
    a.emit(sw(reg::T1, 0x00, reg::T0));
    a.emit(addiu(reg::T1, reg::ZERO, 3)); // v3: DJB2 manifest + relocated tables + _runtime.bin
    a.emit(sw(reg::T1, 0x04, reg::T0));

    // Load optional host0:mods_merged/_manifest.bin into GHMODS_MANIFEST (0x02012000)
    a.li(reg::T0, addr::GHMODS_MANIFEST);
    a.emit(sw(reg::ZERO, 0, reg::T0));
    a.li_label(reg::A0, "str_manifest");
    a.emit(jal(addr::SCE_OPEN));
    a.emit(addiu(reg::A1, reg::ZERO, 1));
    a.bltz(reg::V0, "manifest_done");
    a.emit(sw(reg::V0, 4, reg::SP));
    a.emit(daddu(reg::A0, reg::V0, reg::ZERO));
    a.li(reg::A1, addr::GHMODS_MANIFEST);
    a.emit(jal(addr::SCE_READ));
    a.emit(addiu(reg::A2, reg::ZERO, 0x4000));
    a.emit(jal(addr::SCE_CLOSE));
    a.emit(lw(reg::A0, 4, reg::SP));
    a.label("manifest_done");

    // Copy vanilla 31x20B (620B = 155 words) Roulette table to 0x02100000, then overlay _tables.bin
    a.li(reg::T0, 0x0042_AD58);
    a.li(reg::T1, addr::GHMODS_TABLES_BASE);
    a.emit(addiu(reg::T2, reg::ZERO, 155));
    a.label("rou_cp");
    a.emit(lw(reg::T3, 0, reg::T0));
    a.emit(sw(reg::T3, 0, reg::T1));
    a.emit(addiu(reg::T0, reg::T0, 4));
    a.emit(addiu(reg::T2, reg::T2, -1));
    a.bne(reg::T2, reg::ZERO, "rou_cp");
    a.emit(addiu(reg::T1, reg::T1, 4));

    a.li_label(reg::A0, "str_tables");
    a.emit(jal(addr::SCE_OPEN));
    a.emit(addiu(reg::A1, reg::ZERO, 1));
    a.bltz(reg::V0, "tables_done");
    a.emit(sw(reg::V0, 4, reg::SP));
    a.emit(daddu(reg::A0, reg::V0, reg::ZERO));
    a.li(reg::A1, addr::GHMODS_TABLES_BASE);
    a.emit(jal(addr::SCE_READ));
    a.emit(addiu(reg::A2, reg::ZERO, 0x4000));
    a.emit(jal(addr::SCE_CLOSE));
    a.emit(lw(reg::A0, 4, reg::SP));
    a.label("tables_done");

    // Load optional host0:mods_merged/_runtime.bin into GHMODS_RUNTIME (0x02016000)
    a.li(reg::T0, addr::GHMODS_RUNTIME);
    a.emit(sw(reg::ZERO, 0x00, reg::T0));
    a.emit(sw(reg::ZERO, 0x04, reg::T0));
    a.emit(sw(reg::ZERO, 0x08, reg::T0));
    a.emit(sw(reg::ZERO, 0x0C, reg::T0));
    a.li(reg::T0, addr::GHMODS_CMD);
    a.emit(sw(reg::ZERO, 0x00, reg::T0));
    a.li_label(reg::A0, "str_runtime");
    a.emit(jal(addr::SCE_OPEN));
    a.emit(addiu(reg::A1, reg::ZERO, 1));
    a.bltz(reg::V0, "runtime_done");
    a.emit(sw(reg::V0, 4, reg::SP));
    a.emit(daddu(reg::A0, reg::V0, reg::ZERO));
    a.li(reg::A1, addr::GHMODS_RUNTIME);
    a.emit(jal(addr::SCE_READ));
    a.emit(addiu(reg::A2, reg::ZERO, 0x2000));
    a.emit(jal(addr::SCE_CLOSE));
    a.emit(lw(reg::A0, 4, reg::SP));
    // If RUNTIME_FLAG_INF_ROULETTE (bit 1) is set, verify & disable useGodItem (0x001FAC00)
    a.li(reg::T0, addr::GHMODS_RUNTIME);
    a.emit(lw(reg::T1, 0x00, reg::T0));
    a.emit(andi(reg::T1, reg::T1, RUNTIME_FLAG_INF_ROULETTE as u16));
    a.beq(reg::T1, reg::ZERO, "runtime_done");
    a.emit(NOP);
    a.li(reg::T0, 0x001F_AC00);
    a.emit(lw(reg::T1, 0, reg::T0));
    a.li(reg::T2, 0x3C02_0074);
    a.bne(reg::T1, reg::T2, "runtime_done");
    a.emit(NOP);
    a.li(reg::T1, JR_RA);
    a.emit(sw(reg::T1, 0, reg::T0));
    a.emit(sw(reg::ZERO, 4, reg::T0));
    a.label("runtime_done");

    // Clear snapshot, GS UI (64 cmds), enemy bar (48 slots), and ally state buffers on boot
    a.li(reg::T0, addr::GHMODS_SNAPSHOT);
    a.emit(sw(reg::ZERO, 0x00, reg::T0));
    a.emit(sw(reg::ZERO, 0x04, reg::T0));
    a.li(reg::T0, addr::GHMODS_UI_BUF);
    a.emit(sw(reg::ZERO, 0x00, reg::T0));
    a.emit(sw(reg::ZERO, 0x04, reg::T0));
    a.li(reg::T0, addr::GHMODS_UI_BUF + 0x2200);
    a.emit(sw(reg::ZERO, 0x00, reg::T0));
    a.emit(sw(reg::ZERO, 0x04, reg::T0));
    a.li(reg::T0, addr::GHMODS_GS_UI + 0x1F00);
    a.emit(sw(reg::ZERO, 0x00, reg::T0));
    a.emit(sw(reg::ZERO, 0x34, reg::T0));
    a.emit(sw(reg::ZERO, 0x40, reg::T0));

    emit_patch_jump(&mut a, addr::GAME_LOOP, "hook_gameloop");
    emit_patch_jump(&mut a, addr::SNDLL_PRE_HOOK, "hook_sndll");
    emit_patch_jump(&mut a, 0x0013_88F0, "hook_camera");
    emit_patch_jal_single(&mut a, 0x0015_7C98, "hook_anim_speed_s1");
    emit_patch_jal_single(&mut a, 0x002C_8904, "hook_anim_speed_s2");
    emit_patch_jal_single(&mut a, 0x002C_8938, "hook_anim_speed_s2");
    emit_patch_jal_single(&mut a, 0x0010_94B8, "hook_wall_coll");
    emit_patch_jal_single(&mut a, 0x0010_2294, "hook_wall_coll");
    emit_patch_jump(&mut a, 0x0011_6D44, "hook_pummel_anywhere");
    emit_patch_jal_single(&mut a, 0x0028_F578, "hook_em_bar_s3");
    emit_patch_jal_single(&mut a, 0x0028_FAD4, "hook_em_bar_s2");
    emit_patch_jal_single(&mut a, 0x0030_F1EC, "hook_gs_ui");
    emit_patch_jal_single(&mut a, 0x002A_F844, "hook_font_color");
    emit_patch_jump(&mut a, 0x0020_8BE0, "hook_ally_tick");
    emit_patch_jump(&mut a, 0x0020_8CE4, "hook_ally_ai_timer");
    emit_patch_jump(&mut a, 0x0012_9718, "hook_ally_grab");
    emit_patch_jump(&mut a, 0x001F_D108, "hook_ally_hit_dmg");
    emit_patch_jump(&mut a, 0x0029_17F8, "hook_ally_nearer");
    emit_patch_jump(&mut a, 0x002D_B770, "hook_ally_aggro_slot");
    emit_patch_jump(&mut a, 0x0027_0DB0, "hook_ally_atk_gate");
    emit_patch_jump(&mut a, addr::CDVD_FILE_EXIST, "hook_file_exist");
    emit_patch_jump(&mut a, addr::CDVD_READ_TO_BUF, "hook_read_to_buf");
    emit_patch_jump(&mut a, addr::CDVD_READ_ALLOC, "hook_read_alloc");
    emit_patch_jump(&mut a, addr::CDVD_READ_ALLOC_SZ, "hook_read_alloc_sz");

    a.emit(jal(addr::FLUSH_CACHE));
    a.emit(daddu(reg::A0, reg::ZERO, reg::ZERO));
    a.emit(jal(addr::FLUSH_CACHE));
    a.emit(addiu(reg::A0, reg::ZERO, 2));

    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 32));

    // ---- hook_gameloop ----
    a.label("hook_gameloop");
    a.li(reg::T0, addr::GHMODS_SHARED);
    a.emit(lw(reg::T1, 0x08, reg::T0));
    a.emit(addiu(reg::T1, reg::T1, 1));
    a.emit(sw(reg::T1, 0x08, reg::T0));

    // Runtime per-frame rules from GHMODS_RUNTIME (0x02016000); uses T0..T5 only.
    a.li(reg::T0, addr::GHMODS_RUNTIME);
    a.emit(lw(reg::T1, 0x00, reg::T0));

    // Bit 0: Infinite Health (pl00 = [0x00747A94]; pl00+0x54A = pl00+0x548)
    a.emit(andi(reg::T2, reg::T1, RUNTIME_FLAG_INF_HEALTH as u16));
    a.beq(reg::T2, reg::ZERO, "rt_chk_rou");
    a.emit(NOP);
    a.li(reg::T2, 0x0074_7A94);
    a.emit(lw(reg::T2, 0, reg::T2));
    a.emit(lui(reg::T3, 0x0010));
    a.emit(subu(reg::T3, reg::T2, reg::T3));
    a.emit(lui(reg::T4, 0x01F0));
    a.emit(sltu(reg::T3, reg::T3, reg::T4));
    a.beq(reg::T3, reg::ZERO, "rt_chk_rou");
    a.emit(NOP);
    a.emit(lhu(reg::T3, 0x0548, reg::T2));
    a.beq(reg::T3, reg::ZERO, "rt_chk_rou");
    a.emit(NOP);
    a.emit(sh(reg::T3, 0x054A, reg::T2));

    // Bit 1: Infinite Roulette (cCoreSave = [0x00569B70]; +0x156 >= min_orbs; +0xA8.. = 1)
    a.label("rt_chk_rou");
    a.emit(andi(reg::T2, reg::T1, RUNTIME_FLAG_INF_ROULETTE as u16));
    a.beq(reg::T2, reg::ZERO, "rt_chk_ops");
    a.emit(NOP);
    a.li(reg::T2, 0x0056_9B70);
    a.emit(lw(reg::T2, 0, reg::T2));
    a.emit(lui(reg::T3, 0x0010));
    a.emit(subu(reg::T3, reg::T2, reg::T3));
    a.emit(lui(reg::T4, 0x01F0));
    a.emit(sltu(reg::T3, reg::T3, reg::T4));
    a.beq(reg::T3, reg::ZERO, "rt_chk_ops");
    a.emit(NOP);
    a.emit(lbu(reg::T3, 0x04, reg::T0));
    a.emit(lbu(reg::T4, 0x0156, reg::T2));
    a.emit(sltu(reg::T5, reg::T4, reg::T3));
    a.beq(reg::T5, reg::ZERO, "rt_rou_fill");
    a.emit(NOP);
    a.emit(daddu(reg::T4, reg::T3, reg::ZERO));
    a.emit(sb(reg::T4, 0x0156, reg::T2));
    a.label("rt_rou_fill");
    a.emit(sltiu(reg::T5, reg::T4, 7));
    a.bne(reg::T5, reg::ZERO, "rt_rou_loop_init");
    a.emit(NOP);
    a.emit(addiu(reg::T4, reg::ZERO, 6));
    a.label("rt_rou_loop_init");
    a.beq(reg::T4, reg::ZERO, "rt_chk_ops");
    a.emit(addiu(reg::T3, reg::T2, 0x00A8));
    a.emit(addiu(reg::T5, reg::ZERO, 1));
    a.label("rt_rou_loop");
    a.emit(sb(reg::T5, 0, reg::T3));
    a.emit(addiu(reg::T4, reg::T4, -1));
    a.bne(reg::T4, reg::ZERO, "rt_rou_loop");
    a.emit(addiu(reg::T3, reg::T3, 1));

    // Generic per-frame memory writes: count at +0x08, entries at +0x10 ({kind:1/2/4, addr, val})
    a.label("rt_chk_ops");
    a.emit(lw(reg::T2, 0x08, reg::T0));
    a.beq(reg::T2, reg::ZERO, "rt_done");
    a.emit(addiu(reg::T3, reg::T0, 0x10));
    a.label("rt_op_loop");
    a.emit(lw(reg::T4, 0, reg::T3));
    a.emit(lw(reg::T5, 4, reg::T3));
    a.emit(lw(reg::T1, 8, reg::T3));
    a.emit(addiu(reg::T0, reg::ZERO, 1));
    a.beq(reg::T4, reg::T0, "rt_op_u8");
    a.emit(addiu(reg::T0, reg::ZERO, 2));
    a.beq(reg::T4, reg::T0, "rt_op_u16");
    a.emit(addiu(reg::T0, reg::ZERO, 4));
    a.beq(reg::T4, reg::T0, "rt_op_u32");
    a.emit(NOP);
    a.beq(reg::ZERO, reg::ZERO, "rt_op_next");
    a.emit(NOP);
    a.label("rt_op_u8");
    a.emit(sb(reg::T1, 0, reg::T5));
    a.beq(reg::ZERO, reg::ZERO, "rt_op_next");
    a.emit(NOP);
    a.label("rt_op_u16");
    a.emit(sh(reg::T1, 0, reg::T5));
    a.beq(reg::ZERO, reg::ZERO, "rt_op_next");
    a.emit(NOP);
    a.label("rt_op_u32");
    a.emit(sw(reg::T1, 0, reg::T5));
    a.label("rt_op_next");
    a.emit(addiu(reg::T2, reg::T2, -1));
    a.bne(reg::T2, reg::ZERO, "rt_op_loop");
    a.emit(addiu(reg::T3, reg::T3, 12));

    a.label("rt_done");
    // Fast in-guest enemy pointer snapshot @ GHMODS_SNAPSHOT (0x0201A000): "GHSP", count, cEm* ptrs[32].
    // Eliminates 32 sequential host PINE reads per frame; uses T0..T5 + AT only.
    a.li(reg::T0, addr::GHMODS_SNAPSHOT);
    a.li(reg::T1, 0x5053_4847); // "GHSP"
    a.emit(sw(reg::T1, 0x00, reg::T0));
    a.emit(sw(reg::ZERO, 0x04, reg::T0));
    a.li(reg::T1, 0x0058_69F0); // EM_LIST_HEAD
    a.emit(lw(reg::T1, 0, reg::T1));
    a.emit(daddu(reg::T2, reg::T1, reg::ZERO)); // cur_slot
    a.emit(daddu(reg::T3, reg::ZERO, reg::ZERO)); // count
    a.emit(addiu(reg::T4, reg::T0, 8)); // out_ptr
    a.label("snap_lp");
    a.emit(sltiu(reg::T5, reg::T3, 32));
    a.beq(reg::T5, reg::ZERO, "snap_end");
    a.emit(NOP);
    a.emit(lui(reg::AT, 0x0010));
    a.emit(subu(reg::T5, reg::T2, reg::AT));
    a.emit(lui(reg::AT, 0x01F0));
    a.emit(sltu(reg::T5, reg::T5, reg::AT));
    a.beq(reg::T5, reg::ZERO, "snap_end");
    a.emit(NOP);
    a.emit(lw(reg::T5, 8, reg::T2)); // em ptr
    a.emit(lui(reg::AT, 0x0010));
    a.emit(subu(reg::AT, reg::T5, reg::AT));
    a.emit(lui(reg::T5, 0x01F0));
    a.emit(sltu(reg::AT, reg::AT, reg::T5));
    a.beq(reg::AT, reg::ZERO, "snap_next");
    a.emit(lw(reg::T5, 8, reg::T2));
    a.emit(sw(reg::T5, 0, reg::T4));
    a.emit(addiu(reg::T4, reg::T4, 4));
    a.emit(addiu(reg::T3, reg::T3, 1));
    a.label("snap_next");
    a.emit(lw(reg::T5, 4, reg::T2)); // next slot
    a.beq(reg::T5, reg::ZERO, "snap_end");
    a.emit(NOP);
    a.beq(reg::T5, reg::T2, "snap_end");
    a.emit(NOP);
    a.beq(reg::T5, reg::T1, "snap_end");
    a.emit(NOP);
    a.j_rel("snap_lp");
    a.emit(daddu(reg::T2, reg::T5, reg::ZERO));
    a.label("snap_end");
    a.emit(sw(reg::T3, 0x04, reg::T0));

    // In-guest MIPS RPC Mailbox @ GHMODS_CMD (0x02018000):
    // status=1 -> call fn(a0..a3, f12..f15), write v0/v1 (+0x18/+0x1C) & f0 (+0x30), status=2
    // Note: Never call FlushCache(2) from 0x0200xxxx mid-frame; PCSX2's EE JIT fails with
    // "Impossible block clearing failure" on extended-RAM self-flush.
    a.li(reg::T0, addr::GHMODS_CMD);
    a.emit(lw(reg::T1, 0x00, reg::T0));
    a.emit(addiu(reg::T2, reg::ZERO, 1));
    a.bne(reg::T1, reg::T2, "rpc_done");
    a.emit(NOP);
    a.emit(addiu(reg::SP, reg::SP, -32));
    a.emit(sw(reg::RA, 0, reg::SP));
    a.emit(lw(reg::T1, 0x04, reg::T0));
    a.emit(lw(reg::A0, 0x08, reg::T0));
    a.emit(lw(reg::A1, 0x0C, reg::T0));
    a.emit(lw(reg::A2, 0x10, reg::T0));
    a.emit(lw(reg::A3, 0x14, reg::T0));
    a.emit(lwc1(freg::F12, 0x20, reg::T0));
    a.emit(lwc1(freg::F13, 0x24, reg::T0));
    a.emit(lwc1(freg::F14, 0x28, reg::T0));
    a.emit(lwc1(freg::F15, 0x2C, reg::T0));
    a.emit(crate::mips::jalr(reg::RA, reg::T1));
    a.emit(NOP);
    a.li(reg::T0, addr::GHMODS_CMD);
    a.emit(sw(reg::V0, 0x18, reg::T0));
    a.emit(sw(reg::V1, 0x1C, reg::T0));
    a.emit(swc1(freg::F0, 0x30, reg::T0));
    a.emit(addiu(reg::T1, reg::ZERO, 2));
    a.emit(sw(reg::T1, 0x00, reg::T0));
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(addiu(reg::SP, reg::SP, 32));
    a.label("rpc_done");
    a.emit(addiu(reg::SP, reg::SP, -64));
    a.emit(j(addr::GAME_LOOP + 8));
    a.emit(lui(reg::V0, 0x1000));

    // ---- hook_sndll (s2 = Module*) ----
    a.label("hook_sndll");
    a.li(reg::T0, addr::GHMODS_SHARED);
    a.emit(lw(reg::T1, 0x0C, reg::T0));
    a.emit(andi(reg::T2, reg::T1, 63));
    a.emit(sll(reg::T2, reg::T2, 4));
    a.emit(addu(reg::T2, reg::T0, reg::T2));
    a.emit(addiu(reg::T2, reg::T2, 0x20));
    a.emit(addiu(reg::T1, reg::T1, 1));
    a.emit(sw(reg::T1, 0x0C, reg::T0));
    a.emit(sw(reg::S2, 0x18, reg::T0));
    a.emit(lw(reg::T3, 0x20, reg::S2));
    a.emit(sw(reg::T3, 0x1C, reg::T0));
    a.emit(lw(reg::T4, 0x14, reg::S2));
    a.emit(sw(reg::S2, 0x00, reg::T2));
    a.emit(sw(reg::T3, 0x04, reg::T2));
    a.emit(sw(reg::T4, 0x08, reg::T2));
    a.emit(sw(reg::T1, 0x0C, reg::T2));
    a.emit(lui(reg::V0, 0x0040));
    a.emit(j(addr::SNDLL_PRE_HOOK + 8));
    a.emit(lw(reg::V1, -0x7AD8, reg::V0));

    // ---- hook_camera (0x001388F0: s4 = cCamera*, orig: lui at,0x4233; ori at,at,0x3333) ----
    a.label("hook_camera");
    a.li(reg::T0, addr::GHMODS_SHARED + 0x0420);
    a.emit(sw(reg::S4, 0, reg::T0));
    a.emit(lui(reg::AT, 0x4233));
    a.emit(j(0x0013_88F8));
    a.emit(ori(reg::AT, reg::AT, 0x3333));

    // ---- hook_anim_speed_s1/s2 (scales Gene's +0x444 anim/hitbox window via [0x02010430]) ----
    a.label("hook_anim_speed_s1");
    a.emit(0xC620_0444); // lwc1 f0, 0x444(s1)
    a.li(reg::T0, 0x0074_7A94);
    a.emit(lw(reg::T0, 0, reg::T0));
    a.bne(reg::S1, reg::T0, "spd_ret");
    a.emit(NOP);
    a.beq(reg::ZERO, reg::ZERO, "spd_mul");
    a.emit(NOP);

    a.label("hook_anim_speed_s2");
    a.emit(0xC640_0444); // lwc1 f0, 0x444(s2)
    a.li(reg::T0, 0x0074_7A94);
    a.emit(lw(reg::T0, 0, reg::T0));
    a.bne(reg::S2, reg::T0, "spd_ret");
    a.emit(NOP);

    a.label("spd_mul");
    a.li(reg::T1, addr::GHMODS_SHARED + 0x0430);
    a.emit(lw(reg::T0, 0, reg::T1));
    a.beq(reg::T0, reg::ZERO, "spd_ret");
    a.emit(NOP);
    a.emit(0x4488_3000); // mtc1 t0, f6
    a.emit(0x4480_3800); // mtc1 zero, f7
    a.emit(0x4606_3834); // c.lt.s f7, f6
    a.emit(0x4500_0002); // bc1f +2 -> spd_ret
    a.emit(NOP);
    a.emit(0x4606_0002); // mul.s f0, f0, f6
    a.label("spd_ret");
    a.emit(JR_RA);
    a.emit(NOP);

    // ---- hook_wall_coll (0x001094B8 & 0x00102294: data-driven noclip via SHM_LIVE_FLAGS bit 0) ----
    // Preserves a0..a3, t0, t1 (all ChkCollScrWall args); uses T2 only. Zero self-modifying code at runtime.
    a.label("hook_wall_coll");
    a.emit(lui(reg::T2, (addr::GHMODS_SHARED >> 16) as u16));
    a.emit(lw(reg::T2, 0x0434, reg::T2));
    a.emit(andi(reg::T2, reg::T2, 1));
    a.bne(reg::T2, reg::ZERO, "wall_coll_skip");
    a.emit(daddu(reg::V0, reg::ZERO, reg::ZERO));
    a.emit(j(0x0013_2DA0)); // ChkCollScrWall
    a.emit(NOP);
    a.label("wall_coll_skip");
    a.emit(JR_RA);
    a.emit(NOP);

    // ---- hook_pummel_anywhere (0x00116D44: data-driven via SHM_LIVE_FLAGS bit 2) ----
    // Preserves FP condition flag from c.lt.s @ 0x00116D3C; uses T2 only. Zero self-modifying code.
    a.label("hook_pummel_anywhere");
    a.emit(lui(reg::T2, (addr::GHMODS_SHARED >> 16) as u16));
    a.emit(lw(reg::T2, 0x0434, reg::T2));
    a.emit(andi(reg::T2, reg::T2, 4));
    a.bne(reg::T2, reg::ZERO, "pummel_take_branch");
    a.emit(addiu(reg::V0, reg::ZERO, 2));
    a.bc1f("pummel_take_branch");
    a.emit(NOP);
    a.emit(j(0x0011_6D4C));
    a.emit(NOP);
    a.label("pummel_take_branch");
    a.emit(j(0x0011_6D60));
    a.emit(NOP);

    // ---- Native 3D Enemy Gauges via cIDBase_trans (0x002AAC28) ----
    // Hooks: 0x0028F578 (s3=enemy) and 0x0028FAD4 (s2=enemy). Data-driven from GHMODS_EM_BARS (0x02021800).
    a.label("hook_em_bar_s3");
    a.emit(addiu(reg::SP, reg::SP, -400));
    a.emit(sw(reg::RA, 0x00, reg::SP));
    a.emit(sw(reg::S0, 0x04, reg::SP));
    a.emit(sw(reg::S1, 0x08, reg::SP));
    a.emit(sw(reg::S2, 0x0C, reg::SP));
    a.emit(sw(reg::S3, 0x10, reg::SP));
    a.emit(sw(reg::S4, 0x14, reg::SP));
    a.emit(sw(reg::S5, 0x18, reg::SP));
    a.emit(sw(reg::S6, 0x1C, reg::SP));
    a.emit(daddu(reg::S1, reg::S3, reg::ZERO));
    a.j_rel("em_bar_common");
    a.emit(daddu(reg::S0, reg::A0, reg::ZERO));

    a.label("hook_em_bar_s2");
    a.emit(addiu(reg::SP, reg::SP, -400));
    a.emit(sw(reg::RA, 0x00, reg::SP));
    a.emit(sw(reg::S0, 0x04, reg::SP));
    a.emit(sw(reg::S1, 0x08, reg::SP));
    a.emit(sw(reg::S2, 0x0C, reg::SP));
    a.emit(sw(reg::S3, 0x10, reg::SP));
    a.emit(sw(reg::S4, 0x14, reg::SP));
    a.emit(sw(reg::S5, 0x18, reg::SP));
    a.emit(sw(reg::S6, 0x1C, reg::SP));
    a.emit(daddu(reg::S1, reg::S2, reg::ZERO));
    a.emit(daddu(reg::S0, reg::A0, reg::ZERO));

    a.label("em_bar_common");
    a.emit(jal(0x002A_AC28)); // vanilla HP bar cIDBase_trans(layout)
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));

    a.li(reg::T0, addr::GHMODS_UI_BUF + 0x2200);
    a.emit(lw(reg::T1, 0x00, reg::T0));
    a.li(reg::T2, 0x4748_4252); // "GHBR"
    a.bne(reg::T1, reg::T2, "em_bar_ret");
    a.emit(lw(reg::S5, 0x04, reg::T0));
    a.blez(reg::S5, "em_bar_ret");
    a.emit(sltiu(reg::T1, reg::S5, 49));
    a.bne(reg::T1, reg::ZERO, "em_prescan");
    a.emit(NOP);
    a.emit(addiu(reg::S5, reg::ZERO, 48));

    // Pre-scan before saving entries: exit immediately if no API bar targets this enemy (s1)
    a.label("em_prescan");
    a.emit(daddu(reg::T0, reg::S5, reg::ZERO));
    a.li(reg::T1, addr::GHMODS_UI_BUF + 0x2208);
    a.label("em_pre_lp");
    a.emit(lw(reg::T2, 0x00, reg::T1));
    a.beq(reg::T2, reg::S1, "em_has_bars");
    a.emit(addiu(reg::T0, reg::T0, -1));
    a.bne(reg::T0, reg::ZERO, "em_pre_lp");
    a.emit(addiu(reg::T1, reg::T1, 20));
    a.j_rel("em_bar_ret");
    a.emit(NOP);

    a.label("em_has_bars");
    for reg_chk in [reg::S1, reg::S0] {
        a.emit(lui(reg::T1, 0x0010));
        a.emit(subu(reg::T0, reg_chk, reg::T1));
        a.emit(lui(reg::T1, 0x01F0));
        a.emit(sltu(reg::T0, reg::T0, reg::T1));
        a.beq(reg::T0, reg::ZERO, "em_bar_ret");
        a.emit(NOP);
    }
    a.emit(lbu(reg::T0, 0x19, reg::S0)); // layout + 0x19 hide byte
    a.bne(reg::T0, reg::ZERO, "em_bar_ret");
    a.emit(NOP);

    a.emit(lw(reg::S3, 0x04, reg::S0)); // ent array
    a.emit(lui(reg::T1, 0x0010));
    a.emit(subu(reg::T0, reg::S3, reg::T1));
    a.emit(lui(reg::T1, 0x01F0));
    a.emit(sltu(reg::T0, reg::T0, reg::T1));
    a.beq(reg::T0, reg::ZERO, "em_bar_ret");
    a.emit(lw(reg::S4, 0x0C, reg::S0)); // count
    a.blez(reg::S4, "em_bar_ret");
    a.emit(sltiu(reg::T0, reg::S4, 17));
    a.beq(reg::T0, reg::ZERO, "em_bar_ret");
    a.emit(NOP);

    // Save entries [0..s4) to stack [sp+0x30]
    a.emit(daddu(reg::T0, reg::S4, reg::ZERO));
    a.emit(daddu(reg::T1, reg::S3, reg::ZERO));
    a.emit(addiu(reg::T2, reg::SP, 0x30));
    a.label("em_save_lp");
    a.emit(lw(reg::T3, 0x2C, reg::T1));
    a.emit(sw(reg::T3, 0x00, reg::T2));
    a.emit(lw(reg::T3, 0x64, reg::T1));
    a.emit(sw(reg::T3, 0x04, reg::T2));
    a.emit(lw(reg::T3, 0x54, reg::T1));
    a.emit(sw(reg::T3, 0x08, reg::T2));
    a.emit(lw(reg::T3, 0x58, reg::T1));
    a.emit(sw(reg::T3, 0x0C, reg::T2));
    a.emit(lw(reg::T3, 0x5C, reg::T1));
    a.emit(sw(reg::T3, 0x10, reg::T2));
    a.emit(addiu(reg::T0, reg::T0, -1));
    a.emit(addiu(reg::T1, reg::T1, 0xAC));
    a.bne(reg::T0, reg::ZERO, "em_save_lp");
    a.emit(addiu(reg::T2, reg::T2, 20));

    // Render all queued GHMODS.UI.enemy_bar specs matching s1
    a.li(reg::S6, addr::GHMODS_UI_BUF + 0x2208);
    a.label("em_req_lp");
    a.emit(lw(reg::T0, 0x00, reg::S6));
    a.bne(reg::T0, reg::S1, "em_req_next");
    a.emit(daddu(reg::T0, reg::S4, reg::ZERO));
    a.emit(daddu(reg::T1, reg::S3, reg::ZERO));
    a.emit(addiu(reg::T2, reg::SP, 0x30));
    a.emit(daddu(reg::T5, reg::ZERO, reg::ZERO));

    a.label("em_e_lp");
    a.emit(lw(reg::T3, 0x00, reg::T2));
    a.bgez(reg::T3, "em_e_nxt");
    a.emit(lui(reg::T4, 0x0800));
    a.emit(and_reg(reg::T4, reg::T3, reg::T4));
    a.bne(reg::T4, reg::ZERO, "em_e_nxt");
    a.emit(lb(reg::T4, 0x2A, reg::T1));
    a.emit(addiu(reg::T4, reg::T4, -2));
    a.bgez(reg::T4, "em_e_hide");
    a.emit(NOP);
    a.emit(lwc1(freg::F0, 0x08, reg::T2)); // saved.y
    li_f32(&mut a, reg::T4, 224.0);
    a.emit(mtc1(reg::T4, freg::F1));
    a.emit(lwc1(freg::F2, 0x10, reg::S6)); // spec.scale_y
    a.emit(lwc1(freg::F3, 0x0C, reg::S6)); // spec.offset_y
    a.emit(fp_op(freg::F0, freg::F0, freg::F1, 1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F2, 2));
    a.emit(fp_op(freg::F0, freg::F0, freg::F1, 0));
    a.emit(fp_op(freg::F0, freg::F0, freg::F3, 0));
    a.emit(swc1(freg::F0, 0x54, reg::T1));
    a.emit(lwc1(freg::F0, 0x10, reg::T2)); // saved.sclY
    a.emit(fp_op(freg::F0, freg::F0, freg::F2, 2));
    a.emit(swc1(freg::F0, 0x5C, reg::T1));
    a.emit(lb(reg::T4, 0x2A, reg::T1));
    a.emit(addiu(reg::T4, reg::T4, -1));
    a.bne(reg::T4, reg::ZERO, "em_e_nxt");
    a.emit(lwc1(freg::F1, 0x40, reg::T1));
    a.emit(lwc1(freg::F0, 0x0C, reg::T2));
    li_f32(&mut a, reg::T4, 0.001);
    a.emit(mtc1(reg::T4, freg::F2));
    a.emit(c_lt_s(freg::F2, freg::F1));
    a.bc1f("em_e_one");
    a.emit(NOP);
    a.emit(fp_op(freg::F0, freg::F0, freg::F1, 3));
    a.j_rel("em_e_scl");
    a.emit(NOP);
    a.label("em_e_one");
    li_f32(&mut a, reg::T4, 1.0);
    a.emit(mtc1(reg::T4, freg::F0));
    a.label("em_e_scl");
    a.emit(lwc1(freg::F1, 0x04, reg::S6)); // spec.ratio
    a.emit(fp_op(freg::F0, freg::F0, freg::F1, 2));
    a.emit(swc1(freg::F0, 0x58, reg::T1));
    a.emit(lw(reg::T4, 0x04, reg::T2));
    a.emit(lui(reg::T3, 0xFF00));
    a.emit(and_reg(reg::T4, reg::T4, reg::T3));
    a.emit(lw(reg::T3, 0x08, reg::S6)); // spec.bgr24
    a.emit(or_reg(reg::T4, reg::T4, reg::T3));
    a.emit(sw(reg::T4, 0x64, reg::T1));
    a.j_rel("em_e_nxt");
    a.emit(addiu(reg::T5, reg::ZERO, 1));

    a.label("em_e_hide");
    a.emit(lui(reg::T4, 0x0800));
    a.emit(or_reg(reg::T3, reg::T3, reg::T4));
    a.emit(sw(reg::T3, 0x2C, reg::T1));

    a.label("em_e_nxt");
    a.emit(addiu(reg::T0, reg::T0, -1));
    a.emit(addiu(reg::T1, reg::T1, 0xAC));
    a.bne(reg::T0, reg::ZERO, "em_e_lp");
    a.emit(addiu(reg::T2, reg::T2, 20));

    a.beq(reg::T5, reg::ZERO, "em_req_rst");
    a.emit(NOP);
    a.emit(jal(0x002A_AC28));
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.label("em_req_rst");
    a.jal_label("em_bar_restore");
    a.emit(NOP);

    a.label("em_req_next");
    a.emit(addiu(reg::S5, reg::S5, -1));
    a.bne(reg::S5, reg::ZERO, "em_req_lp");
    a.emit(addiu(reg::S6, reg::S6, 20));

    a.label("em_bar_ret");
    a.emit(lw(reg::RA, 0x00, reg::SP));
    a.emit(lw(reg::S0, 0x04, reg::SP));
    a.emit(lw(reg::S1, 0x08, reg::SP));
    a.emit(lw(reg::S2, 0x0C, reg::SP));
    a.emit(lw(reg::S3, 0x10, reg::SP));
    a.emit(lw(reg::S4, 0x14, reg::SP));
    a.emit(lw(reg::S5, 0x18, reg::SP));
    a.emit(lw(reg::S6, 0x1C, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 400));

    a.label("em_bar_restore");
    a.emit(daddu(reg::T0, reg::S4, reg::ZERO));
    a.emit(daddu(reg::T1, reg::S3, reg::ZERO));
    a.emit(addiu(reg::T2, reg::SP, 0x30));
    a.label("em_rst_lp");
    a.emit(lw(reg::T3, 0x00, reg::T2));
    a.emit(sw(reg::T3, 0x2C, reg::T1));
    a.emit(lw(reg::T3, 0x04, reg::T2));
    a.emit(sw(reg::T3, 0x64, reg::T1));
    a.emit(lw(reg::T3, 0x08, reg::T2));
    a.emit(sw(reg::T3, 0x54, reg::T1));
    a.emit(lw(reg::T3, 0x0C, reg::T2));
    a.emit(sw(reg::T3, 0x58, reg::T1));
    a.emit(lw(reg::T3, 0x10, reg::T2));
    a.emit(sw(reg::T3, 0x5C, reg::T1));
    a.emit(addiu(reg::T0, reg::T0, -1));
    a.emit(addiu(reg::T1, reg::T1, 0xAC));
    a.bne(reg::T0, reg::ZERO, "em_rst_lp");
    a.emit(addiu(reg::T2, reg::T2, 20));
    a.emit(JR_RA);
    a.emit(NOP);

    // ---- Native 2D PS2 GS UI Renderer in MoveObj__Fv_loop (0x0030F1EC) ----
    // Renders GHMODS_GS_UI (0x02020000) via Draw_Poly_sc (0x0015F2B0) & cMessDrawFont (0x005E7510).
    a.label("hook_gs_ui");
    a.emit(addiu(reg::SP, reg::SP, -64));
    a.emit(sw(reg::RA, 0x00, reg::SP));
    a.emit(sw(reg::S0, 0x04, reg::SP));
    a.emit(sw(reg::S1, 0x08, reg::SP));
    a.emit(sw(reg::S2, 0x0C, reg::SP));
    a.emit(sw(reg::S3, 0x10, reg::SP));
    a.emit(sw(reg::S4, 0x14, reg::SP));

    a.emit(jal(0x002E_0DA8)); // original MoveObj__Fv_loop call
    a.emit(NOP);

    a.li(reg::T0, addr::GHMODS_UI_BUF);
    a.emit(lw(reg::T1, 0x00, reg::T0));
    a.li(reg::T2, 0x4748_5549); // "GHUI"
    a.bne(reg::T1, reg::T2, "gs_ui_ret");
    a.emit(lw(reg::S2, 0x04, reg::T0));
    a.blez(reg::S2, "gs_ui_ret");
    a.emit(sltiu(reg::T1, reg::S2, 65));
    a.bne(reg::T1, reg::ZERO, "gs_ui_start");
    a.emit(NOP);
    a.emit(addiu(reg::S2, reg::ZERO, 64));

    a.label("gs_ui_start");
    a.li(reg::S0, addr::GHMODS_UI_BUF + 0x10);
    a.emit(daddu(reg::S1, reg::ZERO, reg::ZERO));

    a.label("gs_ui_loop");
    a.emit(lbu(reg::S3, 0x00, reg::S0)); // kind: 1=Rect, 2=Bar, 3=Text
    a.emit(addiu(reg::T0, reg::ZERO, 1));
    a.beq(reg::S3, reg::T0, "gs_do_rect");
    a.emit(addiu(reg::T0, reg::ZERO, 2));
    a.beq(reg::S3, reg::T0, "gs_do_bar");
    a.emit(NOP);
    a.j_rel("gs_chk_text");
    a.emit(NOP);

    a.label("gs_do_rect");
    a.emit(lw(reg::A0, 0x18, reg::S0)); // stroke/border abgr
    a.beq(reg::A0, reg::ZERO, "gs_rect_fill");
    a.emit(NOP);
    // Top border: (x - 1, y - 1, w + 2, 1)
    a.emit(lwc1(freg::F0, 0x04, reg::S0));
    a.emit(lwc1(freg::F1, 0x08, reg::S0));
    a.emit(lwc1(freg::F2, 0x0C, reg::S0));
    li_f32(&mut a, reg::T0, 1.0);
    a.emit(mtc1(reg::T0, freg::F4));
    a.emit(mtc1(reg::T0, freg::F7));
    li_f32(&mut a, reg::T0, 2.0);
    a.emit(mtc1(reg::T0, freg::F5));
    a.emit(fp_op(freg::F12, freg::F0, freg::F4, 1));
    a.emit(fp_op(freg::F13, freg::F1, freg::F4, 1));
    a.emit(fp_op(freg::F6, freg::F2, freg::F5, 0));
    a.jal_label("gs_draw_quad");
    a.emit(NOP);
    // Bottom border: (x - 1, y + h, w + 2, 1)
    a.emit(lwc1(freg::F0, 0x04, reg::S0));
    a.emit(lwc1(freg::F1, 0x08, reg::S0));
    a.emit(lwc1(freg::F2, 0x0C, reg::S0));
    a.emit(lwc1(freg::F3, 0x10, reg::S0));
    li_f32(&mut a, reg::T0, 1.0);
    a.emit(mtc1(reg::T0, freg::F4));
    a.emit(mtc1(reg::T0, freg::F7));
    li_f32(&mut a, reg::T0, 2.0);
    a.emit(mtc1(reg::T0, freg::F5));
    a.emit(fp_op(freg::F12, freg::F0, freg::F4, 1));
    a.emit(fp_op(freg::F13, freg::F1, freg::F3, 0));
    a.emit(fp_op(freg::F6, freg::F2, freg::F5, 0));
    a.emit(lw(reg::A0, 0x18, reg::S0));
    a.jal_label("gs_draw_quad");
    a.emit(NOP);
    // Left border: (x - 1, y, 1, h)
    a.emit(lwc1(freg::F0, 0x04, reg::S0));
    a.emit(lwc1(freg::F13, 0x08, reg::S0));
    a.emit(lwc1(freg::F7, 0x10, reg::S0));
    li_f32(&mut a, reg::T0, 1.0);
    a.emit(mtc1(reg::T0, freg::F4));
    a.emit(mtc1(reg::T0, freg::F6));
    a.emit(fp_op(freg::F12, freg::F0, freg::F4, 1));
    a.emit(lw(reg::A0, 0x18, reg::S0));
    a.jal_label("gs_draw_quad");
    a.emit(NOP);
    // Right border: (x + w, y, 1, h)
    a.emit(lwc1(freg::F0, 0x04, reg::S0));
    a.emit(lwc1(freg::F2, 0x0C, reg::S0));
    a.emit(lwc1(freg::F13, 0x08, reg::S0));
    a.emit(lwc1(freg::F7, 0x10, reg::S0));
    li_f32(&mut a, reg::T0, 1.0);
    a.emit(mtc1(reg::T0, freg::F6));
    a.emit(fp_op(freg::F12, freg::F0, freg::F2, 0));
    a.emit(lw(reg::A0, 0x18, reg::S0));
    a.jal_label("gs_draw_quad");
    a.emit(NOP);
    a.label("gs_rect_fill");
    a.emit(lw(reg::A0, 0x14, reg::S0));
    a.beq(reg::A0, reg::ZERO, "gs_chk_text");
    a.emit(NOP);
    a.emit(lwc1(freg::F12, 0x04, reg::S0));
    a.emit(lwc1(freg::F13, 0x08, reg::S0));
    a.emit(lwc1(freg::F6, 0x0C, reg::S0));
    a.emit(lwc1(freg::F7, 0x10, reg::S0));
    a.jal_label("gs_draw_quad");
    a.emit(NOP);
    a.j_rel("gs_chk_text");
    a.emit(NOP);

    // hook_font_color @ 0x002AF844 (replaces jal 0x002A4E58; delay slot sets a1 = 0x80808080):
    // When [GHMODS_UI_BUF + 0x0C] != 0, override font RGBA color (t0 is live, use t1/t2 only).
    a.label("hook_font_color");
    a.li(reg::T1, addr::GHMODS_UI_BUF);
    a.emit(lw(reg::T2, 0x0C, reg::T1));
    a.beq(reg::T2, reg::ZERO, "font_col_pass");
    a.emit(NOP);
    a.emit(daddu(reg::A1, reg::T2, reg::ZERO));
    a.label("font_col_pass");
    a.emit(j(0x002A_4E58));
    a.emit(NOP);

    a.label("gs_do_bar");
    a.emit(lw(reg::A0, 0x18, reg::S0)); // bg_abgr track
    a.beq(reg::A0, reg::ZERO, "gs_bar_fill");
    a.emit(lwc1(freg::F12, 0x04, reg::S0));
    a.emit(lwc1(freg::F13, 0x08, reg::S0));
    a.emit(lwc1(freg::F6, 0x0C, reg::S0));
    a.emit(lwc1(freg::F7, 0x10, reg::S0));
    a.jal_label("gs_draw_quad");
    a.emit(NOP);
    a.label("gs_bar_fill");
    a.emit(lw(reg::A0, 0x14, reg::S0)); // fg_abgr
    a.beq(reg::A0, reg::ZERO, "gs_chk_text");
    a.emit(lwc1(freg::F4, 0x1C, reg::S0)); // ratio
    a.emit(mtc1(reg::ZERO, freg::F5));
    a.emit(c_lt_s(freg::F5, freg::F4));
    a.bc1f("gs_chk_text");
    a.emit(lwc1(freg::F2, 0x0C, reg::S0));
    li_f32(&mut a, reg::T0, 1.0);
    a.emit(mtc1(reg::T0, freg::F0));
    li_f32(&mut a, reg::T0, 2.0);
    a.emit(mtc1(reg::T0, freg::F1));
    a.emit(fp_op(freg::F6, freg::F2, freg::F1, 1)); // w - 2
    a.emit(fp_op(freg::F6, freg::F6, freg::F4, 2)); // * ratio
    a.emit(c_lt_s(freg::F5, freg::F6));
    a.bc1f("gs_chk_text");
    a.emit(lwc1(freg::F3, 0x10, reg::S0));
    a.emit(fp_op(freg::F7, freg::F3, freg::F1, 1)); // h - 2
    a.emit(c_lt_s(freg::F5, freg::F7));
    a.bc1f("gs_chk_text");
    a.emit(lwc1(freg::F12, 0x04, reg::S0));
    a.emit(lwc1(freg::F13, 0x08, reg::S0));
    a.emit(fp_op(freg::F12, freg::F12, freg::F0, 0));
    a.emit(fp_op(freg::F13, freg::F13, freg::F0, 0));
    a.jal_label("gs_draw_quad");
    a.emit(NOP);

    a.label("gs_chk_text");
    a.emit(lw(reg::S3, 0x20, reg::S0)); // text_ptr (u16[] native glyphs)
    a.emit(lui(reg::T0, 0x0202));
    a.emit(subu(reg::T1, reg::S3, reg::T0));
    a.emit(lui(reg::T0, 0x0002));
    a.emit(sltu(reg::T1, reg::T1, reg::T0));
    a.beq(reg::T1, reg::ZERO, "gs_ui_next");
    a.emit(NOP);
    // Guard: font/message manager [0x003C23A4] must be initialized before calling cMessDrawFont
    a.li(reg::T0, 0x003C_23A4);
    a.emit(lw(reg::T0, 0, reg::T0));
    a.emit(lui(reg::T1, 0x0010));
    a.emit(subu(reg::T0, reg::T0, reg::T1));
    a.emit(lui(reg::T1, 0x01F0));
    a.emit(sltu(reg::T0, reg::T0, reg::T1));
    a.beq(reg::T0, reg::ZERO, "gs_ui_next");
    a.emit(NOP);
    a.li(reg::S4, 0x005E_7510); // global cMessDrawFont drawer
    a.emit(jal(0x002A_F3F8)); // cMessDrawFont_setEnvInit
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    a.emit(addiu(reg::A1, reg::ZERO, 1));
    a.emit(addiu(reg::A2, reg::ZERO, 5));
    a.emit(jal(0x002A_F710)); // setFontType(1, 5)
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    li_f32(&mut a, reg::T0, 128.0);
    a.emit(mtc1(reg::T0, freg::F12));
    a.emit(jal(0x002A_F720)); // setAlpha(128.0f)
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    a.emit(daddu(reg::A1, reg::S3, reg::ZERO)); // +0x04 = body base
    a.emit(daddu(reg::A2, reg::S3, reg::ZERO)); // +0x0C = active u16* body ptr
    a.emit(daddu(reg::A3, reg::ZERO, reg::ZERO));
    a.emit(jal(0x002A_F628)); // cMessDrawFont_setBodyData
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    a.emit(daddu(reg::A1, reg::ZERO, reg::ZERO));
    a.emit(lui(reg::A2, 0x0FFF));
    a.emit(ori(reg::A2, reg::A2, 0xFFFF));
    a.emit(jal(0x002A_F648)); // setDrawCounter
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    a.emit(lbu(reg::A1, 0x01, reg::S0)); // align: 0=left, 1=center
    a.emit(lwc1(freg::F12, 0x24, reg::S0));
    a.emit(lwc1(freg::F13, 0x28, reg::S0));
    a.emit(jal(0x002A_F658)); // setDrawPos
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    a.emit(lwc1(freg::F12, 0x2C, reg::S0));
    a.emit(lwc1(freg::F13, 0x30, reg::S0));
    a.emit(jal(0x002A_F698)); // setScale
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    a.li(reg::T1, addr::GHMODS_UI_BUF);
    a.emit(lw(reg::T0, 0x34, reg::S0)); // text_col (GS 0xAABBGGRR, 0 = vanilla white)
    a.emit(sw(reg::T0, 0x0C, reg::T1));
    a.emit(daddu(reg::A1, reg::ZERO, reg::ZERO));
    a.emit(daddu(reg::A2, reg::ZERO, reg::ZERO));
    a.emit(jal(0x002A_F728)); // cMessDrawFont_draw(drawer, 0, 0)
    a.emit(daddu(reg::A0, reg::S4, reg::ZERO));
    a.li(reg::T1, addr::GHMODS_UI_BUF);
    a.emit(sw(reg::ZERO, 0x0C, reg::T1));

    a.label("gs_ui_next");
    a.emit(addiu(reg::S1, reg::S1, 1));
    a.bne(reg::S1, reg::S2, "gs_ui_loop");
    a.emit(addiu(reg::S0, reg::S0, 0x40));

    a.label("gs_ui_ret");
    a.emit(lw(reg::RA, 0x00, reg::SP));
    a.emit(lw(reg::S0, 0x04, reg::SP));
    a.emit(lw(reg::S1, 0x08, reg::SP));
    a.emit(lw(reg::S2, 0x0C, reg::SP));
    a.emit(lw(reg::S3, 0x10, reg::SP));
    a.emit(lw(reg::S4, 0x14, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 64));

    // ---- Ally AI & combat allegiance hooks (active only for cEm marked "ALLY" at +0x1624) ----
    let ally_state = addr::GHMODS_GS_UI + 0x1F00;
    const ALLY_TAG: u32 = 0x414C_4C59; // "ALLY" (player faction)
    const FFA_TAG: u32 = 0x4646_4121;  // "FFA!" (free-for-all berserker faction)

    // Helper: branch to `not_cem` if `obj` is not a cEm subclass (kind u16 @ +0x2FE not in 0x200..0x27F)
    let emit_chk_cem = |a: &mut Asm, obj: u8, tmp: u8, not_cem: &str| {
        a.emit(lhu(tmp, 0x2FE, obj));
        a.emit(addiu(tmp, tmp, -0x200));
        a.emit(sltiu(tmp, tmp, 0x80));
        a.beq(tmp, reg::ZERO, not_cem);
        a.emit(NOP);
    };

    // hook_ally_tick @ 0x00208BE0: generic AI faction / target-override / behavior router
    // Per-cEm control fields: +0x1624 faction (0=enemy, ALLY_TAG, FFA_TAG), +0x1628 target override cEm*, +0x162C flags (b0=passive, b1=aggressive, b2=no_grab)
    a.label("hook_ally_tick");
    a.emit(lh(reg::T0, 0x54A, reg::A0));
    a.blez(reg::T0, "ally_orig_tick");
    a.emit(NOP);
    a.emit(addiu(reg::SP, reg::SP, -128));
    a.emit(sq(reg::S0, 0x20, reg::SP));
    a.emit(sq(reg::S1, 0x30, reg::SP));
    a.emit(sq(reg::S2, 0x40, reg::SP));
    a.emit(sq(reg::S3, 0x50, reg::SP));
    a.emit(sd(reg::RA, 0x60, reg::SP));
    a.emit(daddu(reg::S0, reg::A0, reg::ZERO));
    a.li(reg::S3, ally_state);

    // Passive behavior flag (bit 0 @ +0x162C): hold idle against dummy target with attacks gated off
    a.emit(lw(reg::T0, 0x162C, reg::S0));
    a.emit(andi(reg::T0, reg::T0, 1));
    a.beq(reg::T0, reg::ZERO, "ai_chk_override");
    a.emit(NOP);
    a.emit(sw(reg::ZERO, 0x40, reg::S3));
    a.emit(daddu(reg::S1, reg::ZERO, reg::ZERO));
    a.j_rel("ally_set_tgt");
    a.emit(NOP);

    // Explicit target override (+0x1628): if valid living cEm* != self, engage it directly
    a.label("ai_chk_override");
    a.emit(lw(reg::S1, 0x1628, reg::S0));
    a.beq(reg::S1, reg::ZERO, "ai_chk_faction");
    a.emit(NOP);
    a.beq(reg::S1, reg::S0, "ai_clear_override");
    a.emit(NOP);
    a.li(reg::T0, 0x0010_0000);
    a.emit(sltu(reg::T1, reg::S1, reg::T0));
    a.bne(reg::T1, reg::ZERO, "ai_clear_override");
    a.emit(NOP);
    a.li(reg::T0, 0x0200_0000);
    a.emit(sltu(reg::T1, reg::S1, reg::T0));
    a.beq(reg::T1, reg::ZERO, "ai_clear_override");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::S1, reg::T0, "ai_clear_override");
    a.emit(lh(reg::T0, 0x54A, reg::S1));
    a.blez(reg::T0, "ai_clear_override");
    a.emit(NOP);
    a.emit(addiu(reg::T0, reg::ZERO, 1));
    a.emit(sw(reg::T0, 0x40, reg::S3));
    a.jal_label("ally_prep_flags");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    // Group 3 (native FFA bucket: give=7 hits {2,4,6,8}, take=8 hit by {1,3,5,7}) allows hitting any target
    a.emit(addiu(reg::A1, reg::ZERO, 3));
    a.jal_label("ally_set_hitunits");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.j_rel("ally_set_tgt");
    a.emit(NOP);

    a.label("ai_clear_override");
    a.emit(sw(reg::ZERO, 0x1628, reg::S0));

    // Faction dispatch (+0x1624)
    a.label("ai_chk_faction");
    a.emit(lw(reg::T0, 0x1624, reg::S0));
    a.li(reg::T1, ALLY_TAG);
    a.beq(reg::T0, reg::T1, "ally_faction_branch");
    a.emit(NOP);
    a.li(reg::T1, FFA_TAG);
    a.beq(reg::T0, reg::T1, "ffa_faction_branch");
    a.emit(NOP);
    a.j_rel("ally_enemy_branch");
    a.emit(NOP);

    // Player faction (ALLY): bucket 0, target nearest living non-ally cEm of ANY subclass
    a.label("ally_faction_branch");
    a.emit(addiu(reg::T0, reg::ZERO, 1));
    a.emit(sw(reg::T0, 0x40, reg::S3));
    a.jal_label("ally_prep_flags");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(addiu(reg::A1, reg::ZERO, 0));
    a.jal_label("ally_set_hitunits");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::S1, reg::ZERO, reg::ZERO));
    a.li(reg::T0, 0x60AD_78EC); // 1e20f
    a.emit(mtc1(reg::T0, freg::F12));
    a.emit(lwc1(freg::F14, 0xB0, reg::S0));
    a.emit(lwc1(freg::F16, 0xB8, reg::S0));
    a.emit(lui(reg::T0, 0x0058));
    a.emit(lw(reg::T0, 0x69F0, reg::T0));
    a.li(reg::T4, ALLY_TAG);
    a.beq(reg::T0, reg::ZERO, "ally_set_tgt");
    a.emit(NOP);
    a.label("ally_scan_loop");
    a.emit(lw(reg::T1, 0x08, reg::T0));
    a.beq(reg::T1, reg::ZERO, "ally_scan_next");
    a.emit(NOP);
    a.beq(reg::T1, reg::S0, "ally_scan_next");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::T1, reg::T2, "ally_scan_next");
    a.emit(lw(reg::T2, 0x1624, reg::T1));
    a.beq(reg::T2, reg::T4, "ally_scan_next");
    a.emit(NOP);
    a.emit(lh(reg::T2, 0x54A, reg::T1));
    a.blez(reg::T2, "ally_scan_next");
    a.emit(NOP);
    a.emit(lbu(reg::T2, 0x615, reg::T1));
    a.bne(reg::T2, reg::ZERO, "ally_scan_next");
    a.emit(NOP);
    a.emit(lbu(reg::T2, 0x616, reg::T1));
    a.bne(reg::T2, reg::ZERO, "ally_scan_next");
    a.emit(NOP);
    a.emit(lwc1(freg::F0, 0xB0, reg::T1));
    a.emit(lwc1(freg::F2, 0xB8, reg::T1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F14, 1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F0, 2));
    a.emit(fp_op(freg::F2, freg::F2, freg::F16, 1));
    a.emit(fp_op(freg::F2, freg::F2, freg::F2, 2));
    a.emit(fp_op(freg::F0, freg::F0, freg::F2, 0));
    a.emit(c_lt_s(freg::F0, freg::F12));
    a.emit(NOP);
    a.bc1f("ally_scan_next");
    a.emit(NOP);
    a.emit(fp_op(freg::F12, freg::F0, 0, 0x06));
    a.emit(daddu(reg::S1, reg::T1, reg::ZERO));
    a.label("ally_scan_next");
    a.emit(lw(reg::T0, 0x04, reg::T0));
    a.bne(reg::T0, reg::ZERO, "ally_scan_loop");
    a.emit(NOP);
    a.j_rel("ally_set_tgt");
    a.emit(NOP);

    // Free-for-all faction (FFA!): attacks nearest living cEm of ANY faction (or Gene if alone)
    a.label("ffa_faction_branch");
    a.emit(addiu(reg::T0, reg::ZERO, 1));
    a.emit(sw(reg::T0, 0x40, reg::S3));
    a.jal_label("ally_prep_flags");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::S1, reg::ZERO, reg::ZERO));
    a.li(reg::T0, 0x60AD_78EC); // 1e20f
    a.emit(mtc1(reg::T0, freg::F12));
    a.emit(lwc1(freg::F14, 0xB0, reg::S0));
    a.emit(lwc1(freg::F16, 0xB8, reg::S0));
    a.emit(lui(reg::T0, 0x0058));
    a.emit(lw(reg::T0, 0x69F0, reg::T0));
    a.beq(reg::T0, reg::ZERO, "ffa_scan_done");
    a.emit(NOP);
    a.label("ffa_scan_loop");
    a.emit(lw(reg::T1, 0x08, reg::T0));
    a.beq(reg::T1, reg::ZERO, "ffa_scan_next");
    a.emit(NOP);
    a.beq(reg::T1, reg::S0, "ffa_scan_next");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::T1, reg::T2, "ffa_scan_next");
    a.emit(lh(reg::T2, 0x54A, reg::T1));
    a.blez(reg::T2, "ffa_scan_next");
    a.emit(NOP);
    a.emit(lbu(reg::T2, 0x615, reg::T1));
    a.bne(reg::T2, reg::ZERO, "ffa_scan_next");
    a.emit(NOP);
    a.emit(lbu(reg::T2, 0x616, reg::T1));
    a.bne(reg::T2, reg::ZERO, "ffa_scan_next");
    a.emit(NOP);
    a.emit(lwc1(freg::F0, 0xB0, reg::T1));
    a.emit(lwc1(freg::F2, 0xB8, reg::T1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F14, 1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F0, 2));
    a.emit(fp_op(freg::F2, freg::F2, freg::F16, 1));
    a.emit(fp_op(freg::F2, freg::F2, freg::F2, 2));
    a.emit(fp_op(freg::F0, freg::F0, freg::F2, 0));
    a.emit(c_lt_s(freg::F0, freg::F12));
    a.emit(NOP);
    a.bc1f("ffa_scan_next");
    a.emit(NOP);
    a.emit(fp_op(freg::F12, freg::F0, 0, 0x06));
    a.emit(daddu(reg::S1, reg::T1, reg::ZERO));
    a.label("ffa_scan_next");
    a.emit(lw(reg::T0, 0x04, reg::T0));
    a.bne(reg::T0, reg::ZERO, "ffa_scan_loop");
    a.emit(NOP);
    a.label("ffa_scan_done");
    a.beq(reg::S1, reg::ZERO, "ffa_no_target");
    a.emit(NOP);
    // Group 3 is vanilla God Hand's native free-for-all collision bucket (hits ALL groups including other Group 3)
    a.emit(addiu(reg::A1, reg::ZERO, 3));
    a.jal_label("ally_set_hitunits");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.j_rel("ally_set_tgt");
    a.emit(NOP);
    a.label("ffa_no_target");
    a.emit(addiu(reg::A1, reg::ZERO, 3));
    a.jal_label("ally_set_hitunits");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(sw(reg::ZERO, 0x40, reg::S3));
    a.j_rel("ally_no_swap");
    a.emit(NOP);

    a.label("ally_set_tgt");
    a.emit(sw(reg::S1, 0x34, reg::S3));
    a.beq(reg::S1, reg::ZERO, "ally_idle_pos");
    a.emit(NOP);
    a.emit(lw(reg::T0, 0xB0, reg::S1));
    a.emit(sw(reg::T0, 0x16B0, reg::S0));
    a.emit(lw(reg::T0, 0xB4, reg::S1));
    a.emit(sw(reg::T0, 0x16B4, reg::S0));
    a.emit(lw(reg::T0, 0xB8, reg::S1));
    a.emit(sw(reg::T0, 0x16B8, reg::S0));
    a.j_rel("ally_run_swapped");
    a.emit(NOP);
    a.label("ally_idle_pos");
    a.emit(lw(reg::T0, 0xB0, reg::S0));
    a.emit(sw(reg::T0, 0x16B0, reg::S0));
    a.emit(lw(reg::T0, 0xB4, reg::S0));
    a.emit(sw(reg::T0, 0x16B4, reg::S0));
    a.emit(lw(reg::T0, 0xB8, reg::S0));
    a.emit(sw(reg::T0, 0x16B8, reg::S0));
    a.j_rel("ally_run_swapped");
    a.emit(NOP);

    // Normal enemy faction: ensure bucket 1, engage nearest living ALLY or FFA within 15m or closer than Gene
    a.label("ally_enemy_branch");
    a.emit(addiu(reg::A1, reg::ZERO, 1));
    a.jal_label("ally_set_hitunits");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(sw(reg::ZERO, 0x40, reg::S3));
    a.emit(daddu(reg::S1, reg::ZERO, reg::ZERO));
    a.li(reg::T0, 0x60AD_78EC);
    a.emit(mtc1(reg::T0, freg::F12));
    a.emit(lwc1(freg::F14, 0xB0, reg::S0));
    a.emit(lwc1(freg::F16, 0xB8, reg::S0));
    a.emit(lui(reg::T0, 0x0058));
    a.emit(lw(reg::T0, 0x69F0, reg::T0));
    a.li(reg::T3, ALLY_TAG);
    a.li(reg::T4, FFA_TAG);
    a.beq(reg::T0, reg::ZERO, "ally_no_swap");
    a.emit(NOP);
    a.label("ally_escan_loop");
    a.emit(lw(reg::T1, 0x08, reg::T0));
    a.beq(reg::T1, reg::ZERO, "ally_escan_next");
    a.emit(NOP);
    a.beq(reg::T1, reg::S0, "ally_escan_next");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::T1, reg::T2, "ally_escan_next");
    a.emit(lw(reg::T2, 0x1624, reg::T1));
    a.beq(reg::T2, reg::T3, "ally_escan_hp");
    a.emit(NOP);
    a.bne(reg::T2, reg::T4, "ally_escan_next");
    a.emit(NOP);
    a.label("ally_escan_hp");
    a.emit(lh(reg::T2, 0x54A, reg::T1));
    a.blez(reg::T2, "ally_escan_next");
    a.emit(NOP);
    a.emit(lbu(reg::T2, 0x615, reg::T1));
    a.bne(reg::T2, reg::ZERO, "ally_escan_next");
    a.emit(NOP);
    a.emit(lbu(reg::T2, 0x616, reg::T1));
    a.bne(reg::T2, reg::ZERO, "ally_escan_next");
    a.emit(NOP);
    a.emit(lwc1(freg::F0, 0xB0, reg::T1));
    a.emit(lwc1(freg::F2, 0xB8, reg::T1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F14, 1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F0, 2));
    a.emit(fp_op(freg::F2, freg::F2, freg::F16, 1));
    a.emit(fp_op(freg::F2, freg::F2, freg::F2, 2));
    a.emit(fp_op(freg::F0, freg::F0, freg::F2, 0));
    a.emit(c_lt_s(freg::F0, freg::F12));
    a.emit(NOP);
    a.bc1f("ally_escan_next");
    a.emit(NOP);
    a.emit(fp_op(freg::F12, freg::F0, 0, 0x06));
    a.emit(daddu(reg::S1, reg::T1, reg::ZERO));
    a.label("ally_escan_next");
    a.emit(lw(reg::T0, 0x04, reg::T0));
    a.bne(reg::T0, reg::ZERO, "ally_escan_loop");
    a.emit(NOP);
    a.beq(reg::S1, reg::ZERO, "ally_no_swap");
    a.emit(NOP);
    a.emit(lui(reg::T0, 0x4361)); // 225.0f (15m^2)
    a.emit(mtc1(reg::T0, freg::F0));
    a.emit(c_lt_s(freg::F0, freg::F12));
    a.emit(NOP);
    a.bc1f("ally_enemy_engage");
    a.emit(NOP);
    a.emit(lui(reg::T0, 0x0074));
    a.emit(lw(reg::T1, 0x7A94, reg::T0));
    a.beq(reg::T1, reg::ZERO, "ally_enemy_engage");
    a.emit(NOP);
    a.emit(lwc1(freg::F0, 0xB0, reg::T1));
    a.emit(lwc1(freg::F2, 0xB8, reg::T1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F14, 1));
    a.emit(fp_op(freg::F0, freg::F0, freg::F0, 2));
    a.emit(fp_op(freg::F2, freg::F2, freg::F16, 1));
    a.emit(fp_op(freg::F2, freg::F2, freg::F2, 2));
    a.emit(fp_op(freg::F0, freg::F0, freg::F2, 0));
    a.emit(c_lt_s(freg::F12, freg::F0));
    a.emit(NOP);
    a.bc1f("ally_no_swap");
    a.emit(NOP);
    a.label("ally_enemy_engage");
    a.emit(sw(reg::S1, 0x34, reg::S3));
    a.emit(addiu(reg::T0, reg::ZERO, 1));
    a.emit(sw(reg::T0, 0x40, reg::S3));
    a.j_rel("ally_run_swapped");
    a.emit(NOP);

    a.label("ally_no_swap");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(lq(reg::S0, 0x20, reg::SP));
    a.emit(lq(reg::S1, 0x30, reg::SP));
    a.emit(lq(reg::S2, 0x40, reg::SP));
    a.emit(lq(reg::S3, 0x50, reg::SP));
    a.emit(ld(reg::RA, 0x60, reg::SP));
    a.emit(addiu(reg::SP, reg::SP, 128));
    a.label("ally_orig_tick");
    a.emit(lui(reg::V0, 0x0074));
    a.emit(addiu(reg::SP, reg::SP, -304));
    a.emit(j(0x0020_8BE8));
    a.emit(NOP);

    // Temporarily swap player target coordinates during this AI tick, then restore verbatim
    a.label("ally_run_swapped");
    a.emit(lui(reg::T0, 0x0074));
    a.emit(lw(reg::S2, 0x7A94, reg::T0));
    a.beq(reg::S2, reg::ZERO, "ally_call_tick");
    a.emit(NOP);
    for (sp_off, pl_off) in [
        (0x00, 0xF0), (0x04, 0xB0), (0x08, 0xB4), (0x0C, 0xB8),
        (0x10, 0x630), (0x14, 0x634), (0x18, 0x638), (0x1C, 0x63C),
    ] {
        a.emit(lw(reg::T0, pl_off, reg::S2));
        a.emit(sw(reg::T0, sp_off, reg::SP));
    }
    a.beq(reg::S1, reg::ZERO, "ally_dummy_tgt");
    a.emit(NOP);
    a.emit(lw(reg::T0, 0xF0, reg::S1));
    a.beq(reg::T0, reg::ZERO, "ally_dummy_tgt");
    a.emit(NOP);
    a.emit(sw(reg::T0, 0xF0, reg::S2));
    a.emit(lw(reg::T0, 0xB0, reg::S1));
    a.emit(sw(reg::T0, 0xB0, reg::S2));
    a.emit(sw(reg::T0, 0x630, reg::S2));
    a.emit(lw(reg::T0, 0xB4, reg::S1));
    a.emit(sw(reg::T0, 0xB4, reg::S2));
    a.emit(sw(reg::T0, 0x634, reg::S2));
    a.emit(lw(reg::T0, 0xB8, reg::S1));
    a.emit(sw(reg::T0, 0xB8, reg::S2));
    a.emit(sw(reg::T0, 0x638, reg::S2));
    a.emit(lui(reg::T0, 0x3F80));
    a.emit(sw(reg::T0, 0x63C, reg::S2));
    a.j_rel("ally_mark_swap");
    a.emit(NOP);
    a.label("ally_dummy_tgt");
    a.emit(lui(reg::T0, 0x4140)); // 12.0f
    a.emit(mtc1(reg::T0, freg::F4));
    a.emit(lwc1(freg::F0, 0xB0, reg::S0));
    a.emit(fp_op(freg::F0, freg::F0, freg::F4, 0));
    a.emit(swc1(freg::F0, 0x20, reg::S3));
    a.emit(lwc1(freg::F0, 0xB4, reg::S0));
    a.emit(swc1(freg::F0, 0x24, reg::S3));
    a.emit(lwc1(freg::F0, 0xB8, reg::S0));
    a.emit(fp_op(freg::F0, freg::F0, freg::F4, 0));
    a.emit(swc1(freg::F0, 0x28, reg::S3));
    a.emit(lui(reg::T0, 0x3F80));
    a.emit(sw(reg::T0, 0x2C, reg::S3));
    a.emit(addiu(reg::T0, reg::S3, 0x20));
    a.emit(sw(reg::T0, 0xF0, reg::S2));
    a.emit(lw(reg::T1, 0x20, reg::S3));
    a.emit(sw(reg::T1, 0xB0, reg::S2));
    a.emit(sw(reg::T1, 0x630, reg::S2));
    a.emit(lw(reg::T1, 0x24, reg::S3));
    a.emit(sw(reg::T1, 0xB4, reg::S2));
    a.emit(sw(reg::T1, 0x634, reg::S2));
    a.emit(lw(reg::T1, 0x28, reg::S3));
    a.emit(sw(reg::T1, 0xB8, reg::S2));
    a.emit(sw(reg::T1, 0x638, reg::S2));
    a.emit(lw(reg::T1, 0x2C, reg::S3));
    a.emit(sw(reg::T1, 0x63C, reg::S2));
    a.label("ally_mark_swap");
    a.emit(addiu(reg::T0, reg::ZERO, 1));
    a.emit(sw(reg::T0, 0x00, reg::S3));
    a.label("ally_call_tick");
    a.emit(lui(reg::T0, 0x0074));
    a.emit(lw(reg::T1, 0x74A8, reg::T0));
    a.emit(sw(reg::T1, 0x68, reg::SP));
    a.emit(sw(reg::ZERO, 0x74A8, reg::T0));
    a.jal_label("ally_orig_tick");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(lui(reg::T0, 0x0074));
    a.emit(lw(reg::T1, 0x68, reg::SP));
    a.emit(sw(reg::T1, 0x74A8, reg::T0));
    a.emit(sw(reg::ZERO, 0x00, reg::S3));
    a.emit(sw(reg::ZERO, 0x40, reg::S3));
    a.beq(reg::S2, reg::ZERO, "ally_swap_done");
    a.emit(NOP);
    for (sp_off, pl_off) in [
        (0x00, 0xF0), (0x04, 0xB0), (0x08, 0xB4), (0x0C, 0xB8),
        (0x10, 0x630), (0x14, 0x634), (0x18, 0x638), (0x1C, 0x63C),
    ] {
        a.emit(lw(reg::T0, sp_off, reg::SP));
        a.emit(sw(reg::T0, pl_off, reg::S2));
    }
    a.label("ally_swap_done");
    a.emit(lq(reg::S0, 0x20, reg::SP));
    a.emit(lq(reg::S1, 0x30, reg::SP));
    a.emit(lq(reg::S2, 0x40, reg::SP));
    a.emit(lq(reg::S3, 0x50, reg::SP));
    a.emit(ld(reg::RA, 0x60, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 128));

    // hook_ally_ai_timer @ 0x00208CE4: bypasses attack-token timer during swapped ticks or AI_AGGRESSIVE (bit 1)
    a.label("hook_ally_ai_timer");
    a.emit(sh(reg::ZERO, 0x17C8, reg::S2));
    a.li(reg::T0, ally_state);
    a.emit(lw(reg::T0, 0x00, reg::T0));
    a.bne(reg::T0, reg::ZERO, "ally_timer_bypass");
    a.emit(NOP);
    a.emit(lw(reg::T0, 0x162C, reg::S2));
    a.emit(andi(reg::T0, reg::T0, 2));
    a.beq(reg::T0, reg::ZERO, "ally_timer_orig");
    a.emit(NOP);
    a.label("ally_timer_bypass");
    a.emit(sw(reg::ZERO, 0x764, reg::S2));
    a.emit(j(0x0020_8CEC));
    a.emit(sw(reg::ZERO, 0x768, reg::S2));
    a.label("ally_timer_orig");
    a.emit(j(0x0020_8CEC));
    a.emit(swc1(freg::F1, 0x768, reg::S2));

    // hook_ally_grab @ 0x00129718: safety net for secondary grab callers (declines & cancels grab-hold state on attacker)
    a.label("hook_ally_grab");
    a.beq(reg::A1, reg::ZERO, "ally_grab_chk_swap");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::A1, reg::T0, "ally_grab_chk_swap");
    a.emit(lw(reg::T0, 0x1624, reg::A1));
    a.bne(reg::T0, reg::ZERO, "ally_grab_cancel");
    a.emit(NOP);
    a.emit(lw(reg::T0, 0x162C, reg::A1));
    a.emit(andi(reg::T0, reg::T0, 4));
    a.bne(reg::T0, reg::ZERO, "ally_grab_cancel");
    a.emit(NOP);
    a.label("ally_grab_chk_swap");
    a.li(reg::T0, ally_state);
    a.emit(lw(reg::T0, 0x00, reg::T0));
    a.bne(reg::T0, reg::ZERO, "ally_grab_cancel");
    a.emit(NOP);
    a.emit(addiu(reg::SP, reg::SP, -64));
    a.emit(sltiu(reg::V0, reg::A2, 42));
    a.emit(j(0x0012_9720));
    a.emit(NOP);
    a.label("ally_grab_cancel");
    a.beq(reg::A1, reg::ZERO, "ally_grab_ret0");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::A1, reg::T0, "ally_grab_ret0");
    a.emit(sb(reg::ZERO, 0x2F4, reg::A1));
    a.emit(sb(reg::ZERO, 0x2F5, reg::A1));
    a.emit(sb(reg::ZERO, 0x2F6, reg::A1));
    a.emit(sb(reg::ZERO, 0x2F7, reg::A1));
    a.label("ally_grab_ret0");
    a.emit(JR_RA);
    a.emit(daddu(reg::V0, reg::ZERO, reg::ZERO));

    // hook_ally_hit_dmg @ 0x001FD108: ensures cEm-vs-cEm collisions (any subclass) apply valid reaction & damage without touching player attacks
    a.label("hook_ally_hit_dmg");
    a.emit(lh(reg::V1, 0x46, reg::S2));
    a.emit(addiu(reg::SP, reg::SP, -16));
    a.emit(sw(reg::T0, 0x00, reg::SP));
    a.emit(sw(reg::T1, 0x04, reg::SP));
    a.emit(sw(reg::T2, 0x08, reg::SP));
    a.emit(lw(reg::T0, 0x30, reg::S2));
    a.beq(reg::T0, reg::ZERO, "ally_hit_store");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::T0, reg::T1, "ally_hit_store");
    a.emit(lw(reg::T0, 0x30, reg::S0));
    a.beq(reg::T0, reg::ZERO, "ally_hit_store");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::T0, reg::T1, "ally_hit_store");
    // Both attacker and victim are cEm -> guarantee valid hitstun reaction & minimum damage
    a.emit(addiu(reg::T1, reg::V1, -28));
    a.emit(sltiu(reg::T2, reg::T1, 57));
    a.bne(reg::T2, reg::ZERO, "ally_hit_dmg_chk");
    a.emit(NOP);
    a.emit(addiu(reg::V1, reg::ZERO, 29));
    a.label("ally_hit_dmg_chk");
    a.emit(lw(reg::T1, 0x4C, reg::S2));
    a.bgtz(reg::T1, "ally_hit_store");
    a.emit(NOP);
    a.emit(addiu(reg::T1, reg::ZERO, 12));
    a.emit(sw(reg::T1, 0x4C, reg::S2));
    a.label("ally_hit_store");
    a.emit(lw(reg::T0, 0x00, reg::SP));
    a.emit(lw(reg::T1, 0x04, reg::SP));
    a.emit(lw(reg::T2, 0x08, reg::SP));
    a.emit(addiu(reg::SP, reg::SP, 16));
    a.emit(sh(reg::V1, 0x46, reg::S0));
    a.emit(j(0x001F_D110));
    a.emit(NOP);

    // hook_ally_nearer @ 0x002917F8: ignores crowd-blocking check during swapped ticks
    a.label("hook_ally_nearer");
    a.li(reg::T0, ally_state);
    a.emit(lw(reg::T0, 0x00, reg::T0));
    a.beq(reg::T0, reg::ZERO, "ally_nearer_orig");
    a.emit(NOP);
    a.emit(JR_RA);
    a.emit(daddu(reg::V0, reg::ZERO, reg::ZERO));
    a.label("ally_nearer_orig");
    a.emit(addiu(reg::SP, reg::SP, -112));
    a.emit(sq(reg::S0, 0x40, reg::SP));
    a.emit(j(0x0029_1800));
    a.emit(NOP);

    // hook_ally_aggro_slot @ 0x002DB770: skips player aggro-slot write during swapped ticks
    a.label("hook_ally_aggro_slot");
    a.li(reg::T0, ally_state);
    a.emit(lw(reg::T0, 0x00, reg::T0));
    a.beq(reg::T0, reg::ZERO, "ally_aggro_orig");
    a.emit(NOP);
    a.emit(JR_RA);
    a.emit(NOP);
    a.label("ally_aggro_orig");
    a.emit(addiu(reg::SP, reg::SP, -16));
    a.emit(lui(reg::A0, 0x0057));
    a.emit(j(0x002D_B778));
    a.emit(NOP);

    // hook_ally_atk_gate @ 0x00270DB0 (cEm_canGrabPlayer): returns 0 during swapped NPC combat or for ALLY/FFA/AI_NO_GRAB
    // Prevents enemies from entering grab-hold animations on thin air when fighting non-player targets.
    a.label("hook_ally_atk_gate");
    a.li(reg::T0, ally_state);
    a.emit(lw(reg::T1, 0x00, reg::T0));
    a.bne(reg::T1, reg::ZERO, "ally_atk_ret0");
    a.emit(NOP);
    a.beq(reg::A0, reg::ZERO, "ally_atk_orig");
    a.emit(NOP);
    emit_chk_cem(&mut a, reg::A0, reg::T1, "ally_atk_orig");
    a.emit(lw(reg::T1, 0x1624, reg::A0));
    a.bne(reg::T1, reg::ZERO, "ally_atk_ret0");
    a.emit(NOP);
    a.emit(lw(reg::T1, 0x162C, reg::A0));
    a.emit(andi(reg::T1, reg::T1, 4));
    a.bne(reg::T1, reg::ZERO, "ally_atk_ret0");
    a.emit(NOP);
    a.j_rel("ally_atk_orig");
    a.emit(NOP);
    a.label("ally_atk_ret0");
    a.emit(JR_RA);
    a.emit(daddu(reg::V0, reg::ZERO, reg::ZERO));
    a.label("ally_atk_orig");
    a.emit(addiu(reg::SP, reg::SP, -320));
    a.emit(sq(reg::S3, 0x100, reg::SP));
    a.emit(j(0x0027_0DB8));
    a.emit(NOP);

    // Helper: ally_prep_flags(a0=cEm*)
    a.label("ally_prep_flags");
    a.emit(lw(reg::T0, 0x16D0, reg::A0));
    a.emit(lui(reg::T1, 0x2000));
    a.emit(or_reg(reg::T0, reg::T0, reg::T1));
    a.li(reg::T1, 0xFF7F_7FFF);
    a.emit(and_reg(reg::T0, reg::T0, reg::T1));
    a.emit(sw(reg::T0, 0x16D0, reg::A0));
    a.emit(sb(reg::ZERO, 0x1868, reg::A0));
    a.emit(lw(reg::T0, 0x250, reg::A0));
    a.li(reg::T1, 0xFFDF_FFE9);
    a.emit(and_reg(reg::T0, reg::T0, reg::T1));
    a.emit(sw(reg::T0, 0x250, reg::A0));
    a.emit(lui(reg::T0, 0x3F80));
    a.emit(JR_RA);
    a.emit(sw(reg::T0, 0x24C, reg::A0));

    // Helper: ally_set_hitunits(a0=cEm*, a1=group) -> moves combat hitboxes (0x670..0x688) & hurtbox (0x698)
    // to collision bucket `group` (0/1/3) via cHitUnit_setGroup.
    // IMPORTANT: Never touch +0x690 — vanilla initializes +0x690 as Group 0 (0x00207CA0) for launched/wall-bounce
    // bowling collisions so a flying enemy knocks into other enemies without ever damaging Gene.
    a.label("ally_set_hitunits");
    a.emit(addiu(reg::SP, reg::SP, -64));
    a.emit(sq(reg::S0, 0x10, reg::SP));
    a.emit(sq(reg::S1, 0x20, reg::SP));
    a.emit(sq(reg::S2, 0x30, reg::SP));
    a.emit(sd(reg::RA, 0x00, reg::SP));
    a.emit(daddu(reg::S0, reg::A0, reg::ZERO));
    a.emit(daddu(reg::S2, reg::A1, reg::ZERO));
    a.emit(addiu(reg::S1, reg::ZERO, 0x670));
    a.label("ally_hu_loop");
    a.emit(addiu(reg::T0, reg::ZERO, 0x690));
    a.beq(reg::S1, reg::T0, "ally_hu_next");
    a.emit(NOP);
    a.emit(daddu(reg::T0, reg::S0, reg::S1));
    a.emit(lw(reg::A0, 0x00, reg::T0));
    a.beq(reg::A0, reg::ZERO, "ally_hu_next");
    a.emit(NOP);
    a.emit(lbu(reg::T1, 0x48, reg::A0));
    a.beq(reg::T1, reg::S2, "ally_hu_next");
    a.emit(NOP);
    a.emit(jal(0x001F_D988));
    a.emit(daddu(reg::A1, reg::S2, reg::ZERO));
    a.label("ally_hu_next");
    a.emit(addiu(reg::S1, reg::S1, 8));
    a.emit(slti(reg::T0, reg::S1, 0x6A0));
    a.bne(reg::T0, reg::ZERO, "ally_hu_loop");
    a.emit(NOP);
    a.emit(lq(reg::S0, 0x10, reg::SP));
    a.emit(lq(reg::S1, 0x20, reg::SP));
    a.emit(lq(reg::S2, 0x30, reg::SP));
    a.emit(ld(reg::RA, 0x00, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 64));

    // gs_draw_quad(f12=x, f13=y, f6=w, f7=h, a0=abgr) -> calls Draw_Poly_sc(verts, abgr)
    a.label("gs_draw_quad");
    a.emit(addiu(reg::SP, reg::SP, -80));
    a.emit(sw(reg::RA, 0x40, reg::SP));
    a.emit(fp_op(freg::F4, freg::F12, freg::F6, 0)); // x2 = x + w
    a.emit(fp_op(freg::F5, freg::F13, freg::F7, 0)); // y2 = y + h
    li_f32(&mut a, reg::T0, 65520.0);
    li_f32(&mut a, reg::T1, 1.0);
    for (v_idx, (fx, fy)) in [
        (freg::F12, freg::F13),
        (freg::F4, freg::F13),
        (freg::F12, freg::F5),
        (freg::F4, freg::F5),
    ]
    .into_iter()
    .enumerate()
    {
        let base = (v_idx as i16) * 16;
        a.emit(swc1(fx, base, reg::SP));
        a.emit(swc1(fy, base + 4, reg::SP));
        a.emit(sw(reg::T0, base + 8, reg::SP));
        a.emit(sw(reg::T1, base + 12, reg::SP));
    }
    a.emit(daddu(reg::A1, reg::A0, reg::ZERO));
    a.emit(jal(0x0015_F2B0)); // Draw_Poly_sc
    a.emit(daddu(reg::A0, reg::SP, reg::ZERO));
    a.emit(lw(reg::RA, 0x40, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 80));

    // ---- Helper: try_open_host(a0 = rel_path) -> v0 = fd (DJB2 manifest fast-filter) ----
    a.label("try_open_host");
    a.emit(addiu(reg::SP, reg::SP, -32));
    a.emit(sw(reg::RA, 0, reg::SP));
    a.li(reg::T0, addr::GHMODS_PATH_BUF);
    a.li_label(reg::T1, "str_prefix");
    a.label("cp_pref");
    a.emit(lbu(reg::T2, 0, reg::T1));
    a.beq(reg::T2, reg::ZERO, "cp_rel_init");
    a.emit(NOP);
    a.emit(sb(reg::T2, 0, reg::T0));
    a.emit(addiu(reg::T0, reg::T0, 1));
    a.beq(reg::ZERO, reg::ZERO, "cp_pref");
    a.emit(addiu(reg::T1, reg::T1, 1));

    a.label("cp_rel_init");
    a.emit(addiu(reg::T4, reg::ZERO, 5381)); // DJB2 seed
    a.label("cp_rel");
    a.emit(lbu(reg::T2, 0, reg::A0));
    a.beq(reg::T2, reg::ZERO, "cp_done");
    a.emit(addiu(reg::T3, reg::ZERO, b'\\' as i16));
    a.bne(reg::T2, reg::T3, "cp_store");
    a.emit(NOP);
    a.emit(addiu(reg::T2, reg::ZERO, b'/' as i16));
    a.label("cp_store");
    a.emit(sb(reg::T2, 0, reg::T0));
    a.emit(addiu(reg::T0, reg::T0, 1));
    a.emit(addiu(reg::T5, reg::T2, -(b'A' as i16)));
    a.emit(addiu(reg::T3, reg::ZERO, 26));
    a.emit(sltu(reg::T3, reg::T5, reg::T3));
    a.beq(reg::T3, reg::ZERO, "hash_step");
    a.emit(daddu(reg::T5, reg::T2, reg::ZERO));
    a.emit(addiu(reg::T5, reg::T2, 32));
    a.label("hash_step");
    a.emit(sll(reg::T3, reg::T4, 5));
    a.emit(addu(reg::T4, reg::T4, reg::T3));
    a.emit(addu(reg::T4, reg::T4, reg::T5));
    a.beq(reg::ZERO, reg::ZERO, "cp_rel");
    a.emit(addiu(reg::A0, reg::A0, 1));

    a.label("cp_done");
    a.emit(sb(reg::ZERO, 0, reg::T0));
    a.li(reg::T0, addr::GHMODS_MANIFEST);
    a.emit(lw(reg::T1, 0, reg::T0));
    a.beq(reg::T1, reg::ZERO, "fast_miss");
    a.emit(addiu(reg::T0, reg::T0, 4));
    a.label("mf_loop");
    a.emit(lw(reg::T2, 0, reg::T0));
    a.beq(reg::T2, reg::T4, "do_open");
    a.emit(addiu(reg::T1, reg::T1, -1));
    a.bne(reg::T1, reg::ZERO, "mf_loop");
    a.emit(addiu(reg::T0, reg::T0, 4));

    a.label("fast_miss");
    a.emit(addiu(reg::V0, reg::ZERO, -1));
    a.beq(reg::ZERO, reg::ZERO, "open_miss");
    a.emit(NOP);

    a.label("do_open");
    a.li(reg::A0, addr::GHMODS_PATH_BUF);
    a.emit(jal(addr::SCE_OPEN));
    a.emit(addiu(reg::A1, reg::ZERO, 1));
    a.bltz(reg::V0, "open_miss");
    a.emit(NOP);
    a.li(reg::T0, addr::GHMODS_SHARED);
    a.emit(lw(reg::T1, 0x10, reg::T0));
    a.emit(addiu(reg::T1, reg::T1, 1));
    a.emit(sw(reg::T1, 0x10, reg::T0));
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 32));

    a.label("open_miss");
    a.li(reg::T0, addr::GHMODS_SHARED);
    a.emit(lw(reg::T1, 0x14, reg::T0));
    a.emit(addiu(reg::T1, reg::T1, 1));
    a.emit(sw(reg::T1, 0x14, reg::T0));
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 32));

    // ---- hook_file_exist ----
    a.label("hook_file_exist");
    a.emit(addiu(reg::SP, reg::SP, -32));
    a.emit(sw(reg::RA, 0, reg::SP));
    a.emit(sw(reg::A0, 4, reg::SP));
    a.emit(sw(reg::A1, 8, reg::SP));
    a.jal_label("try_open_host");
    a.emit(daddu(reg::A0, reg::A1, reg::ZERO));
    a.bltz(reg::V0, "fe_miss");
    a.emit(NOP);
    a.emit(jal(addr::SCE_CLOSE));
    a.emit(daddu(reg::A0, reg::V0, reg::ZERO));
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(addiu(reg::SP, reg::SP, 32));
    a.emit(JR_RA);
    a.emit(addiu(reg::V0, reg::ZERO, 1));
    a.label("fe_miss");
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(lw(reg::A0, 4, reg::SP));
    a.emit(lw(reg::A1, 8, reg::SP));
    a.emit(addiu(reg::SP, reg::SP, 32));
    a.emit(addiu(reg::SP, reg::SP, -16));
    a.emit(j(addr::CDVD_FILE_EXIST + 8));
    a.emit(lui(reg::A0, 0x0058));

    // ---- hook_read_to_buf ----
    a.label("hook_read_to_buf");
    a.emit(addiu(reg::SP, reg::SP, -64));
    a.emit(sw(reg::RA, 0, reg::SP));
    a.emit(sw(reg::S0, 4, reg::SP));
    a.emit(sw(reg::S1, 8, reg::SP));
    a.emit(sw(reg::S2, 12, reg::SP));
    a.emit(sw(reg::A0, 16, reg::SP));
    a.emit(sw(reg::A1, 20, reg::SP));
    a.emit(sw(reg::A2, 24, reg::SP));
    a.emit(sw(reg::A3, 28, reg::SP));
    a.emit(sw(reg::T0, 32, reg::SP));
    a.emit(sw(reg::T1, 36, reg::SP));
    a.emit(sw(reg::T2, 40, reg::SP));
    a.emit(sw(reg::T3, 44, reg::SP));

    a.jal_label("try_open_host");
    a.emit(daddu(reg::A0, reg::A1, reg::ZERO));
    a.bltz(reg::V0, "rtb_miss");
    a.emit(daddu(reg::S0, reg::V0, reg::ZERO));

    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::A1, reg::ZERO, reg::ZERO));
    a.emit(jal(addr::SCE_LSEEK));
    a.emit(addiu(reg::A2, reg::ZERO, 2));
    a.emit(daddu(reg::S1, reg::V0, reg::ZERO));
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(daddu(reg::A1, reg::ZERO, reg::ZERO));
    a.emit(jal(addr::SCE_LSEEK));
    a.emit(daddu(reg::A2, reg::ZERO, reg::ZERO));

    a.emit(lw(reg::T0, 24, reg::SP));
    a.emit(sltu(reg::T1, reg::T0, reg::S1));
    a.beq(reg::T1, reg::ZERO, "rtb_read");
    a.emit(NOP);
    a.emit(daddu(reg::S1, reg::T0, reg::ZERO));
    a.label("rtb_read");
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(lw(reg::A1, 28, reg::SP));
    a.emit(jal(addr::SCE_READ));
    a.emit(daddu(reg::A2, reg::S1, reg::ZERO));
    a.emit(jal(addr::SCE_CLOSE));
    a.emit(daddu(reg::A0, reg::S0, reg::ZERO));
    a.emit(jal(addr::FLUSH_CACHE));
    a.emit(daddu(reg::A0, reg::ZERO, reg::ZERO));

    a.emit(lw(reg::V0, 32, reg::SP));
    a.bne(reg::V0, reg::ZERO, "rtb_ret");
    a.emit(NOP);
    a.emit(addiu(reg::V0, reg::ZERO, 1));
    a.label("rtb_ret");
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(lw(reg::S0, 4, reg::SP));
    a.emit(lw(reg::S1, 8, reg::SP));
    a.emit(lw(reg::S2, 12, reg::SP));
    a.emit(JR_RA);
    a.emit(addiu(reg::SP, reg::SP, 64));

    a.label("rtb_miss");
    a.emit(lw(reg::RA, 0, reg::SP));
    a.emit(lw(reg::S0, 4, reg::SP));
    a.emit(lw(reg::S1, 8, reg::SP));
    a.emit(lw(reg::S2, 12, reg::SP));
    a.emit(lw(reg::A0, 16, reg::SP));
    a.emit(lw(reg::A1, 20, reg::SP));
    a.emit(lw(reg::A2, 24, reg::SP));
    a.emit(lw(reg::A3, 28, reg::SP));
    a.emit(lw(reg::T0, 32, reg::SP));
    a.emit(lw(reg::T1, 36, reg::SP));
    a.emit(lw(reg::T2, 40, reg::SP));
    a.emit(lw(reg::T3, 44, reg::SP));
    a.emit(addiu(reg::SP, reg::SP, 64));
    a.emit(addiu(reg::SP, reg::SP, -144));
    a.emit(j(addr::CDVD_READ_TO_BUF + 8));
    a.emit(0x7FB1_0070);

    emit_read_alloc_variant(&mut a, "hook_read_alloc", "ra_miss", "ra_oom", "ra_ret", addr::CDVD_READ_ALLOC);
    emit_read_alloc_variant(&mut a, "hook_read_alloc_sz", "ras_miss", "ras_oom", "ras_ret", addr::CDVD_READ_ALLOC_SZ);

    let (bytes, _) = a.finish();
    bytes
}

/// Inserts the 25-instruction bootstrap loader at `0x003BBF1C` + `"host0:ghmods_core.bin"` at `0x00460BA0`
/// and hooks startup `0x002BE1AC` (`jal cDvd_init` -> `jal BOOT_CAVE_VA`).
pub fn patch_boot_elf_for_hostfs(elf: &mut [u8]) -> Result<(), String> {
    let mut b = Asm::new(addr::BOOT_CAVE_VA);
    b.emit(addiu(reg::SP, reg::SP, -32));
    b.emit(sw(reg::RA, 0, reg::SP));
    b.emit(sw(reg::A0, 8, reg::SP));
    b.emit(lui(reg::A0, (addr::BOOT_PATH_VA >> 16) as u16));
    b.emit(addiu(reg::A0, reg::A0, (addr::BOOT_PATH_VA & 0xFFFF) as i16));
    b.emit(jal(addr::SCE_OPEN));
    b.emit(addiu(reg::A1, reg::ZERO, 1));
    b.bltz(reg::V0, "boot_done");
    b.emit(sw(reg::V0, 4, reg::SP));
    b.emit(daddu(reg::A0, reg::V0, reg::ZERO));
    b.emit(lui(reg::A1, (addr::GHMODS_CORE_BASE >> 16) as u16));
    b.emit(jal(addr::SCE_READ));
    b.emit(lui(reg::A2, 0x0008));
    b.emit(jal(addr::SCE_CLOSE));
    b.emit(lw(reg::A0, 4, reg::SP));
    b.emit(jal(addr::FLUSH_CACHE));
    b.emit(daddu(reg::A0, reg::ZERO, reg::ZERO));
    b.emit(jal(addr::FLUSH_CACHE));
    b.emit(addiu(reg::A0, reg::ZERO, 2));
    b.emit(jal(addr::GHMODS_CORE_BASE));
    b.emit(NOP);
    b.label("boot_done");
    b.emit(lw(reg::RA, 0, reg::SP));
    b.emit(lw(reg::A0, 8, reg::SP));
    b.emit(j(addr::CDVD_INIT));
    b.emit(addiu(reg::SP, reg::SP, 32));

    let (stub, _) = b.finish();
    if stub.len() > 100 {
        return Err(format!("bootstrap stub {}B exceeds 100B gap at 0x003BBF1C", stub.len()));
    }
    patch_elf_bytes(elf, addr::BOOT_CAVE_VA, &stub)?;
    patch_elf_bytes(elf, addr::BOOT_PATH_VA, b"host0:ghmods_core.bin\0")?;
    patch_elf_u32(elf, addr::BOOT_HOOK_SITE, jal(addr::BOOT_CAVE_VA))?;
    Ok(())
}

/// Unlocks 128 skill slots (`setSkill`/`getSkill` cap 114->128) and relocates all 4 Roulette table xrefs
/// from `0x0042AD58` to `GHMODS_TABLES_BASE` (`0x02100000` in 128 MB EE RAM).
pub fn patch_elf_dynamic_tables(elf: &mut [u8]) -> Result<(), String> {
    patch_elf_u32(elf, 0x001F_AF38, 0x28A2_0080)?; // setSkill: slti v0, a1, 128
    patch_elf_u32(elf, 0x001F_AF68, 0x28A2_0080)?; // getSkill: slti v0, a1, 128
    let hi = (addr::GHMODS_TABLES_BASE >> 16) as u16;
    for (lui_va, add_va, r) in [
        (0x0016_8C94, 0x0016_8C9C, reg::V0),
        (0x0016_A038, 0x0016_A044, reg::V0),
        (0x0016_A174, 0x0016_A17C, reg::A0),
        (0x0016_B778, 0x0016_B784, reg::A1),
    ] {
        patch_elf_u32(elf, lui_va, lui(r, hi))?;
        patch_elf_u32(elf, add_va, addiu(r, r, 0))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iso_mini::build_boot_iso_mini;

    #[test]
    fn poc_core_and_iso_sanity() {
        let core = build_ghmods_core_bin();
        assert!(!core.is_empty() && core.len() < 8192 && core.len() % 4 == 0);

        let rt = build_runtime_bin(RUNTIME_FLAG_INF_HEALTH | RUNTIME_FLAG_INF_ROULETTE, 3, &[(4, 0x0056_86F0, 99999)]);
        assert_eq!(rt.len(), 28);
        assert_eq!(u32::from_le_bytes(rt[0..4].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(rt[4..8].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(rt[8..12].try_into().unwrap()), 1);

        let mut elf = vec![0u8; 0x362000];
        patch_boot_elf_for_hostfs(&mut elf).expect("patch_boot_elf_for_hostfs");
        assert_eq!(elf.len(), 0x362000);

        let hook_off = (addr::BOOT_HOOK_SITE - 0x0010_0000 + 0x1000) as usize;
        let hook_word = u32::from_le_bytes(elf[hook_off..hook_off + 4].try_into().unwrap());
        assert_eq!(hook_word, jal(addr::BOOT_CAVE_VA));

        let path_off = (addr::BOOT_PATH_VA - 0x0010_0000 + 0x1000) as usize;
        assert_eq!(&elf[path_off..path_off + 22], b"host0:ghmods_core.bin\0");

        let iso = build_boot_iso_mini(b"BOOT2 = cdrom0:\\SLUS_215.03;1\r\n", b"FAKEELF");
        assert_eq!(&iso[16 * 2048 + 1..16 * 2048 + 6], b"CD001");
        assert_eq!(&iso[17 * 2048 + 1..17 * 2048 + 6], b"CD001");
    }
}
