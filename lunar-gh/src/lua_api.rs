//! Host Lua 5.4 Runtime & Declarative `GHMODS.*` Modding API (backed by batched PINE IPC + MIPS core).
//! Modders author readable Lua (`mods/<mod>/main.lua`) with zero Rust/hex/ISO work.

use crate::mods::{
    load_mod_manifest, normalize_key, parse_json, parse_patches_toml, resolve_load_order, JsonVal,
    ModManifest, Registry,
};
use crate::pine::{PineBatch, PineClient, DEFAULT_PINE_PORT};
use mlua::{Function, Lua, Table, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

// ---- Verified SLUS-21503 EE RAM Addresses ----
pub mod ee {
    pub const GAME_WORK: u32 = 0x0074_74A0;
    pub const PAD_HELD: u32 = GAME_WORK + 0x00;
    pub const PAD_PREV: u32 = GAME_WORK + 0x04;
    pub const PAD_PRESSED: u32 = GAME_WORK + 0x08;
    pub const PAD_RELEASED: u32 = GAME_WORK + 0x0C;
    pub const FRAME_COUNT: u32 = GAME_WORK + 0x210;
    pub const VBLANK_DIV: u32 = GAME_WORK + 0x569; // 1 = 60fps, 2 = 30fps
    pub const DBG_FLAGS0: u32 = GAME_WORK + 0x58C;
    pub const DBG_FLAGS1: u32 = GAME_WORK + 0x590;
    pub const DBG_FLAGS2: u32 = GAME_WORK + 0x594;
    pub const DBG_FLAGS3: u32 = GAME_WORK + 0x598;
    pub const ROOM_ID: u32 = GAME_WORK + 0x5B0;
    pub const STP_FLAGS: u32 = GAME_WORK + 0x5D8;
    pub const DSP_FLAGS: u32 = GAME_WORK + 0x5E0;
    pub const STA_FLAGS: u32 = GAME_WORK + 0x5E4;
    pub const PLAYER_PTR: u32 = GAME_WORK + 0x5F4; // 0x00747A94

    pub const CORE_SAVE_PTR: u32 = 0x0056_9B70;
    pub const SUBSCR_PTR: u32 = 0x003B_D930;     // Sub-screen controller (+0x48 kind, +0x50 open)
    pub const HEAT_SYS: u32 = 0x005C_B000;       // +0x00 max(120), +0x04 tension
    pub const EM_LIST_HEAD: u32 = 0x0058_69F0;   // doubly-linked cEmManage slots

    // GHMODS Shared Memory (0x02010000)
    pub const GHMODS_SHARED: u32 = 0x0201_0000;
    pub const SHM_MAGIC: u32 = GHMODS_SHARED + 0x00;      // "GHMD"
    pub const SHM_FRAMES: u32 = GHMODS_SHARED + 0x08;
    pub const SHM_OVERLAY_CNT: u32 = GHMODS_SHARED + 0x0C;
    pub const SHM_RING: u32 = GHMODS_SHARED + 0x20;       // 64 x 16B snDll ring
    pub const SHM_CAMERA_PTR: u32 = GHMODS_SHARED + 0x0420;
    pub const SHM_ANIM_SPEED: u32 = GHMODS_SHARED + 0x0430; // f32 (0/1 = normal)
    pub const SHM_LIVE_FLAGS: u32 = GHMODS_SHARED + 0x0434; // bit0=noclip, bit1=zerog
    pub const SHM_NATIVE_UI_FLAGS: u32 = GHMODS_SHARED + 0x0438; // bit0=Dizzy3D, bit1=Status3D, bit2=GS2D
    pub const GHMODS_CMD: u32 = 0x0201_8000;
    pub const GHMODS_SNAPSHOT: u32 = 0x0201_A000; // "GHSP", count, cEm* ptrs[32]
    pub const GHMODS_GS_UI: u32 = 0x0202_0000;    // Ally state at +0x1F00
    pub const GHMODS_UI_BUF: u32 = 0x0202_4000;   // 64 GS UI cmds (+0x0000), strings (+0x1100), 48 em bars (+0x2200)
    pub const GHMODS_TABLES: u32 = 0x0210_0000;

    // Hook sites for runtime code toggle
    pub const WALL_COLL_1: u32 = 0x0010_94B8;     // orig: 0x0C04CB68
    pub const WALL_COLL_2: u32 = 0x0010_2294;     // orig: 0x0C04CB68
    pub const PUMMEL_ANYWHERE: u32 = 0x0011_6D44; // orig: 0x45000006, patch: 0x10000006
    pub const USE_GOD_ITEM: u32 = 0x001F_AC00;    // orig: 0x3C020074, 0x3C050008
}

const EMBEDDED_SYMBOLS_CSV: &str = include_str!("../../specs/gh_symbols.csv");

#[derive(Debug, Clone)]
pub struct SymEntry {
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub size: u32,
}

fn parse_symbols(specs_dir: &Path) -> (HashMap<String, SymEntry>, Vec<SymEntry>) {
    let csv_txt = fs::read_to_string(specs_dir.join("gh_symbols.csv"))
        .unwrap_or_else(|_| EMBEDDED_SYMBOLS_CSV.to_string());
    let mut map = HashMap::with_capacity(11_000);
    let mut list = Vec::with_capacity(11_000);
    for (i, line) in csv_txt.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || (i == 0 && line.starts_with("Name,")) {
            continue;
        }
        let mut it = line.split(',');
        let Some(name) = it.next() else { continue };
        let Some(start_s) = it.next() else { continue };
        let Some(end_s) = it.next() else { continue };
        let Some(size_s) = it.next() else { continue };
        let parse_hex = |s: &str| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
        if let (Some(start), Some(end), Ok(size)) = (parse_hex(start_s), parse_hex(end_s), size_s.trim().parse::<u32>()) {
            let e = SymEntry { name: name.to_string(), start, end, size };
            map.insert(e.name.clone(), e.clone());
            list.push(e);
        }
    }
    (map, list)
}

#[derive(Debug, Clone)]
struct GsUiCmd {
    kind: u8, // 1=Rect, 2=Bar, 3=Text
    align: u8,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fg_abgr: u32,
    bg_abgr: u32,
    ratio: f32,
    text: String,
    text_x: f32,
    text_y: f32,
    text_col: u32,
    text_sx: f32,
    text_sy: f32,
}

#[derive(Debug, Clone)]
struct EmBarCmd {
    enemy_ptr: u32,
    ratio: f32,
    bgr24: u32,
    offset_y: f32,
    scale_y: f32,
}

#[derive(Debug, Clone)]
pub struct PowerupDef {
    pub id: String,
    pub mod_id: String,
    pub name: String,
    pub description: String,
    pub active: bool,
    pub stat_hp: i32,
    pub stat_speed: f32,
    pub god_free: bool,
    pub zero_gravity: bool,
    pub no_clip: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TelemetrySnapshot {
    pub connected: bool,
    pub ghmods_active: bool,
    pub room_id: u16,
    pub frame_count: u32,
    pub paused: bool,
    pub in_menu: bool,
    pub menu_kind: i32,
    pub player_ptr: u32,
    pub player_hp: i16,
    pub player_max_hp: i16,
    pub tension: f32,
    pub gold: u32,
    pub orbs: u8,
    pub max_orbs: u8,
    pub enemy_count: usize,
    pub cam_mtx: [f32; 16],
    pub cam_valid: bool,
    pub toasts: Vec<(String, f64)>,
    pub logs: Vec<(u64, String)>,
    pub log_seq: u64,
    pub powerups: Vec<PowerupDef>,
}

const FACTION_ALLY: u32 = 0x414C_4C59; // "ALLY"
const FACTION_FFA: u32 = 0x4646_4121;  // "FFA!"

fn faction_name(tag: u32) -> &'static str {
    match tag {
        FACTION_ALLY => "player",
        FACTION_FFA => "ffa",
        _ => "enemy",
    }
}

fn parse_faction_tag(name: &str) -> u32 {
    match name.trim().to_ascii_lowercase().as_str() {
        "player" | "ally" => FACTION_ALLY,
        "ffa" | "berserk" | "chaos" => FACTION_FFA,
        _ => 0,
    }
}

fn set_live_flag_bit(st: &mut SharedState, bit: u32, on: bool) {
    let next = if on { st.mem.live_flags | bit } else { st.mem.live_flags & !bit };
    st.mem.live_flags = next;
    st.mem.pending_writes.push(WriteOp::U32(ee::SHM_LIVE_FLAGS, next));
}

fn build_enemy_table(lua: &Lua, e: &CachedEnemy, pl_pos: [f32; 3]) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let dx = e.pos[0] - pl_pos[0];
    let dy = e.pos[1] - pl_pos[1];
    let dz = e.pos[2] - pl_pos[2];
    let hp_ratio = if e.max_hp > 0 { (e.hp as f32 / e.max_hp as f32).clamp(0.0, 1.0) } else { 0.0 };
    t.set("ptr", e.ptr)?;
    t.set("kind", e.kind)?;
    t.set("obj_id", e.obj_id)?;
    t.set("hp", e.hp)?;
    t.set("max_hp", e.max_hp)?;
    t.set("hp_ratio", hp_ratio)?;
    t.set("dizzy", e.dizzy)?;
    t.set("dizzy_max", 200u32)?;
    t.set("dizzy_timer", e.dizzy_timer)?;
    t.set("is_dizzy", e.dizzy_timer > 0.0 || e.dizzy_flag == 1)?;
    t.set("is_demon_host", e.is_demon_host)?;
    t.set("is_ally", e.is_ally)?;
    t.set("is_ffa", e.faction == FACTION_FFA)?;
    t.set("faction", faction_name(e.faction))?;
    t.set("ai_target", e.ai_target)?;
    t.set("ai_flags", e.ai_flags)?;
    t.set("act", e.act)?;
    t.set("sub_act", e.sub_act)?;
    t.set("pos_ptr", e.pos_ptr)?;
    t.set("x", e.pos[0])?;
    t.set("y", e.pos[1])?;
    t.set("z", e.pos[2])?;
    t.set("rot_y", e.rot_y)?;
    t.set("distance", (dx * dx + dy * dy + dz * dz).sqrt())?;
    Ok(t)
}

#[derive(Debug, Clone, Default)]
struct CachedEnemy {
    ptr: u32,
    kind: u16,
    obj_id: u32,
    hp: i16,
    max_hp: i16,
    dizzy: u32,
    dizzy_timer: f32,
    dizzy_flag: u8,
    act: u8,
    sub_act: u8,
    is_demon_host: bool,
    is_ally: bool,
    faction: u32,
    ai_target: u32,
    ai_flags: u32,
    pos_ptr: u32,
    pos: [f32; 3],
    rot_y: f32,
}

#[derive(Default)]
struct FrameMemState {
    pad_held: u32,
    pad_prev: u32,
    pad_pressed: u32,
    pad_released: u32,
    frame_count: u32,
    prev_frame_count: u32,
    has_synced_frame: bool,
    room_id: u16,
    prev_room_id: u16,
    subscr_open: bool,
    menu_kind: i32,
    player_ptr: u32,
    player_pos_ptr: u32,
    player_hp: i16,
    player_max_hp: i16,
    player_pos: [f32; 3],
    player_rot_y: f32,
    player_anim_speed: f32,
    save_ptr: u32,
    gold: u32,
    difficulty: u32,
    orbs_filled: u8,
    max_orbs: u8,
    vital_upgrades: u8,
    tension_upgrades: u8,
    prev_player_hp: i16,
    player_act: u8,
    player_sub_act: u8,
    prev_player_act: u8,
    prev_player_sub_act: u8,
    tension: f32,
    prev_tension: f32,
    max_tension: f32,
    stp_flags: u32,
    dsp_flags: u32,
    sta_flags: u32,
    dbg_flags: [u32; 4],
    ghmods_active: bool,
    overlay_cnt: u32,
    prev_overlay_cnt: u32,
    camera_ptr: u32,
    cam_mtx: [f32; 16],
    cam_valid: bool,
    one_hit_dizzy: bool,
    enemies: Vec<CachedEnemy>,
    prev_enemy_ptrs: HashSet<u32>,
    prev_enemy_hp: HashMap<u32, i16>,
    prev_enemies_map: HashMap<u32, CachedEnemy>,
    pending_writes: Vec<WriteOp>,
    patched_words: HashMap<u32, u32>,
    need_flush_cache: bool,
    prev_powerup_noclip: bool,
    prev_powerup_speed: bool,
    live_flags: u32,
    regen_accum: f32,
    cave_cursor: u32,
}

#[derive(Clone, Debug)]
enum WriteOp {
    U8(u32, u8),
    U16(u32, u16),
    U32(u32, u32),
    Bytes(u32, Vec<u8>),
}

#[derive(Clone, Debug)]
struct ToastItem {
    msg: String,
    rem: f64,
    x: Option<f32>,
    y: Option<f32>,
    w: Option<f32>,
    h: Option<f32>,
    pad_x: f32,
    pad_y: f32,
    text_dx: f32,
    text_dy: Option<f32>,
    col: u32,
    bg: u32,
    border: u32,
    sx: f32,
    sy: f32,
    align: u8,
    no_box: bool,
}

impl ToastItem {
    fn standard(msg: String, rem: f64) -> Self {
        Self {
            msg,
            rem,
            x: None,
            y: None,
            w: None,
            h: None,
            pad_x: 14.0,
            pad_y: 4.0,
            text_dx: 0.0,
            text_dy: None,
            col: 0xF5F7_FCFF,
            bg: 0x080C_17DC,
            border: 0xE8C4_68DD,
            sx: 0.48,
            sy: 0.48,
            align: 1,
            no_box: false,
        }
    }
    fn error(msg: String) -> Self {
        Self {
            msg,
            rem: 5.0,
            x: Some(16.0),
            y: None,
            w: None,
            h: None,
            pad_x: 10.0,
            pad_y: 3.0,
            text_dx: 0.0,
            text_dy: None,
            col: 0xFF40_58FF,
            bg: 0,
            border: 0,
            sx: 0.38,
            sy: 0.38,
            align: 0,
            no_box: true,
        }
    }
}

struct SharedState {
    pine: PineClient,
    mem: FrameMemState,
    draws: Vec<GsUiCmd>,
    em_bars: Vec<EmBarCmd>,
    toasts: Vec<ToastItem>,
    logs: Vec<(u64, String)>,
    log_seq: u64,
    powerups: BTreeMap<String, PowerupDef>,
    specs_tech: BTreeMap<String, u32>,
    specs_roulette: BTreeMap<String, u32>,
    symbols: HashMap<String, SymEntry>,
    symbol_list: Vec<SymEntry>,
    mods_dir: PathBuf,
    current_mod_id: String,
    current_mod_dir: PathBuf,
    active_script_mods: HashSet<String>,
}

pub struct LuaRuntime {
    lua: Lua,
    shared: Arc<Mutex<SharedState>>,
    loaded_mods: Vec<ModManifest>,
    mods_last_sig: u64,
    watch_tick: u32,
    last_tick: Instant,
    last_game_tick: Instant,
    err_cooldown: HashMap<String, u32>,
}

fn scan_mods_sig(mods_dir: &Path) -> u64 {
    let mut sig = 0u64;
    let Ok(entries) = fs::read_dir(mods_dir) else { return 0; };
    for ent in entries.flatten() {
        let p = ent.path();
        if !p.is_dir() { continue; }
        let Ok(sub) = fs::read_dir(&p) else { continue; };
        for f in sub.flatten() {
            let fp = f.path();
            let ext = fp.extension().and_then(|e| e.to_str()).unwrap_or("");
            if matches!(ext, "lua" | "json" | "toml") {
                if let Ok(md) = fs::metadata(&fp) {
                    if let Ok(mt) = md.modified() {
                        if let Ok(dur) = mt.duration_since(std::time::UNIX_EPOCH) {
                            sig = sig.wrapping_mul(31).wrapping_add(dur.as_secs()).wrapping_add(dur.subsec_nanos() as u64).wrapping_add(md.len());
                        }
                    }
                }
            }
        }
    }
    sig
}

fn parse_u32_hex(s: &str) -> Option<u32> {
    let t = s.trim().trim_matches('"').trim_matches('\'');
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u32::from_str_radix(h, 16).ok()
    } else {
        t.parse::<u32>().ok()
    }
}

fn valid_ptr(p: u32) -> bool {
    (0x0010_0000..0x07FF_E000).contains(&p)
}

fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn rd_i16(b: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([b[off], b[off + 1]])
}
fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn rd_f32(b: &[u8], off: usize) -> f32 {
    f32::from_bits(rd_u32(b, off))
}

fn btn_mask(name: &str) -> u32 {
    match name.trim().to_ascii_uppercase().as_str() {
        "L2" => 0x0001,
        "R2" => 0x0002,
        "L1" => 0x0004,
        "R1" => 0x0008,
        "TRIANGLE" | "Y" => 0x0010,
        "CIRCLE" | "B" => 0x0020,
        "CROSS" | "X" | "A" => 0x0040,
        "SQUARE" => 0x0080,
        "SELECT" => 0x0100,
        "L3" => 0x0200,
        "R3" => 0x0400,
        "START" => 0x0800,
        "DPAD_UP" | "UP" => 0x1000,
        "DPAD_RIGHT" | "RIGHT" => 0x2000,
        "DPAD_DOWN" | "DOWN" => 0x4000,
        "DPAD_LEFT" | "LEFT" => 0x8000,
        _ => 0,
    }
}

pub fn project_world(m: &[f32; 16], wx: f32, wy: f32, wz: f32, screen_w: f32, screen_h: f32) -> Option<(f32, f32)> {
    // God Hand Vu0 column-major/row-major viewScreen*view matrix (matches camera.cpp clip projection)
    let cx = m[0] * wx + m[4] * wy + m[8] * wz + m[12];
    let cy = m[1] * wx + m[5] * wy + m[9] * wz + m[13];
    let cw = m[3] * wx + m[7] * wy + m[11] * wz + m[15];
    if cw <= 0.1 {
        return None;
    }
    let ndc_x = cx / cw;
    let ndc_y = cy / cw;
    if ndc_x.abs() > 1.5 || ndc_y.abs() > 1.5 {
        return None;
    }
    let sx = (ndc_x * 0.5 + 0.5) * screen_w;
    let sy = (0.5 - ndc_y * 0.5) * screen_h;
    Some((sx, sy))
}

fn parse_color_arg(v: Value) -> u32 {
    match v {
        Value::Integer(n) => n as u32,
        Value::Number(n) => n as u32,
        Value::String(s) => {
            let txt = s.to_str().map(|x| x.to_string()).unwrap_or_default();
            let hex = txt.trim_start_matches('#').trim_start_matches("0x");
            if let Ok(v) = u32::from_str_radix(hex, 16) {
                if hex.len() <= 6 { (v << 8) | 0xFF } else { v }
            } else {
                0xFFFFFFFF
            }
        }
        _ => 0xFFFFFFFF,
    }
}

fn rgba_to_gs_abgr(c: u32) -> u32 {
    let r = (c >> 24) & 0xFF;
    let g = (c >> 16) & 0xFF;
    let b = (c >> 8) & 0xFF;
    let a = ((c & 0xFF) + 1) >> 1; // PS2 GS alpha 0x00..0x80
    (a << 24) | (b << 16) | (g << 8) | r
}

fn encode_gh_text(text: &str, gs_abgr: u32) -> [u8; 64] {
    let mut buf = [0u8; 64];
    let mut seq = Vec::with_capacity(32);
    seq.push(0xB203u16); // cMessDrawFont inline color opcode
    seq.push(((gs_abgr >> 16) & 0xFFFF) as u16);
    seq.push((gs_abgr & 0xFFFF) as u16);
    for ch in text.chars().take(26) {
        let code = match ch {
            'A'..='Z' => 0x0040 + (ch as u16 - b'A' as u16),
            'a'..='z' => 0x005A + (ch as u16 - b'a' as u16),
            '0'..='9' => 0x0036 + (ch as u16 - b'0' as u16),
            ':' => 0x0031,
            '-' => 0x001F,
            '+' => 0x000E,
            '/' => 0x002D,
            '=' => 0x0020,
            _ => 0x0010,
        };
        seq.push(code);
    }
    seq.push(0x8001u16); // string end
    for (i, &w) in seq.iter().take(32).enumerate() {
        let b = w.to_le_bytes();
        buf[i * 2] = b[0];
        buf[i * 2 + 1] = b[1];
    }
    buf
}

impl LuaRuntime {
    pub fn new(mods_dir: &Path, specs_dir: &Path, out_dir: &Path) -> Result<Self, String> {
        let lua = Lua::new();
        let reg = Registry::load_or_seed(&out_dir.join("registry.json"), specs_dir)?;
        let (symbols, symbol_list) = parse_symbols(specs_dir);
        let shared = Arc::new(Mutex::new(SharedState {
            pine: PineClient::new(DEFAULT_PINE_PORT),
            mem: FrameMemState::default(),
            draws: Vec::new(),
            em_bars: Vec::new(),
            toasts: Vec::new(),
            logs: Vec::new(),
            log_seq: 0,
            powerups: BTreeMap::new(),
            specs_tech: reg.techniques,
            specs_roulette: reg.roulettes,
            symbols,
            symbol_list,
            mods_dir: mods_dir.to_path_buf(),
            current_mod_id: String::new(),
            current_mod_dir: PathBuf::new(),
            active_script_mods: HashSet::new(),
        }));

        let mut rt = Self {
            lua,
            shared,
            loaded_mods: Vec::new(),
            mods_last_sig: scan_mods_sig(mods_dir),
            watch_tick: 0,
            last_tick: Instant::now(),
            last_game_tick: Instant::now(),
            err_cooldown: HashMap::new(),
        };
        rt.install_api()?;
        rt.reload_mods(mods_dir)?;
        Ok(rt)
    }

    pub fn reload_mods(&mut self, mods_dir: &Path) -> Result<Vec<String>, String> {
        // Restore any patched words & reset registries before reloading
        {
            let mut st = self.shared.lock().unwrap();
            let restores: Vec<(u32, u32)> = st.mem.patched_words.drain().collect();
            if !restores.is_empty() {
                st.mem.need_flush_cache = true;
            }
            for (addr, orig) in restores {
                st.mem.pending_writes.push(WriteOp::U32(addr, orig));
            }
            st.mem.pending_writes.push(WriteOp::U32(ee::SHM_ANIM_SPEED, 0));
            st.mem.live_flags = 0;
            st.mem.pending_writes.push(WriteOp::U32(ee::SHM_LIVE_FLAGS, 0));
            st.mem.cave_cursor = 0x0203_0000;
            st.draws.clear();
            st.em_bars.clear();
            st.powerups.clear();
            st.mem.one_hit_dizzy = false;
            st.mem.prev_powerup_noclip = false;
            st.mem.prev_powerup_speed = false;
            st.mem.regen_accum = 0.0;
            st.active_script_mods.clear();
            st.mods_dir = mods_dir.to_path_buf();
        }
        // Reset Lua declarative registries & clear cached mod modules from package.loaded
        if let Ok(reset_fn) = self.lua.globals().get::<Function>("__ghmods_reset") {
            let _ = reset_fn.call::<()>(());
        }
        self.lua.expire_registry_values();
        self.err_cooldown.clear();
        self.mods_last_sig = scan_mods_sig(mods_dir);

        let mut list = Vec::new();
        if mods_dir.exists() {
            for ent in fs::read_dir(mods_dir).map_err(|e| e.to_string())?.flatten() {
                let p = ent.path();
                if p.is_dir() && p.join("mod.json").exists() {
                    if let Ok(m) = load_mod_manifest(&p) {
                        if m.enabled {
                            list.push(m);
                        }
                    }
                }
            }
        }
        let ordered = resolve_load_order(list)?;
        let mut loaded_names = Vec::new();
        let load_mod_fn: Function = self
            .lua
            .globals()
            .get("__ghmods_load_mod")
            .map_err(|e| e.to_string())?;

        for m in &ordered {
            // Load [[powerup]] and [[mips_patch]] definitions from patches.toml if present
            let pfile = m.dir.join("patches.toml");
            if pfile.exists() {
                if let Ok(txt) = fs::read_to_string(&pfile) {
                    if let Ok(tables) = parse_patches_toml(&txt) {
                        let mut st = self.shared.lock().unwrap();
                        for t in tables {
                            if t.kind == "powerup" {
                                if let Some(id) = t.fields.get("id").cloned() {
                                    st.powerups.insert(id.clone(), PowerupDef {
                                        id: id.clone(),
                                        mod_id: m.id.clone(),
                                        name: t.fields.get("name").cloned().unwrap_or(id),
                                        description: t.fields.get("description").cloned().unwrap_or_default(),
                                        active: t.fields.get("active").map(|s| s == "true").unwrap_or(false),
                                        stat_hp: t.fields.get("regen_hp").and_then(|s| s.parse().ok()).unwrap_or(0),
                                        stat_speed: t.fields.get("attack_speed").and_then(|s| s.parse().ok()).unwrap_or(1.0),
                                        god_free: t.fields.get("god_free").map(|s| s == "true").unwrap_or(false),
                                        zero_gravity: t.fields.get("zero_gravity").map(|s| s == "true").unwrap_or(false),
                                        no_clip: t.fields.get("no_clip").map(|s| s == "true").unwrap_or(false),
                                    });
                                }
                            } else if t.kind == "mips_patch" {
                                if let Some(base) = t.fields.get("addr").and_then(|s| parse_u32_hex(s)) {
                                    let mut words = Vec::new();
                                    if let Some(w) = t.fields.get("word").and_then(|s| parse_u32_hex(s)) {
                                        words.push(w);
                                    }
                                    if let Some(ws) = t.fields.get("words") {
                                        for part in ws.trim_matches(|c| c == '[' || c == ']').split(',') {
                                            if let Some(w) = parse_u32_hex(part) { words.push(w); }
                                        }
                                    }
                                    for (idx, w) in words.into_iter().enumerate() {
                                        let a = base + (idx as u32) * 4;
                                        if !st.mem.patched_words.contains_key(&a) {
                                            if let Ok(orig) = st.pine.read_u32(a) {
                                                st.mem.patched_words.insert(a, orig);
                                            }
                                        }
                                        st.mem.pending_writes.push(WriteOp::U32(a, w));
                                        st.mem.need_flush_cache = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let main_lua = m.dir.join("main.lua");
            if !main_lua.exists() {
                continue;
            }
            let src = match fs::read_to_string(&main_lua) {
                Ok(s) => s,
                Err(e) => {
                    self.report_mod_error(&m.id, &format!("read main.lua: {}", e));
                    continue;
                }
            };
            {
                let mut st = self.shared.lock().unwrap();
                st.current_mod_id = m.id.clone();
                st.current_mod_dir = m.dir.clone();
                st.active_script_mods.insert(m.id.clone());
            }
            if let Ok(pkg) = self.lua.globals().get::<mlua::Table>("package") {
                let d = m.dir.to_string_lossy().replace('\\', "/");
                let r = mods_dir.to_string_lossy().replace('\\', "/");
                let _ = pkg.set("path", format!("{d}/?.lua;{d}/?/init.lua;{r}/?.lua"));
            }
            let meta = self.lua.create_table().map_err(|e| e.to_string())?;
            let _ = meta.set("id", m.id.as_str());
            let _ = meta.set("name", m.name.as_str());
            let _ = meta.set("prefix", m.prefix.as_str());
            let _ = meta.set("version", m.version.as_str());
            let _ = meta.set("author", m.author.as_str());
            let _ = meta.set("priority", m.priority);
            let _ = meta.set("path", m.dir.to_string_lossy().replace('\\', "/"));
            if let Err(e) = load_mod_fn.call::<()>((meta, src.trim_start_matches('\u{FEFF}'))) {
                self.report_mod_error(&m.id, &e.to_string());
                continue;
            }
            loaded_names.push(m.id.clone());
        }
        self.loaded_mods = ordered;

        if let Ok(ctx) = self.build_event_ctx("init", 0.0) {
            self.dispatch_lua_event("init", ctx);
        }
        Ok(loaded_names)
    }

    pub fn push_log(&self, msg: String) {
        let mut st = self.shared.lock().unwrap();
        st.log_seq = st.log_seq.wrapping_add(1);
        let seq = st.log_seq;
        st.logs.push((seq, msg));
        if st.logs.len() > 200 {
            let drain = st.logs.len() - 200;
            st.logs.drain(0..drain);
        }
    }

    fn report_mod_error(&mut self, mod_id: &str, err: &str) {
        let first_line = err.lines().next().unwrap_or(err);
        let key = format!("{mod_id}:{first_line}");
        let now = self.watch_tick;
        if let Some(&until) = self.err_cooldown.get(&key) {
            if now < until {
                return;
            }
        }
        self.err_cooldown.insert(key, now.wrapping_add(180));
        self.push_log(format!("[ERROR] [{}] {}", mod_id, err));
        let short: String = format!("ERR [{}]: {}", mod_id, first_line).chars().take(46).collect();
        let mut st = self.shared.lock().unwrap();
        if st.toasts.len() >= 6 {
            st.toasts.remove(0);
        }
        st.toasts.push(ToastItem::error(short));
    }

    pub fn toggle_powerup(&mut self, id: &str) -> Result<bool, String> {
        let new_state = {
            let mut st = self.shared.lock().unwrap();
            let pu = st.powerups.get_mut(id).ok_or_else(|| format!("Unknown perk/powerup: {}", id))?;
            pu.active = !pu.active;
            pu.active
        };
        if let Ok(toggle_fn) = self.lua.globals().get::<Function>("__ghmods_toggle_perk") {
            if let Err(e) = toggle_fn.call::<()>((id, new_state)) {
                self.report_mod_error(id, &format!("perk toggle: {}", e));
            }
        }
        Ok(new_state)
    }

    pub fn telemetry(&self) -> TelemetrySnapshot {
        let st = self.shared.lock().unwrap();
        TelemetrySnapshot {
            connected: st.pine.is_connected(),
            ghmods_active: st.mem.ghmods_active,
            room_id: st.mem.room_id,
            frame_count: st.mem.frame_count,
            paused: st.mem.subscr_open && st.mem.menu_kind == 0,
            in_menu: st.mem.subscr_open,
            menu_kind: st.mem.menu_kind,
            player_ptr: st.mem.player_ptr,
            player_hp: st.mem.player_hp,
            player_max_hp: st.mem.player_max_hp,
            tension: st.mem.tension,
            gold: st.mem.gold,
            orbs: st.mem.orbs_filled,
            max_orbs: st.mem.max_orbs,
            enemy_count: st.mem.enemies.len(),
            cam_mtx: st.mem.cam_mtx,
            cam_valid: st.mem.cam_valid,
            toasts: st.toasts.iter().map(|t| (t.msg.clone(), t.rem)).collect(),
            logs: st.logs.clone(),
            log_seq: st.log_seq,
            powerups: st.powerups.values().cloned().collect(),
        }
    }

    fn build_event_ctx(&self, event: &str, dt: f64) -> mlua::Result<Table> {
        let ctx = self.lua.create_table()?;
        let st = self.shared.lock().unwrap();
        ctx.set("event", event)?;
        ctx.set("dt", dt)?;
        ctx.set("frame", st.mem.frame_count)?;
        ctx.set("room", st.mem.room_id)?;
        ctx.set("old_room", st.mem.prev_room_id)?;
        ctx.set("paused", st.mem.subscr_open && st.mem.menu_kind == 0)?;
        ctx.set("in_menu", st.mem.subscr_open)?;
        ctx.set("menu_kind", st.mem.menu_kind)?;
        ctx.set("pad_pressed", st.mem.pad_pressed)?;
        ctx.set("pad_released", st.mem.pad_released)?;
        ctx.set("pad_held", st.mem.pad_held)?;
        ctx.set("enemy_count", st.mem.enemies.len())?;

        let pl = self.lua.create_table()?;
        let hp_ratio = if st.mem.player_max_hp > 0 {
            (st.mem.player_hp as f32 / st.mem.player_max_hp as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        pl.set("ptr", st.mem.player_ptr)?;
        pl.set("hp", st.mem.player_hp)?;
        pl.set("max_hp", st.mem.player_max_hp)?;
        pl.set("hp_ratio", hp_ratio)?;
        pl.set("tension", st.mem.tension)?;
        pl.set("max_tension", st.mem.max_tension)?;
        pl.set("orbs", st.mem.orbs_filled)?;
        pl.set("max_orbs", st.mem.max_orbs)?;
        pl.set("gold", st.mem.gold)?;
        pl.set("difficulty", st.mem.difficulty)?;
        pl.set("x", st.mem.player_pos[0])?;
        pl.set("y", st.mem.player_pos[1])?;
        pl.set("z", st.mem.player_pos[2])?;
        pl.set("rot_y", st.mem.player_rot_y)?;
        pl.set("anim_speed", st.mem.player_anim_speed)?;
        pl.set("act", st.mem.player_act)?;
        pl.set("sub_act", st.mem.player_sub_act)?;
        ctx.set("player", pl)?;
        Ok(ctx)
    }

    fn dispatch_lua_event(&mut self, event: &str, ctx: Table) {
        let Ok(dispatch) = self.lua.globals().get::<Function>("__ghmods_dispatch") else {
            return;
        };
        match dispatch.call::<Value>((event, ctx)) {
            Ok(Value::Table(err_list)) => {
                let mut errs = Vec::new();
                for pair in err_list.sequence_values::<Table>() {
                    if let Ok(item) = pair {
                        let mid: String = item.get(1).unwrap_or_else(|_| "mod".into());
                        let msg: String = item.get(2).unwrap_or_else(|_| "lua error".into());
                        errs.push((mid, msg));
                    }
                }
                for (m, e) in errs {
                    self.report_mod_error(&m, &e);
                }
            }
            Err(e) => self.report_mod_error("runtime", &format!("{event}: {e}")),
            _ => {}
        }
    }

    /// Runs one tick against PCSX2 via batched PINE IPC, executes Lua hooks & declarative perks, flushes writes.
    pub fn step_frame(&mut self) -> TelemetrySnapshot {
        let wall_dt = self.last_tick.elapsed().as_secs_f64().clamp(0.0, 0.25);
        self.last_tick = Instant::now();
        self.watch_tick = self.watch_tick.wrapping_add(1);
        if self.watch_tick % 30 == 0 {
            let mods_dir = self.shared.lock().unwrap().mods_dir.clone();
            let sig = scan_mods_sig(&mods_dir);
            if sig != self.mods_last_sig {
                self.mods_last_sig = sig;
                match self.reload_mods(&mods_dir) {
                    Ok(names) => {
                        self.push_log(format!("Auto-reloaded mods: {:?}", names));
                        let mut t = ToastItem::standard("MODS AUTO-RELOADED".into(), 2.0);
                        t.no_box = true;
                        t.sx = 0.42;
                        t.sy = 0.42;
                        t.col = 0x70FF_98FF;
                        self.shared.lock().unwrap().toasts.push(t);
                    }
                    Err(e) => self.report_mod_error("loader", &e),
                }
            }
        }
        let connected = self.sync_from_pcsx2();
        if !connected {
            self.last_game_tick = Instant::now();
            return self.telemetry();
        }

        // Expire toasts with real wall-clock dt
        {
            let mut st = self.shared.lock().unwrap();
            for t in &mut st.toasts {
                t.rem -= wall_dt;
            }
            st.toasts.retain(|t| t.rem > 0.0);
        }

        // Frame-gate gameplay hooks on actual PS2 frame advancement to prevent double-firing
        let new_frame = {
            let mut st = self.shared.lock().unwrap();
            let advanced = !st.mem.has_synced_frame || st.mem.frame_count != st.mem.prev_frame_count;
            st.mem.has_synced_frame = true;
            advanced
        };
        if !new_frame {
            self.flush_writes();
            return self.telemetry();
        }

        // Measure full elapsed wall-clock time since the previous PS2 gameplay frame so
        // Rule cooldowns, Timers, Statuses, and regen tick in real seconds (not 8 ms poll slices).
        let dt = self.last_game_tick.elapsed().as_secs_f64().clamp(0.0, 0.25);
        self.last_game_tick = Instant::now();

        // Apply passive TOML/Lua powerup modifiers with clean teardown when toggled off
        let active_powerups: Vec<PowerupDef> = {
            let st = self.shared.lock().unwrap();
            st.powerups.values().filter(|p| p.active).cloned().collect()
        };
        {
            let mut st = self.shared.lock().unwrap();
            let mut any_noclip = false;
            let mut speed_mult = 1.0f32;
            let mut any_speed = false;
            let mut total_regen = 0i32;

            for pu in &active_powerups {
                if pu.god_free {
                    let v = st.mem.dbg_flags[0] | 0x0008_0000;
                    st.mem.dbg_flags[0] = v;
                    st.mem.pending_writes.push(WriteOp::U32(ee::DBG_FLAGS0, v));
                }
                if pu.zero_gravity && valid_ptr(st.mem.player_ptr) {
                    let p = st.mem.player_ptr;
                    st.mem.pending_writes.push(WriteOp::U32(p + 0x1604, 0));
                    st.mem.pending_writes.push(WriteOp::U32(p + 0x1608, 0));
                }
                if pu.no_clip {
                    any_noclip = true;
                }
                if pu.stat_speed > 0.0 && (pu.stat_speed - 1.0).abs() > 0.01 {
                    speed_mult *= pu.stat_speed;
                    any_speed = true;
                }
                if pu.stat_hp > 0 {
                    total_regen = total_regen.saturating_add(pu.stat_hp);
                }
            }

            if any_noclip {
                if !st.mem.prev_powerup_noclip {
                    set_live_flag_bit(&mut st, 1, true);
                }
            } else if st.mem.prev_powerup_noclip {
                set_live_flag_bit(&mut st, 1, false);
            }
            st.mem.prev_powerup_noclip = any_noclip;

            if any_speed {
                st.mem.pending_writes.push(WriteOp::U32(ee::SHM_ANIM_SPEED, speed_mult.to_bits()));
            } else if st.mem.prev_powerup_speed {
                st.mem.pending_writes.push(WriteOp::U32(ee::SHM_ANIM_SPEED, 0));
            }
            st.mem.prev_powerup_speed = any_speed;

            if total_regen > 0 && valid_ptr(st.mem.player_ptr) {
                let cur = st.mem.player_hp;
                let max = st.mem.player_max_hp;
                if cur > 0 && cur < max {
                    st.mem.regen_accum += (total_regen as f32) * (dt as f32);
                    let add = st.mem.regen_accum.floor() as i16;
                    if add >= 1 {
                        st.mem.regen_accum -= add as f32;
                        let next = (cur + add).min(max);
                        st.mem.player_hp = next;
                        let p = st.mem.player_ptr;
                        st.mem.pending_writes.push(WriteOp::U16(p + 0x54A, next as u16));
                    }
                } else {
                    st.mem.regen_accum = 0.0;
                }
            } else {
                st.mem.regen_accum = 0.0;
            }

            if st.mem.one_hit_dizzy {
                let targets: Vec<u32> = st.mem.enemies.iter().filter(|e| !e.is_ally && e.dizzy < 199 && e.dizzy_timer <= 0.0).map(|e| e.ptr).collect();
                for ptr in targets {
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x5B4, 199));
                }
            }

            // Clear per-frame draw queues
            st.draws.clear();
            st.em_bars.clear();
        }

        // Room change & combat transition snapshots
        let (
            new_room, old_room, pressed, released, cur_ptrs, prev_ptrs, ov_cnt, prev_ov,
            pl_dmg, pl_heal, pl_died, tension_hit_full, room_cleared,
            em_hits, em_dizzied, atk_evt, pl_pos, prev_em_map,
        ) = {
            let st = self.shared.lock().unwrap();
            let same_room = st.mem.room_id == st.mem.prev_room_id;
            let cur: HashSet<u32> = st.mem.enemies.iter().map(|e| e.ptr).collect();
            let dmg = if same_room && st.mem.prev_player_hp > 0 && st.mem.player_hp > 0 && st.mem.player_hp < st.mem.prev_player_hp {
                st.mem.prev_player_hp - st.mem.player_hp
            } else {
                0
            };
            let heal = if same_room && st.mem.prev_player_hp > 0 && st.mem.player_hp > st.mem.prev_player_hp {
                st.mem.player_hp - st.mem.prev_player_hp
            } else {
                0
            };
            let died = same_room && st.mem.prev_player_hp > 0 && st.mem.player_hp <= 0;
            let t_full = same_room
                && st.mem.max_tension > 0.0
                && st.mem.prev_tension < st.mem.max_tension
                && st.mem.tension >= st.mem.max_tension;
            let prev_hostiles = st.mem.prev_enemies_map.values().filter(|e| !e.is_ally).count();
            let cur_hostiles = st.mem.enemies.iter().filter(|e| !e.is_ally).count();
            let cleared = same_room && prev_hostiles > 0 && cur_hostiles == 0;
            let mut hits = Vec::new();
            let mut dizzied = Vec::new();
            if same_room {
                for e in &st.mem.enemies {
                    if let Some(&old_hp) = st.mem.prev_enemy_hp.get(&e.ptr) {
                        if e.hp < old_hp {
                            hits.push((e.ptr, old_hp - e.hp));
                        }
                    }
                    let now_dz = e.dizzy_timer > 0.0 || e.dizzy_flag == 1;
                    if now_dz {
                        let was_dz = st.mem.prev_enemies_map.get(&e.ptr)
                            .map(|p| p.dizzy_timer > 0.0 || p.dizzy_flag == 1)
                            .unwrap_or(false);
                        if !was_dz {
                            dizzied.push(e.ptr);
                        }
                    }
                }
            }
            // Filter out idle (0) and basic movement states (1..=3) for cleaner attack detection
            let atk = if (st.mem.player_act != st.mem.prev_player_act || st.mem.player_sub_act != st.mem.prev_player_sub_act)
                && st.mem.player_act >= 4
            {
                Some((st.mem.player_act, st.mem.player_sub_act))
            } else {
                None
            };
            (
                st.mem.room_id,
                st.mem.prev_room_id,
                st.mem.pad_pressed,
                st.mem.pad_released,
                cur,
                st.mem.prev_enemy_ptrs.clone(),
                st.mem.overlay_cnt,
                st.mem.prev_overlay_cnt,
                dmg,
                heal,
                died,
                t_full,
                cleared,
                hits,
                dizzied,
                atk,
                st.mem.player_pos,
                st.mem.prev_enemies_map.clone(),
            )
        };

        if new_room != old_room {
            if let Ok(ctx) = self.build_event_ctx("room_change", dt) {
                self.dispatch_lua_event("room_change", ctx);
            }
        }

        if pl_dmg > 0 {
            if let Ok(ctx) = self.build_event_ctx("player_hit", dt) {
                let _ = ctx.set("damage", pl_dmg);
                self.dispatch_lua_event("player_hit", ctx);
            }
        }

        if pl_heal > 0 {
            if let Ok(ctx) = self.build_event_ctx("player_heal", dt) {
                let _ = ctx.set("amount", pl_heal);
                self.dispatch_lua_event("player_heal", ctx);
            }
        }

        if pl_died {
            if let Ok(ctx) = self.build_event_ctx("player_death", dt) {
                self.dispatch_lua_event("player_death", ctx);
            }
        }

        if tension_hit_full {
            if let Ok(ctx) = self.build_event_ctx("tension_full", dt) {
                self.dispatch_lua_event("tension_full", ctx);
            }
        }

        for (ptr, dmg) in em_hits {
            if let (Ok(ctx), Some(tbl)) = (self.build_event_ctx("enemy_hit", dt), self.enemy_to_lua_by_ptr(ptr)) {
                let _ = ctx.set("enemy", tbl);
                let _ = ctx.set("damage", dmg);
                self.dispatch_lua_event("enemy_hit", ctx);
            }
        }

        for ptr in em_dizzied {
            if let (Ok(ctx), Some(tbl)) = (self.build_event_ctx("enemy_dizzy", dt), self.enemy_to_lua_by_ptr(ptr)) {
                let _ = ctx.set("enemy", tbl);
                self.dispatch_lua_event("enemy_dizzy", ctx);
            }
        }

        if let Some((act, sub)) = atk_evt {
            if let Ok(ctx) = self.build_event_ctx("attack", dt) {
                let _ = ctx.set("action_id", act);
                let _ = ctx.set("sub_action", sub);
                self.dispatch_lua_event("attack", ctx);
            }
        }

        for &ptr in cur_ptrs.difference(&prev_ptrs) {
            if let (Ok(ctx), Some(tbl)) = (self.build_event_ctx("enemy_spawn", dt), self.enemy_to_lua_by_ptr(ptr)) {
                let _ = ctx.set("enemy", tbl);
                self.dispatch_lua_event("enemy_spawn", ctx);
            }
        }

        // Only fire enemy_death inside the same room (never on room transition despawn) and include cached enemy info
        if new_room == old_room {
            for &ptr in prev_ptrs.difference(&cur_ptrs) {
                if let Ok(ctx) = self.build_event_ctx("enemy_death", dt) {
                    let _ = ctx.set("enemy_ptr", ptr);
                    if let Some(prev_e) = prev_em_map.get(&ptr) {
                        if let Ok(tbl) = self.enemy_to_lua(prev_e, pl_pos) {
                            let _ = ctx.set("enemy", tbl);
                        }
                    }
                    self.dispatch_lua_event("enemy_death", ctx);
                }
            }
        }

        if room_cleared {
            if let Ok(ctx) = self.build_event_ctx("room_clear", dt) {
                self.dispatch_lua_event("room_clear", ctx);
            }
        }

        if pressed != 0 {
            if let Ok(ctx) = self.build_event_ctx("key_press", dt) {
                self.dispatch_lua_event("key_press", ctx);
            }
        }

        if released != 0 {
            if let Ok(ctx) = self.build_event_ctx("key_release", dt) {
                self.dispatch_lua_event("key_release", ctx);
            }
        }

        if ov_cnt > prev_ov {
            let count = (ov_cnt - prev_ov).min(8);
            for i in 0..count {
                let slot_idx = (prev_ov + i) & 63;
                let ring_addr = ee::SHM_RING + slot_idx * 16;
                let mod_ptr = {
                    let mut st = self.shared.lock().unwrap();
                    st.pine.read_u32(ring_addr).unwrap_or(0)
                };
                if let Ok(ctx) = self.build_event_ctx("overlay_load", dt) {
                    let _ = ctx.set("mod_ptr", mod_ptr);
                    let _ = ctx.set("overlay_count", ov_cnt);
                    self.dispatch_lua_event("overlay_load", ctx);
                }
            }
        }

        if let Ok(ctx) = self.build_event_ctx("frame", dt) {
            self.dispatch_lua_event("frame", ctx);
        }

        self.flush_writes();
        self.telemetry()
    }

    fn sync_from_pcsx2(&mut self) -> bool {
        let mut st = self.shared.lock().unwrap();
        // Query VM status BEFORE touching EE RAM: avoids BIOS TLB miss floods and shutdown hangs.
        // PCSX2 PINE status: 0 = Running, 1 = Paused (e.g. close dialog), 2 = Shutdown.
        match st.pine.emu_status() {
            Ok(0) => {}
            Ok(1) => return false,
            Ok(_) => {
                st.pine.disconnect();
                st.mem.ghmods_active = false;
                st.mem.has_synced_frame = false;
                return false;
            }
            Err(_) => {
                st.mem.ghmods_active = false;
                st.mem.has_synced_frame = false;
                return false;
            }
        }
        // Wait for ghmods_core.bin to initialize ("GHMD" magic at 0x02010000) with a single light probe
        // instead of reading unmapped game addresses during BIOS boot.
        if !st.mem.ghmods_active {
            match st.pine.read_u32(ee::GHMODS_SHARED) {
                Ok(0x444D_4847) => {
                    st.mem.ghmods_active = true;
                }
                _ => return false,
            }
        }

        let mut b = PineBatch::new();
        let o_pad = b.read_bytes(ee::PAD_HELD, 16);
        let o_fc = b.read_u32(ee::FRAME_COUNT);
        let o_room = b.read_u16(ee::ROOM_ID);
        let o_pl = b.read_u32(ee::PLAYER_PTR);
        let o_cs = b.read_u32(ee::CORE_SAVE_PTR);
        let o_heat = b.read_bytes(ee::HEAT_SYS, 8);
        let o_stp = b.read_u32(ee::STP_FLAGS);
        let o_dsp = b.read_u32(ee::DSP_FLAGS);
        let o_sta = b.read_u32(ee::STA_FLAGS);
        let o_dbg = b.read_bytes(ee::DBG_FLAGS0, 16);
        let o_shm = b.read_bytes(ee::GHMODS_SHARED, 16);
        let o_cam_ptr = b.read_u32(ee::SHM_CAMERA_PTR);
        let o_head = b.read_u32(ee::EM_LIST_HEAD);
        let o_subscr = b.read_u32(ee::SUBSCR_PTR);
        let o_snap = b.read_bytes(ee::GHMODS_SNAPSHOT, 8 + 32 * 4);

        let Ok(d1) = st.pine.exec(&b) else {
            return false;
        };

        st.mem.prev_frame_count = st.mem.frame_count;
        st.mem.prev_room_id = st.mem.room_id;
        st.mem.prev_overlay_cnt = st.mem.overlay_cnt;
        st.mem.prev_enemy_ptrs = st.mem.enemies.iter().map(|e| e.ptr).collect();
        st.mem.prev_enemies_map.clear();
        for e in st.mem.enemies.clone() {
            st.mem.prev_enemies_map.insert(e.ptr, e);
        }

        st.mem.pad_held = rd_u32(&d1, o_pad);
        st.mem.pad_prev = rd_u32(&d1, o_pad + 4);
        st.mem.pad_pressed = rd_u32(&d1, o_pad + 8);
        st.mem.pad_released = rd_u32(&d1, o_pad + 12);
        st.mem.frame_count = rd_u32(&d1, o_fc);
        st.mem.room_id = rd_u16(&d1, o_room);
        st.mem.player_ptr = rd_u32(&d1, o_pl);
        st.mem.save_ptr = rd_u32(&d1, o_cs);
        st.mem.prev_tension = st.mem.tension;
        st.mem.max_tension = rd_f32(&d1, o_heat);
        st.mem.tension = rd_f32(&d1, o_heat + 4);
        st.mem.stp_flags = rd_u32(&d1, o_stp);
        st.mem.dsp_flags = rd_u32(&d1, o_dsp);
        st.mem.sta_flags = rd_u32(&d1, o_sta);
        for i in 0..4 {
            st.mem.dbg_flags[i] = rd_u32(&d1, o_dbg + i * 4);
        }
        st.mem.ghmods_active = rd_u32(&d1, o_shm) == 0x444D_4847;
        st.mem.overlay_cnt = rd_u32(&d1, o_shm + 12);
        let cam_ptr = rd_u32(&d1, o_cam_ptr);
        st.mem.camera_ptr = cam_ptr;
        let head_slot = rd_u32(&d1, o_head);
        let subscr_ptr = rd_u32(&d1, o_subscr);

        // Pass 2: read Player details, cCoreSave summary, SubScr menu state, Camera matrix, and up to 32 enemies
        let mut b2 = PineBatch::new();
        let o_pl_pos_ptr = if valid_ptr(st.mem.player_ptr) { Some(b2.read_u32(st.mem.player_ptr + 0xF0)) } else { None };
        let o_pl_rot = if valid_ptr(st.mem.player_ptr) { Some(b2.read_u32(st.mem.player_ptr + 0x104)) } else { None };
        let o_pl_hp = if valid_ptr(st.mem.player_ptr) { Some(b2.read_bytes(st.mem.player_ptr + 0x548, 4)) } else { None };
        let o_pl_act = if valid_ptr(st.mem.player_ptr) { Some(b2.read_bytes(st.mem.player_ptr + 0x2F4, 4)) } else { None };
        let o_pl_spd = if valid_ptr(st.mem.player_ptr) { Some(b2.read_u32(st.mem.player_ptr + 0x444)) } else { None };
        let o_cs_block = if valid_ptr(st.mem.save_ptr) { Some(b2.read_bytes(st.mem.save_ptr + 0x1C, 0x140)) } else { None };
        let o_cam_mtx = if valid_ptr(cam_ptr) { Some(b2.read_bytes(cam_ptr, 64)) } else { None };
        let o_sub_state = if valid_ptr(subscr_ptr) { Some(b2.read_bytes(subscr_ptr + 0x48, 12)) } else { None };

        // Fast path: use in-guest MIPS enemy pointer snapshot (0 extra TCP round-trips!)
        let mut slots = Vec::new();
        if rd_u32(&d1, o_snap) == 0x5053_4847 {
            let cnt = (rd_u32(&d1, o_snap + 4) as usize).min(32);
            for i in 0..cnt {
                let em = rd_u32(&d1, o_snap + 8 + i * 4);
                if valid_ptr(em) {
                    slots.push(em);
                }
            }
        } else {
            // Fallback for older core builds without GHSP snapshot
            let mut cur_slot = head_slot;
            for _ in 0..32 {
                if !valid_ptr(cur_slot) { break; }
                if let Ok(sb) = st.pine.read_bytes(cur_slot, 12) {
                    let next = rd_u32(&sb, 4);
                    let em = rd_u32(&sb, 8);
                    if valid_ptr(em) { slots.push(em); }
                    if next == 0 || next == cur_slot || next == head_slot { break; }
                    cur_slot = next;
                } else {
                    break;
                }
            }
        }

        let mut em_offs = Vec::with_capacity(slots.len());
        for &em in &slots {
            em_offs.push((
                em,
                b2.read_u32(em + 0xF0),
                b2.read_u32(em + 0x104),
                b2.read_u32(em + 0x250),
                b2.read_bytes(em + 0x2F4, 12),
                b2.read_bytes(em + 0x548, 4),
                b2.read_u32(em + 0x564),
                b2.read_u32(em + 0x5B4),
                b2.read_bytes(em + 0x1624, 12),
                b2.read_u32(em + 0x1644),
                b2.read_u32(em + 0x16D0),
                b2.read_u32(em + 0x16D4),
                b2.read_u32(em + 0x17CC),
            ));
        }

        let Ok(d2) = st.pine.exec(&b2) else {
            return false;
        };

        let mut pos_ptrs: Vec<(usize, u32)> = Vec::new();
        let mut pl_pos_ptr_val = 0u32;
        if let Some(o) = o_pl_pos_ptr {
            pl_pos_ptr_val = rd_u32(&d2, o);
            st.mem.player_pos_ptr = pl_pos_ptr_val;
        }
        if let Some(o) = o_pl_rot {
            st.mem.player_rot_y = rd_f32(&d2, o);
        }
        st.mem.prev_player_hp = st.mem.player_hp;
        st.mem.prev_player_act = st.mem.player_act;
        st.mem.prev_player_sub_act = st.mem.player_sub_act;
        if let Some(o) = o_pl_hp {
            st.mem.player_max_hp = rd_i16(&d2, o);
            st.mem.player_hp = rd_i16(&d2, o + 2);
        }
        if let Some(o) = o_pl_act {
            st.mem.player_act = d2[o];
            st.mem.player_sub_act = d2[o + 1];
        }
        if let Some(o) = o_pl_spd {
            st.mem.player_anim_speed = rd_f32(&d2, o);
        }
        if let Some(o) = o_cs_block {
            let cs = &d2[o..o + 0x140];
            st.mem.difficulty = rd_u32(cs, 0);
            st.mem.gold = rd_u32(cs, 4);
            st.mem.vital_upgrades = cs[0x154 - 0x1C];
            st.mem.tension_upgrades = cs[0x155 - 0x1C];
            st.mem.max_orbs = cs[0x156 - 0x1C];
            let mut cnt = 0u8;
            for i in 0..6 {
                if cs[0xA8 - 0x1C + i] != 0 {
                    cnt += 1;
                }
            }
            st.mem.orbs_filled = cnt;
        }
        st.mem.cam_valid = false;
        if let Some(o) = o_cam_mtx {
            for i in 0..16 {
                st.mem.cam_mtx[i] = rd_f32(&d2, o + i * 4);
            }
            st.mem.cam_valid = true;
        }
        st.mem.subscr_open = false;
        st.mem.menu_kind = -1;
        if let Some(o) = o_sub_state {
            let kind = rd_u32(&d2, o) as i32;
            let open = rd_i16(&d2, o + 8);
            st.mem.menu_kind = kind;
            st.mem.subscr_open = open != 0 && kind >= 0;
        }

        let prev_hp: Vec<(u32, i16)> = st.mem.enemies.iter().map(|e| (e.ptr, e.hp)).collect();
        st.mem.prev_enemy_hp.clear();
        for (ptr, hp) in prev_hp {
            st.mem.prev_enemy_hp.insert(ptr, hp);
        }
        st.mem.enemies.clear();
        for (em, o_pos, o_rot, o_flg, o_2f4, o_hp, o_oid, o_dz, o_ally, o_1644, o_16d0, o_16d4, o_dt) in em_offs {
            let hp = rd_i16(&d2, o_hp + 2);
            let flags = rd_u32(&d2, o_flg);
            let kind = rd_u16(&d2, o_2f4 + 10); // 0x2FE - 0x2F4 = 10
            if kind < 0x200 || kind >= 0x280 || hp <= 0 || (flags as i32) < 0 {
                continue;
            }
            let pp = rd_u32(&d2, o_pos);
            let d1644 = rd_u32(&d2, o_1644);
            let d16d0 = rd_u32(&d2, o_16d0);
            let d16d4 = rd_u32(&d2, o_16d4);
            let is_demon = (d1644 & 0x0080_0000) != 0 || (d16d0 & 0x0200) != 0 || (d16d4 & 0x0100_0000) != 0;
            let faction = rd_u32(&d2, o_ally);
            let ai_target = rd_u32(&d2, o_ally + 4);
            let ai_flags = rd_u32(&d2, o_ally + 8);
            let idx = st.mem.enemies.len();
            st.mem.enemies.push(CachedEnemy {
                ptr: em,
                kind,
                obj_id: rd_u32(&d2, o_oid),
                hp,
                max_hp: rd_i16(&d2, o_hp),
                dizzy: rd_u32(&d2, o_dz),
                dizzy_timer: rd_f32(&d2, o_dt),
                dizzy_flag: d2[o_2f4],
                act: d2[o_2f4],
                sub_act: d2[o_2f4 + 1],
                is_demon_host: is_demon,
                is_ally: faction == FACTION_ALLY,
                faction,
                ai_target,
                ai_flags,
                pos_ptr: pp,
                pos: [0.0; 3],
                rot_y: rd_f32(&d2, o_rot),
            });
            if valid_ptr(pp) {
                pos_ptrs.push((idx, pp));
            }
        }

        // Pass 3: fetch positions for player & active enemies in one packet
        if valid_ptr(pl_pos_ptr_val) || !pos_ptrs.is_empty() {
            let mut b3 = PineBatch::new();
            let o_plp = if valid_ptr(pl_pos_ptr_val) { Some(b3.read_bytes(pl_pos_ptr_val, 12)) } else { None };
            let mut eo = Vec::with_capacity(pos_ptrs.len());
            for (idx, pp) in pos_ptrs {
                eo.push((idx, b3.read_bytes(pp, 12)));
            }
            if let Ok(d3) = st.pine.exec(&b3) {
                if let Some(o) = o_plp {
                    st.mem.player_pos = [rd_f32(&d3, o), rd_f32(&d3, o + 4), rd_f32(&d3, o + 8)];
                }
                for (idx, o) in eo {
                    if let Some(e) = st.mem.enemies.get_mut(idx) {
                        e.pos = [rd_f32(&d3, o), rd_f32(&d3, o + 4), rd_f32(&d3, o + 8)];
                    }
                }
            }
        }
        true
    }

    fn flush_writes(&mut self) {
        let mut st = self.shared.lock().unwrap();
        let ops: Vec<WriteOp> = st.mem.pending_writes.drain(..).collect();
        let write_gs_ui = st.mem.ghmods_active;

        st.mem.need_flush_cache = false;

        let mut b = PineBatch::new();
        for op in ops {
            match op {
                WriteOp::U8(a, v) => b.write_u8(a, v),
                WriteOp::U16(a, v) => b.write_u16(a, v),
                WriteOp::U32(a, v) => b.write_u32(a, v),
                WriteOp::Bytes(a, data) => b.write_bytes(a, &data),
            }
        }

        if write_gs_ui {
            let mut all_cmds: Vec<GsUiCmd> = st.draws.iter().take(58).cloned().collect();
            let mut stack_y = 24.0f32;
            for t in st.toasts.iter().take(6) {
                let chars = t.msg.chars().count().min(26) as f32;
                let w = t.w.unwrap_or_else(|| (chars * 22.0 * t.sx + t.pad_x * 2.0).clamp(80.0, 592.0));
                let h = t.h.unwrap_or_else(|| (34.0 * t.sy + t.pad_y * 2.0).max(16.0));
                let y = t.y.unwrap_or(stack_y);
                let tx = t.x.unwrap_or(320.0);
                if t.no_box {
                    all_cmds.push(GsUiCmd {
                        kind: 3,
                        align: t.align,
                        x: tx,
                        y,
                        w: 0.0,
                        h: 0.0,
                        fg_abgr: 0,
                        bg_abgr: 0,
                        ratio: 0.0,
                        text: t.msg.clone(),
                        text_x: tx + t.text_dx,
                        text_y: y + t.text_dy.unwrap_or(0.0),
                        text_col: rgba_to_gs_abgr(t.col),
                        text_sx: t.sx,
                        text_sy: t.sy,
                    });
                    if t.y.is_none() { stack_y += (30.0 * t.sy).max(14.0); }
                } else {
                    let rx = if (t.align & 1) != 0 { tx - w * 0.5 } else { tx - t.pad_x };
                    // cMessDrawFont_setDrawPos align bitmask: bit 0 = H-center, bit 1 = V-center (0x002AF774/0x002AF7D0)
                    let text_y = y + h * 0.5 + t.text_dy.unwrap_or(0.0);
                    all_cmds.push(GsUiCmd {
                        kind: 1,
                        align: t.align | 2,
                        x: rx,
                        y,
                        w,
                        h,
                        fg_abgr: rgba_to_gs_abgr(t.bg),
                        bg_abgr: rgba_to_gs_abgr(t.border),
                        ratio: 0.0,
                        text: t.msg.clone(),
                        text_x: tx + t.text_dx,
                        text_y,
                        text_col: rgba_to_gs_abgr(t.col),
                        text_sx: t.sx,
                        text_sy: t.sy,
                    });
                    if t.y.is_none() { stack_y += h + 6.0; }
                }
            }
            let n = all_cmds.len().min(64);
            let mut hdr_slots = Vec::with_capacity(16 + n * 64);
            hdr_slots.extend_from_slice(&0x4748_5549u32.to_le_bytes()); // "GHUI"
            hdr_slots.extend_from_slice(&(n as u32).to_le_bytes());
            hdr_slots.extend_from_slice(&st.mem.frame_count.to_le_bytes());
            hdr_slots.extend_from_slice(&0u32.to_le_bytes());
            let mut str_buf = Vec::with_capacity(n * 64);
            for (i, c) in all_cmds.iter().take(n).enumerate() {
                let has_txt = !c.text.is_empty();
                let txt_ptr = if has_txt { ee::GHMODS_UI_BUF + 0x1100 + (i as u32) * 64 } else { 0 };
                hdr_slots.push(c.kind);
                hdr_slots.push(c.align);
                hdr_slots.extend_from_slice(&0u16.to_le_bytes());
                hdr_slots.extend_from_slice(&c.x.to_le_bytes());
                hdr_slots.extend_from_slice(&c.y.to_le_bytes());
                hdr_slots.extend_from_slice(&c.w.to_le_bytes());
                hdr_slots.extend_from_slice(&c.h.to_le_bytes());
                hdr_slots.extend_from_slice(&c.fg_abgr.to_le_bytes());
                hdr_slots.extend_from_slice(&c.bg_abgr.to_le_bytes());
                hdr_slots.extend_from_slice(&c.ratio.to_le_bytes());
                hdr_slots.extend_from_slice(&txt_ptr.to_le_bytes());
                hdr_slots.extend_from_slice(&c.text_x.to_le_bytes());
                hdr_slots.extend_from_slice(&c.text_y.to_le_bytes());
                hdr_slots.extend_from_slice(&c.text_sx.to_le_bytes());
                hdr_slots.extend_from_slice(&c.text_sy.to_le_bytes());
                hdr_slots.extend_from_slice(&c.text_col.to_le_bytes());
                hdr_slots.extend_from_slice(&[0u8; 8]);
                if has_txt {
                    str_buf.extend_from_slice(&encode_gh_text(&c.text, c.text_col));
                } else {
                    str_buf.extend_from_slice(&[0u8; 64]);
                }
            }
            b.write_bytes(ee::GHMODS_UI_BUF, &hdr_slots);
            if !str_buf.is_empty() {
                b.write_bytes(ee::GHMODS_UI_BUF + 0x1100, &str_buf);
            }

            let eb_n = st.em_bars.len().min(48);
            let mut eb_buf = Vec::with_capacity(8 + eb_n * 20);
            eb_buf.extend_from_slice(&0x4748_4252u32.to_le_bytes()); // "GHBR"
            eb_buf.extend_from_slice(&(eb_n as u32).to_le_bytes());
            for eb in st.em_bars.iter().take(eb_n) {
                eb_buf.extend_from_slice(&eb.enemy_ptr.to_le_bytes());
                eb_buf.extend_from_slice(&eb.ratio.to_le_bytes());
                eb_buf.extend_from_slice(&eb.bgr24.to_le_bytes());
                eb_buf.extend_from_slice(&eb.offset_y.to_le_bytes());
                eb_buf.extend_from_slice(&eb.scale_y.to_le_bytes());
            }
            b.write_bytes(ee::GHMODS_UI_BUF + 0x2200, &eb_buf);
        }

        if !b.is_empty() {
            let _ = st.pine.exec(&b);
        }
    }

    fn enemy_to_lua(&self, e: &CachedEnemy, pl_pos: [f32; 3]) -> mlua::Result<Table> {
        build_enemy_table(&self.lua, e, pl_pos)
    }

    fn enemy_to_lua_by_ptr(&self, ptr: u32) -> Option<Table> {
        let (e, pl) = {
            let st = self.shared.lock().unwrap();
            (st.mem.enemies.iter().find(|x| x.ptr == ptr).cloned(), st.mem.player_pos)
        };
        e.and_then(|x| self.enemy_to_lua(&x, pl).ok())
    }

    fn install_api(&self) -> Result<(), String> {
        let g = self.lua.globals();
        let gh = self.lua.create_table().map_err(|e| e.to_string())?;
        let st = &self.shared;

        // ---- GHMODS.Player ----
        let pl = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            pl.set("get_hp", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.player_hp)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_max_hp", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.player_max_hp)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_hp", self.lua.create_function(move |_, hp: i16| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) {
                    let a = st.mem.player_ptr + 0x54A;
                    st.mem.pending_writes.push(WriteOp::U16(a, hp.max(0) as u16));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_max_hp", self.lua.create_function(move |_, hp: i16| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) {
                    let a = st.mem.player_ptr + 0x548;
                    st.mem.pending_writes.push(WriteOp::U16(a, hp.max(1) as u16));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_tension", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.tension)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_max_tension", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.max_tension)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_tension", self.lua.create_function(move |_, val: f32| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U32(ee::HEAT_SYS + 4, val.to_bits()));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_roulette_orbs", self.lua.create_function(move |_, ()| {
                let st = s.lock().unwrap();
                Ok((st.mem.orbs_filled, st.mem.max_orbs))
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_roulette_orbs", self.lua.create_function(move |_, n: u8| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let save = st.mem.save_ptr;
                    let cnt = n.min(6);
                    let cur_max = st.mem.max_orbs;
                    if cur_max < cnt {
                        st.mem.pending_writes.push(WriteOp::U8(save + 0x156, cnt));
                    }
                    for i in 0..6u32 {
                        st.mem.pending_writes.push(WriteOp::U8(save + 0xA8 + i, if (i as u8) < cnt { 1 } else { 0 }));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_pos", self.lua.create_function(move |_, ()| {
                let p = s.lock().unwrap().mem.player_pos;
                Ok((p[0], p[1], p[2]))
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_pos", self.lua.create_function(move |_, (x, y, z): (f32, f32, f32)| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) {
                    let p = st.mem.player_ptr;
                    let pos_ptr = if valid_ptr(st.mem.player_pos_ptr) {
                        st.mem.player_pos_ptr
                    } else {
                        st.pine.read_u32(p + 0xF0).unwrap_or(0)
                    };
                    st.mem.player_pos = [x, y, z];
                    if valid_ptr(pos_ptr) {
                        st.mem.pending_writes.push(WriteOp::U32(pos_ptr, x.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(pos_ptr + 4, y.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(pos_ptr + 8, z.to_bits()));
                    }
                    if pos_ptr != p + 0xB0 {
                        st.mem.pending_writes.push(WriteOp::U32(p + 0xB0, x.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(p + 0xB4, y.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(p + 0xB8, z.to_bits()));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_gold", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.gold)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_gold", self.lua.create_function(move |_, g: u32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x20;
                    st.mem.pending_writes.push(WriteOp::U32(a, g));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_difficulty", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.difficulty)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_difficulty", self.lua.create_function(move |_, d: u32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x1C;
                    st.mem.pending_writes.push(WriteOp::U32(a, d.min(0x1400)));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_gravity", self.lua.create_function(move |_, accel: f32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) {
                    let p = st.mem.player_ptr;
                    st.mem.pending_writes.push(WriteOp::U32(p + 0x1604, accel.to_bits()));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_vertical_velocity", self.lua.create_function(move |_, vy: f32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) {
                    let p = st.mem.player_ptr;
                    st.mem.pending_writes.push(WriteOp::U32(p + 0x1608, vy.to_bits()));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_wall_collision", self.lua.create_function(move |_, enabled: bool| {
                let mut st = s.lock().unwrap();
                set_live_flag_bit(&mut st, 1, !enabled);
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_attack_speed", self.lua.create_function(move |_, mult: f32| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U32(ee::SHM_ANIM_SPEED, mult.to_bits()));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("give_skill", self.lua.create_function(move |_, id_or_key: Value| {
                let mut st = s.lock().unwrap();
                let sid = match id_or_key {
                    Value::Integer(n) => n as u32,
                    Value::String(k) => {
                        let key = normalize_key(&k.to_str().map(|x| x.to_string()).unwrap_or_default());
                        *st.specs_tech.get(&key).ok_or_else(|| mlua::Error::RuntimeError(format!("unknown skill {}", key)))?
                    }
                    _ => return Err(mlua::Error::RuntimeError("expected skill id or key".into())),
                };
                if sid < 128 && valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0xB0 + sid;
                    st.mem.pending_writes.push(WriteOp::U8(a, 1));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_combo_slot", self.lua.create_function(move |_, (combo_idx, slot_idx, skill_id, level): (u32, u32, i32, Option<u8>)| {
                let mut st = s.lock().unwrap();
                if combo_idx < 6 && slot_idx < 6 && valid_ptr(st.mem.save_ptr) {
                    let base = st.mem.save_ptr + 0x1B0 + combo_idx * 0x24;
                    st.mem.pending_writes.push(WriteOp::U32(base + slot_idx * 4, skill_id as u32));
                    if let Some(lv) = level {
                        st.mem.pending_writes.push(WriteOp::U8(base + 0x18 + slot_idx, lv));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_roulette_slot", self.lua.create_function(move |_, (slot_idx, reel_id): (u32, u8)| {
                let mut st = s.lock().unwrap();
                if slot_idx < 10 && valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x98 + slot_idx;
                    st.mem.pending_writes.push(WriteOp::U8(a, reel_id));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("unlock_god_reel", self.lua.create_function(move |_, reel_id: u32| {
                let mut st = s.lock().unwrap();
                if reel_id < 32 && valid_ptr(st.mem.save_ptr) {
                    let addr = st.mem.save_ptr + 0x130;
                    if let Ok(cur) = st.pine.read_u32(addr) {
                        st.mem.pending_writes.push(WriteOp::U32(addr, cur | (1 << reel_id)));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_keys", self.lua.create_function(move |_, count: u32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let c = count.min(9);
                    let base = st.mem.save_ptr;
                    for off in [0x68u32, 0x6C, 0x70, 0x74, 0x78, 0x7C] {
                        st.mem.pending_writes.push(WriteOp::U32(base + off, c));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_ptr", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.player_ptr)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_hp_ratio", self.lua.create_function(move |_, ()| {
                let st = s.lock().unwrap();
                Ok(if st.mem.player_max_hp > 0 {
                    (st.mem.player_hp as f32 / st.mem.player_max_hp as f32).clamp(0.0, 1.0)
                } else { 0.0 })
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_rot", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.player_rot_y)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_rot", self.lua.create_function(move |_, rot_y: f32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) {
                    let p = st.mem.player_ptr;
                    st.mem.pending_writes.push(WriteOp::U32(p + 0x104, rot_y.to_bits()));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_action", self.lua.create_function(move |_, ()| {
                let st = s.lock().unwrap();
                Ok((st.mem.player_act, st.mem.player_sub_act))
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("set_action", self.lua.create_function(move |_, (act, sub_act): (u8, u8)| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) {
                    let p = st.mem.player_ptr;
                    st.mem.pending_writes.push(WriteOp::U8(p + 0x2F4, act));
                    st.mem.pending_writes.push(WriteOp::U8(p + 0x2F5, sub_act));
                    st.mem.pending_writes.push(WriteOp::U8(p + 0x2F6, 0));
                    st.mem.pending_writes.push(WriteOp::U8(p + 0x2F7, 0));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("get_anim_speed", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.player_anim_speed)).unwrap()).unwrap();
            let s = st.clone();
            pl.set("heal", self.lua.create_function(move |_, amount: i32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) && st.mem.player_max_hp > 0 && amount > 0 {
                    let next = (st.mem.player_hp as i32 + amount).clamp(1, st.mem.player_max_hp as i32) as i16;
                    st.mem.player_hp = next;
                    let a = st.mem.player_ptr + 0x54A;
                    st.mem.pending_writes.push(WriteOp::U16(a, next as u16));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("damage", self.lua.create_function(move |_, (amount, non_lethal): (i32, Option<bool>)| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.player_ptr) && amount > 0 {
                    let floor_hp = if non_lethal.unwrap_or(false) { 1 } else { 0 };
                    let next = (st.mem.player_hp as i32 - amount).max(floor_hp) as i16;
                    st.mem.player_hp = next;
                    let a = st.mem.player_ptr + 0x54A;
                    st.mem.pending_writes.push(WriteOp::U16(a, next as u16));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("add_tension", self.lua.create_function(move |_, delta: f32| {
                let mut st = s.lock().unwrap();
                let max_t = if st.mem.max_tension > 0.0 { st.mem.max_tension } else { 120.0 };
                let next = (st.mem.tension + delta).clamp(0.0, max_t);
                st.mem.tension = next;
                st.mem.pending_writes.push(WriteOp::U32(ee::HEAT_SYS + 4, next.to_bits()));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("add_gold", self.lua.create_function(move |_, delta: i64| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let next = (st.mem.gold as i64 + delta).clamp(0, u32::MAX as i64) as u32;
                    st.mem.gold = next;
                    let a = st.mem.save_ptr + 0x20;
                    st.mem.pending_writes.push(WriteOp::U32(a, next));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("add_orbs", self.lua.create_function(move |_, delta: i32| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let max_o = st.mem.max_orbs.max(1).min(6) as i32;
                    let next = (st.mem.orbs_filled as i32 + delta).clamp(0, max_o) as u8;
                    st.mem.orbs_filled = next;
                    let save = st.mem.save_ptr;
                    for i in 0..6u32 {
                        st.mem.pending_writes.push(WriteOp::U8(save + 0xA8 + i, if (i as u8) < next { 1 } else { 0 }));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pl.set("teleport_forward", self.lua.create_function(move |_, dist: f32| {
                let mut st = s.lock().unwrap();
                let pos_ptr = if valid_ptr(st.mem.player_pos_ptr) {
                    st.mem.player_pos_ptr
                } else if valid_ptr(st.mem.player_ptr) {
                    let p = st.mem.player_ptr;
                    st.pine.read_u32(p + 0xF0).unwrap_or(0)
                } else { 0 };
                if valid_ptr(pos_ptr) {
                    let r = st.mem.player_rot_y;
                    let nx = st.mem.player_pos[0] + r.sin() * dist;
                    let ny = st.mem.player_pos[1];
                    let nz = st.mem.player_pos[2] + r.cos() * dist;
                    st.mem.player_pos = [nx, ny, nz];
                    st.mem.pending_writes.push(WriteOp::U32(pos_ptr, nx.to_bits()));
                    st.mem.pending_writes.push(WriteOp::U32(pos_ptr + 4, ny.to_bits()));
                    st.mem.pending_writes.push(WriteOp::U32(pos_ptr + 8, nz.to_bits()));
                    let p = st.mem.player_ptr;
                    if valid_ptr(p) && pos_ptr != p + 0xB0 {
                        st.mem.pending_writes.push(WriteOp::U32(p + 0xB0, nx.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(p + 0xB4, ny.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(p + 0xB8, nz.to_bits()));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Player", pl).map_err(|e| e.to_string())?;

        // ---- GHMODS.Enemy ----
        let em = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            em.set("count", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.enemies.len())).unwrap()).unwrap();

            let s = st.clone();
            em.set("get_all", self.lua.create_function(move |lua, ()| {
                let (list, pl_pos) = {
                    let st = s.lock().unwrap();
                    (st.mem.enemies.clone(), st.mem.player_pos)
                };
                let out = lua.create_table()?;
                for (i, e) in list.iter().enumerate() {
                    out.set(i + 1, build_enemy_table(lua, e, pl_pos)?)?;
                }
                Ok(out)
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("get_by_ptr", self.lua.create_function(move |lua, ptr: u32| {
                let (found, pl_pos) = {
                    let st = s.lock().unwrap();
                    (st.mem.enemies.iter().find(|e| e.ptr == ptr).cloned(), st.mem.player_pos)
                };
                match found {
                    Some(e) => Ok(Value::Table(build_enemy_table(lua, &e, pl_pos)?)),
                    None => Ok(Value::Nil),
                }
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_hp", self.lua.create_function(move |_, (ptr, hp): (u32, i16)| {
                if valid_ptr(ptr) {
                    let clamped = hp.max(0);
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.hp = clamped;
                    }
                    st.mem.pending_writes.push(WriteOp::U16(ptr + 0x54A, clamped as u16));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_max_hp", self.lua.create_function(move |_, (ptr, hp): (u32, i16)| {
                if valid_ptr(ptr) {
                    let clamped = hp.max(1);
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.max_hp = clamped;
                    }
                    st.mem.pending_writes.push(WriteOp::U16(ptr + 0x548, clamped as u16));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("damage", self.lua.create_function(move |_, (ptr, amount): (u32, i32)| {
                if valid_ptr(ptr) && amount > 0 {
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        let next = (e.hp as i32 - amount).max(0) as i16;
                        e.hp = next;
                        st.mem.pending_writes.push(WriteOp::U16(ptr + 0x54A, next as u16));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("heal", self.lua.create_function(move |_, (ptr, amount): (u32, i32)| {
                if valid_ptr(ptr) && amount > 0 {
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        let cap = e.max_hp.max(1) as i32;
                        let next = (e.hp as i32 + amount).clamp(1, cap) as i16;
                        e.hp = next;
                        st.mem.pending_writes.push(WriteOp::U16(ptr + 0x54A, next as u16));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("kill", self.lua.create_function(move |_, ptr: u32| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.hp = 0;
                    }
                    st.mem.pending_writes.push(WriteOp::U16(ptr + 0x54A, 0));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_pos", self.lua.create_function(move |_, (ptr, x, y, z): (u32, f32, f32, f32)| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    let pos_ptr = st.mem.enemies.iter().find(|e| e.ptr == ptr).map(|e| e.pos_ptr).unwrap_or(0);
                    let pos_ptr = if valid_ptr(pos_ptr) { pos_ptr } else { st.pine.read_u32(ptr + 0xF0).unwrap_or(0) };
                    if let Some(e) = st.mem.enemies.iter_mut().find(|e| e.ptr == ptr) {
                        e.pos = [x, y, z];
                    }
                    if valid_ptr(pos_ptr) {
                        st.mem.pending_writes.push(WriteOp::U32(pos_ptr, x.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(pos_ptr + 4, y.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(pos_ptr + 8, z.to_bits()));
                    }
                    if pos_ptr != ptr + 0xB0 {
                        st.mem.pending_writes.push(WriteOp::U32(ptr + 0xB0, x.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(ptr + 0xB4, y.to_bits()));
                        st.mem.pending_writes.push(WriteOp::U32(ptr + 0xB8, z.to_bits()));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_rot", self.lua.create_function(move |_, (ptr, rot_y): (u32, f32)| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|e| e.ptr == ptr) {
                        e.rot_y = rot_y;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x104, rot_y.to_bits()));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_action", self.lua.create_function(move |_, (ptr, act, sub_act): (u32, u8, u8)| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F4, act));
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F5, sub_act));
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F6, 0));
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F7, 0));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_dizzy", self.lua.create_function(move |_, (ptr, val): (u32, u32)| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x5B4, val.min(100_000)));
                    if val >= 200 {
                        st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F4, 1));
                        st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F5, 0x0F));
                        st.mem.pending_writes.push(WriteOp::U32(ptr + 0x17CC, 150.0f32.to_bits()));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("hits_to_dizzy", self.lua.create_function(move |_, (ptr, stun_per_hit): (u32, Option<u32>)| {
                let st = s.lock().unwrap();
                let per = stun_per_hit.unwrap_or(40).max(1);
                if let Some(e) = st.mem.enemies.iter().find(|x| x.ptr == ptr) {
                    if e.dizzy_timer > 0.0 || e.dizzy >= 200 {
                        return Ok(0u32);
                    }
                    let rem = 200u32.saturating_sub(e.dizzy);
                    return Ok((rem + per - 1) / per);
                }
                Ok(0)
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_demon_host", self.lua.create_function(move |_, (ptr, enabled): (u32, bool)| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    if let (Ok(d16d0), Ok(d16d4)) = (st.pine.read_u32(ptr + 0x16D0), st.pine.read_u32(ptr + 0x16D4)) {
                        let (n0, n1) = if enabled { (d16d0 | 0x0200, d16d4 | 0x0100_0000) } else { (d16d0 & !0x0200, d16d4 & !0x0100_0000) };
                        st.mem.pending_writes.push(WriteOp::U32(ptr + 0x16D0, n0));
                        st.mem.pending_writes.push(WriteOp::U32(ptr + 0x16D4, n1));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            em.set("set_ally_tag", self.lua.create_function(move |_, (ptr, ally): (u32, bool)| {
                if valid_ptr(ptr) {
                    let tag = if ally { FACTION_ALLY } else { 0 };
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.faction = tag;
                        e.is_ally = ally;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1624, tag));
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Enemy", em).map_err(|e| e.to_string())?;

        // ---- GHMODS.Input ----
        let inp = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            inp.set("is_held", self.lua.create_function(move |_, btn: String| {
                let m = btn_mask(&btn);
                Ok((s.lock().unwrap().mem.pad_held & m) != 0)
            }).unwrap()).unwrap();
            let s = st.clone();
            inp.set("just_pressed", self.lua.create_function(move |_, btn: String| {
                let m = btn_mask(&btn);
                Ok((s.lock().unwrap().mem.pad_pressed & m) != 0)
            }).unwrap()).unwrap();
            let s = st.clone();
            inp.set("just_released", self.lua.create_function(move |_, btn: String| {
                let m = btn_mask(&btn);
                Ok((s.lock().unwrap().mem.pad_released & m) != 0)
            }).unwrap()).unwrap();
            let s = st.clone();
            inp.set("held_mask", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.pad_held)).unwrap()).unwrap();
            let s = st.clone();
            inp.set("set_disabled", self.lua.create_function(move |_, off: bool| {
                let mut st = s.lock().unwrap();
                let v = if off { st.mem.stp_flags | 0x0200_0000 } else { st.mem.stp_flags & !0x0200_0000 };
                st.mem.pending_writes.push(WriteOp::U32(ee::STP_FLAGS, v));
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Input", inp).map_err(|e| e.to_string())?;

        // ---- GHMODS.World & Camera ----
        let wld = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            wld.set("room_id", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.room_id)).unwrap()).unwrap();
            let s = st.clone();
            wld.set("frame_count", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.frame_count)).unwrap()).unwrap();
            let s = st.clone();
            wld.set("is_paused", self.lua.create_function(move |_, ()| {
                let st = s.lock().unwrap();
                Ok(st.mem.subscr_open && st.mem.menu_kind == 0)
            }).unwrap()).unwrap();
            let s = st.clone();
            wld.set("in_menu", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.subscr_open)).unwrap()).unwrap();
            let s = st.clone();
            wld.set("menu_kind", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.menu_kind)).unwrap()).unwrap();
            let s = st.clone();
            wld.set("set_60fps", self.lua.create_function(move |_, on: bool| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U8(ee::VBLANK_DIV, if on { 1 } else { 2 }));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            wld.set("set_enemies_frozen", self.lua.create_function(move |_, on: bool| {
                let mut st = s.lock().unwrap();
                let v = if on { st.mem.stp_flags | 0x4000_0000 } else { st.mem.stp_flags & !0x4000_0000 };
                st.mem.stp_flags = v;
                st.mem.pending_writes.push(WriteOp::U32(ee::STP_FLAGS, v));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            wld.set("set_god_free", self.lua.create_function(move |_, on: bool| {
                let mut st = s.lock().unwrap();
                let v = if on { st.mem.dbg_flags[0] | 0x0008_0000 } else { st.mem.dbg_flags[0] & !0x0008_0000 };
                st.mem.dbg_flags[0] = v;
                st.mem.pending_writes.push(WriteOp::U32(ee::DBG_FLAGS0, v));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            wld.set("unlock_all_skills_debug", self.lua.create_function(move |_, on: bool| {
                let mut st = s.lock().unwrap();
                let v = if on { st.mem.dbg_flags[2] | 0x0180_0002 } else { st.mem.dbg_flags[2] & !0x0180_0002 };
                st.mem.dbg_flags[2] = v;
                st.mem.pending_writes.push(WriteOp::U32(ee::DBG_FLAGS2, v));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            wld.set("project", self.lua.create_function(move |_, (wx, wy, wz, sw, sh): (f32, f32, f32, Option<f32>, Option<f32>)| {
                let st = s.lock().unwrap();
                if !st.mem.cam_valid {
                    return Ok((0.0f32, 0.0f32, false));
                }
                if let Some((sx, sy)) = project_world(&st.mem.cam_mtx, wx, wy, wz, sw.unwrap_or(1280.0), sh.unwrap_or(720.0)) {
                    Ok((sx, sy, true))
                } else {
                    Ok((0.0, 0.0, false))
                }
            }).unwrap()).unwrap();
        }
        gh.set("World", wld).map_err(|e| e.to_string())?;

        // ---- GHMODS.UI (Native PS2 GS UI + 3D Enemy cIDBase_trans Bars) ----
        let ui = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let font_scale = |px: Option<f32>| (px.unwrap_or(12.0) / 24.0).clamp(0.35, 1.5);
            let s = st.clone();
            ui.set("screen_size", self.lua.create_function(move |_, ()| {
                let _ = &s;
                Ok((640.0f32, 448.0f32))
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("text", self.lua.create_function(move |_, (x, y, text, col, size, align, opts): (f32, f32, String, Option<Value>, Option<f32>, Option<Value>, Option<mlua::Table>)| {
                let mut sx = font_scale(size);
                let mut sy = sx;
                if let Some(o) = opts {
                    if let Ok(v) = o.get::<f32>("sx") { sx = v.clamp(0.15, 2.5); }
                    if let Ok(v) = o.get::<f32>("sy") { sy = v.clamp(0.15, 2.5); }
                }
                let al = match align {
                    Some(Value::Integer(n)) => if n != 0 { 1u8 } else { 0u8 },
                    Some(Value::Number(n)) => if n != 0.0 { 1u8 } else { 0u8 },
                    Some(Value::String(s)) => if s.to_str().map(|t| t.eq_ignore_ascii_case("center")).unwrap_or(false) { 1u8 } else { 0u8 },
                    _ => 0u8,
                };
                s.lock().unwrap().draws.push(GsUiCmd {
                    kind: 3, align: al, x, y, w: 0.0, h: 0.0,
                    fg_abgr: 0, bg_abgr: 0, ratio: 0.0,
                    text, text_x: x, text_y: y,
                    text_col: rgba_to_gs_abgr(col.map(parse_color_arg).unwrap_or(0xFFFFFFFF)),
                    text_sx: sx, text_sy: sy,
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("rect", self.lua.create_function(move |_, (x, y, w, h, fill, stroke): (f32, f32, f32, f32, Option<Value>, Option<Value>)| {
                s.lock().unwrap().draws.push(GsUiCmd {
                    kind: 1, align: 0, x, y, w, h,
                    fg_abgr: rgba_to_gs_abgr(fill.map(parse_color_arg).unwrap_or(0x0B1020CC)),
                    bg_abgr: stroke.map(|v| rgba_to_gs_abgr(parse_color_arg(v))).unwrap_or(0),
                    ratio: 0.0,
                    text: String::new(), text_x: 0.0, text_y: 0.0, text_col: 0, text_sx: 0.5, text_sy: 0.5,
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("bar", self.lua.create_function(move |_, (x, y, w, h, ratio, fg, bg, label): (f32, f32, f32, f32, f32, Option<Value>, Option<Value>, Option<String>)| {
                let lbl = label.unwrap_or_default();
                s.lock().unwrap().draws.push(GsUiCmd {
                    kind: 2, align: 1, x, y, w, h,
                    fg_abgr: rgba_to_gs_abgr(fg.map(parse_color_arg).unwrap_or(0xF5D26BFF)),
                    bg_abgr: rgba_to_gs_abgr(bg.map(parse_color_arg).unwrap_or(0x0A0E18CC)),
                    ratio: ratio.clamp(0.0, 1.0),
                    text: lbl, text_x: x + w * 0.5, text_y: y - 12.0,
                    text_col: rgba_to_gs_abgr(0xFFFFFFFF), text_sx: 0.45, text_sy: 0.45,
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("badge", self.lua.create_function(move |_, (x, y, tag, bg, fg, opts): (f32, f32, String, Option<Value>, Option<Value>, Option<mlua::Table>)| {
                let mut w = (tag.chars().count().min(26) as f32 * 6.5 + 14.0).max(36.0);
                let mut h = 18.0f32;
                let mut text_dx = 0.0f32;
                let mut text_dy = 0.0f32;
                let mut sc = 0.45f32;
                let mut border_rgba = 0xFFFFFF44u32;
                if let Some(o) = opts {
                    if let Ok(v) = o.get::<f32>("w") { w = v.max(4.0); }
                    if let Ok(v) = o.get::<f32>("h") { h = v.max(4.0); }
                    if let Ok(v) = o.get::<f32>("text_dx") { text_dx = v; }
                    if let Ok(v) = o.get::<f32>("text_dy") { text_dy = v; }
                    if let Ok(v) = o.get::<f32>("size") { sc = font_scale(Some(v)); }
                    if let Ok(v) = o.get::<Value>("border") {
                        if !matches!(v, Value::Nil) { border_rgba = parse_color_arg(v); }
                    }
                }
                s.lock().unwrap().draws.push(GsUiCmd {
                    kind: 1, align: 3, x: x - w * 0.5, y: y - h * 0.5, w, h,
                    fg_abgr: rgba_to_gs_abgr(bg.map(parse_color_arg).unwrap_or(0xB82038DD)),
                    bg_abgr: rgba_to_gs_abgr(border_rgba), ratio: 0.0,
                    text: tag, text_x: x + text_dx, text_y: y + text_dy,
                    text_col: rgba_to_gs_abgr(fg.map(parse_color_arg).unwrap_or(0xFFFFFFFF)),
                    text_sx: sc, text_sy: sc,
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("world_text", self.lua.create_function(move |_, (wx, wy, wz, oy, text, col, size): (f32, f32, f32, f32, String, Option<Value>, Option<f32>)| {
                let mut st = s.lock().unwrap();
                if st.mem.cam_valid {
                    if let Some((sx, sy)) = project_world(&st.mem.cam_mtx, wx, wy + oy, wz, 640.0, 448.0) {
                        let sc = font_scale(size);
                        st.draws.push(GsUiCmd {
                            kind: 3, align: 1, x: sx, y: sy, w: 0.0, h: 0.0,
                            fg_abgr: 0, bg_abgr: 0, ratio: 0.0,
                            text, text_x: sx, text_y: sy,
                            text_col: rgba_to_gs_abgr(col.map(parse_color_arg).unwrap_or(0xFFFFFFFF)),
                            text_sx: sc, text_sy: sc,
                        });
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("world_bar", self.lua.create_function(move |_, (wx, wy, wz, oy, w, h, ratio, fg, bg, label): (f32, f32, f32, f32, f32, f32, f32, Option<Value>, Option<Value>, Option<String>)| {
                let mut st = s.lock().unwrap();
                if st.mem.cam_valid {
                    if let Some((sx, sy)) = project_world(&st.mem.cam_mtx, wx, wy + oy, wz, 640.0, 448.0) {
                        let x = sx - w * 0.5;
                        let y = sy - h * 0.5;
                        st.draws.push(GsUiCmd {
                            kind: 2, align: 1, x, y, w, h,
                            fg_abgr: rgba_to_gs_abgr(fg.map(parse_color_arg).unwrap_or(0xF5D26BFF)),
                            bg_abgr: rgba_to_gs_abgr(bg.map(parse_color_arg).unwrap_or(0x0A0E18DD)),
                            ratio: ratio.clamp(0.0, 1.0),
                            text: label.unwrap_or_default(), text_x: sx, text_y: y - 11.0,
                            text_col: rgba_to_gs_abgr(0xFFFFFFFF), text_sx: 0.42, text_sy: 0.42,
                        });
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("world_badge", self.lua.create_function(move |_, (wx, wy, wz, oy, tag, bg, fg, opts): (f32, f32, f32, f32, String, Option<Value>, Option<Value>, Option<mlua::Table>)| {
                let mut st = s.lock().unwrap();
                if st.mem.cam_valid {
                    if let Some((sx, sy)) = project_world(&st.mem.cam_mtx, wx, wy + oy, wz, 640.0, 448.0) {
                        let mut w = (tag.chars().count().min(26) as f32 * 6.5 + 12.0).max(32.0);
                        let mut h = 18.0f32;
                        let mut text_dx = 0.0f32;
                        let mut text_dy = 0.0f32;
                        let mut sc = 0.42f32;
                        let mut border_rgba = 0xFFFFFF44u32;
                        if let Some(o) = opts {
                            if let Ok(v) = o.get::<f32>("w") { w = v.max(4.0); }
                            if let Ok(v) = o.get::<f32>("h") { h = v.max(4.0); }
                            if let Ok(v) = o.get::<f32>("text_dx") { text_dx = v; }
                            if let Ok(v) = o.get::<f32>("text_dy") { text_dy = v; }
                            if let Ok(v) = o.get::<f32>("size") { sc = font_scale(Some(v)); }
                            if let Ok(v) = o.get::<Value>("border") {
                                if !matches!(v, Value::Nil) { border_rgba = parse_color_arg(v); }
                            }
                        }
                        st.draws.push(GsUiCmd {
                            kind: 1, align: 3, x: sx - w * 0.5, y: sy - h * 0.5, w, h,
                            fg_abgr: rgba_to_gs_abgr(bg.map(parse_color_arg).unwrap_or(0xB82038E0)),
                            bg_abgr: rgba_to_gs_abgr(border_rgba), ratio: 0.0,
                            text: tag, text_x: sx + text_dx, text_y: sy + text_dy,
                            text_col: rgba_to_gs_abgr(fg.map(parse_color_arg).unwrap_or(0xFFFFFFFF)),
                            text_sx: sc, text_sy: sc,
                        });
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("enemy_bar", self.lua.create_function(move |_, (ptr, ratio, color, offset_y, scale_y): (u32, f32, Option<Value>, Option<f32>, Option<f32>)| {
                let c = color.map(parse_color_arg).unwrap_or(0xFFC000FF);
                let bgr24 = (rgba_to_gs_abgr(c)) & 0x00FF_FFFF;
                s.lock().unwrap().em_bars.push(EmBarCmd {
                    enemy_ptr: ptr,
                    ratio: ratio.clamp(0.0, 1.0),
                    bgr24,
                    offset_y: offset_y.unwrap_or(6.0),
                    scale_y: scale_y.unwrap_or(0.5).clamp(0.1, 2.0),
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("circle", self.lua.create_function(move |_, (x, y, r, col, _filled): (f32, f32, f32, Option<Value>, Option<bool>)| {
                let c = rgba_to_gs_abgr(col.map(parse_color_arg).unwrap_or(0xF5D26BFF));
                s.lock().unwrap().draws.push(GsUiCmd {
                    kind: 1, align: 0, x: x - r, y: y - r, w: r * 2.0, h: r * 2.0,
                    fg_abgr: c, bg_abgr: 0, ratio: 0.0,
                    text: String::new(), text_x: 0.0, text_y: 0.0, text_col: 0, text_sx: 0.5, text_sy: 0.5,
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("line", self.lua.create_function(move |_, (x1, y1, x2, y2, col, width): (f32, f32, f32, f32, Option<Value>, Option<f32>)| {
                let w_px = width.unwrap_or(1.5).max(1.0);
                let min_x = x1.min(x2);
                let min_y = y1.min(y2);
                let dx = (x2 - x1).abs().max(w_px);
                let dy = (y2 - y1).abs().max(w_px);
                s.lock().unwrap().draws.push(GsUiCmd {
                    kind: 1, align: 0, x: min_x, y: min_y, w: dx, h: dy,
                    fg_abgr: rgba_to_gs_abgr(col.map(parse_color_arg).unwrap_or(0xF5D26BFF)),
                    bg_abgr: 0, ratio: 0.0,
                    text: String::new(), text_x: 0.0, text_y: 0.0, text_col: 0, text_sx: 0.5, text_sy: 0.5,
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("rect_outline", self.lua.create_function(move |_, (x, y, w, h, col, thickness): (f32, f32, f32, f32, Option<Value>, Option<f32>)| {
                let t = thickness.unwrap_or(1.0).clamp(1.0, 16.0);
                let c = rgba_to_gs_abgr(col.map(parse_color_arg).unwrap_or(0xE8C468FF));
                let mut st = s.lock().unwrap();
                for (rx, ry, rw, rh) in [
                    (x, y, w, t),
                    (x, y + h - t, w, t),
                    (x, y + t, t, (h - t * 2.0).max(0.0)),
                    (x + w - t, y + t, t, (h - t * 2.0).max(0.0)),
                ] {
                    if rw > 0.0 && rh > 0.0 {
                        st.draws.push(GsUiCmd {
                            kind: 1, align: 0, x: rx, y: ry, w: rw, h: rh,
                            fg_abgr: c, bg_abgr: 0, ratio: 0.0,
                            text: String::new(), text_x: 0.0, text_y: 0.0, text_col: 0, text_sx: 0.5, text_sy: 0.5,
                        });
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ui.set("toast", self.lua.create_function(move |_, (msg, secs, opts): (String, Option<f64>, Option<mlua::Table>)| {
                let mut item = ToastItem::standard(msg, secs.unwrap_or(3.0));
                if let Some(o) = opts {
                    if let Ok(v) = o.get::<f32>("x") { item.x = Some(v); }
                    if let Ok(v) = o.get::<f32>("y") { item.y = Some(v); }
                    if let Ok(v) = o.get::<f32>("w") { item.w = Some(v.max(20.0)); }
                    if let Ok(v) = o.get::<f32>("h") { item.h = Some(v.max(12.0)); }
                    if let Ok(v) = o.get::<f32>("pad_x") { item.pad_x = v.clamp(0.0, 120.0); }
                    if let Ok(v) = o.get::<f32>("pad_y") { item.pad_y = v.clamp(0.0, 60.0); }
                    if let Ok(v) = o.get::<f32>("text_dx") { item.text_dx = v; }
                    if let Ok(v) = o.get::<f32>("text_dy") { item.text_dy = Some(v); }
                    if let Ok(v) = o.get::<bool>("no_box") { item.no_box = v; }
                    if let Ok(v) = o.get::<f32>("size") {
                        let sc = font_scale(Some(v));
                        item.sx = sc;
                        item.sy = sc;
                    }
                    if let Ok(v) = o.get::<f32>("sx") { item.sx = v.clamp(0.15, 2.5); }
                    if let Ok(v) = o.get::<f32>("sy") { item.sy = v.clamp(0.15, 2.5); }
                    if let Ok(v) = o.get::<Value>("color") {
                        if !matches!(v, Value::Nil) { item.col = parse_color_arg(v); }
                    }
                    if let Ok(v) = o.get::<Value>("fg") {
                        if !matches!(v, Value::Nil) { item.col = parse_color_arg(v); }
                    }
                    if let Ok(v) = o.get::<Value>("bg") {
                        if !matches!(v, Value::Nil) { item.bg = parse_color_arg(v); }
                    }
                    if let Ok(v) = o.get::<Value>("border") {
                        if !matches!(v, Value::Nil) { item.border = parse_color_arg(v); }
                    }
                    if let Ok(v) = o.get::<Value>("align") {
                        item.align = match v {
                            Value::Integer(n) => if n != 0 { 1 } else { 0 },
                            Value::Number(n) => if n != 0.0 { 1 } else { 0 },
                            Value::String(s) => if s.to_str().map(|t| t.eq_ignore_ascii_case("center")).unwrap_or(false) { 1 } else { 0 },
                            _ => item.align,
                        };
                    }
                }
                s.lock().unwrap().toasts.push(item);
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("UI", ui).map_err(|e| e.to_string())?;

        // ---- GHMODS.Powerup (Selectable Custom Perks / Powerups) ----
        let pu = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            pu.set("register", self.lua.create_function(move |_, cfg: Table| {
                let id: String = cfg.get("id").or_else(|_| cfg.get("key"))?;
                let name: String = cfg.get("name").unwrap_or_else(|_| id.clone());
                let description: String = cfg.get("description").unwrap_or_default();
                let active: bool = cfg.get("active").unwrap_or(false);
                let mut st = s.lock().unwrap();
                let mid: String = cfg.get("mod_id").unwrap_or_else(|_| st.current_mod_id.clone());
                st.powerups.insert(id.clone(), PowerupDef {
                    id,
                    mod_id: mid,
                    name,
                    description,
                    active,
                    stat_hp: cfg.get("regen_hp").unwrap_or(0),
                    stat_speed: cfg.get("attack_speed").unwrap_or(1.0),
                    god_free: cfg.get("god_free").unwrap_or(false),
                    zero_gravity: cfg.get("zero_gravity").unwrap_or(false),
                    no_clip: cfg.get("no_clip").unwrap_or(false),
                });
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            pu.set("is_active", self.lua.create_function(move |_, id: String| {
                Ok(s.lock().unwrap().powerups.get(&id).map(|p| p.active).unwrap_or(false))
            }).unwrap()).unwrap();
            let s = st.clone();
            pu.set("set_active", self.lua.create_function(move |_, (id, on): (String, bool)| {
                if let Some(p) = s.lock().unwrap().powerups.get_mut(&id) {
                    p.active = on;
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Powerup", pu).map_err(|e| e.to_string())?;

        // ---- GHMODS.Mem & GHMODS.Patch ----
        let mem = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            mem.set("read_u8", self.lua.create_function(move |_, a: u32| Ok(s.lock().unwrap().pine.read_u8(a).unwrap_or(0))).unwrap()).unwrap();
            let s = st.clone();
            mem.set("read_u16", self.lua.create_function(move |_, a: u32| Ok(s.lock().unwrap().pine.read_u16(a).unwrap_or(0))).unwrap()).unwrap();
            let s = st.clone();
            mem.set("read_u32", self.lua.create_function(move |_, a: u32| Ok(s.lock().unwrap().pine.read_u32(a).unwrap_or(0))).unwrap()).unwrap();
            let s = st.clone();
            mem.set("read_f32", self.lua.create_function(move |_, a: u32| Ok(s.lock().unwrap().pine.read_f32(a).unwrap_or(0.0))).unwrap()).unwrap();
            let s = st.clone();
            mem.set("write_u8", self.lua.create_function(move |_, (a, v): (u32, u8)| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U8(a, v)); Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("write_u16", self.lua.create_function(move |_, (a, v): (u32, u16)| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U16(a, v)); Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("write_u32", self.lua.create_function(move |_, (a, v): (u32, u32)| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U32(a, v)); Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("write_f32", self.lua.create_function(move |_, (a, v): (u32, f32)| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U32(a, v.to_bits())); Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("patch_u32", self.lua.create_function(move |_, (a, word): (u32, u32)| {
                let mut st = s.lock().unwrap();
                if !st.mem.patched_words.contains_key(&a) {
                    if let Ok(orig) = st.pine.read_u32(a) {
                        st.mem.patched_words.insert(a, orig);
                    }
                }
                st.mem.pending_writes.push(WriteOp::U32(a, word));
                st.mem.need_flush_cache = true;
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("unpatch", self.lua.create_function(move |_, a: u32| {
                let mut st = s.lock().unwrap();
                if let Some(orig) = st.mem.patched_words.remove(&a) {
                    st.mem.pending_writes.push(WriteOp::U32(a, orig));
                    st.mem.need_flush_cache = true;
                    return Ok(true);
                }
                Ok(false)
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("unpatch_all", self.lua.create_function(move |_, ()| {
                let mut st = s.lock().unwrap();
                let list: Vec<(u32, u32)> = st.mem.patched_words.drain().collect();
                let n = list.len();
                for (a, orig) in list {
                    st.mem.pending_writes.push(WriteOp::U32(a, orig));
                }
                if n > 0 {
                    st.mem.need_flush_cache = true;
                }
                Ok(n)
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("flush_cache", self.lua.create_function(move |_, ()| {
                s.lock().unwrap().mem.need_flush_cache = true;
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("alloc_cave", self.lua.create_function(move |_, size: u32| {
                let mut st = s.lock().unwrap();
                if st.mem.cave_cursor < 0x0203_0000 {
                    st.mem.cave_cursor = 0x0203_0000;
                }
                let aligned = (size.max(4) + 15) & !15;
                let base = st.mem.cave_cursor;
                if base.saturating_add(aligned) > 0x0208_0000 {
                    return Ok(0u32);
                }
                st.mem.cave_cursor = base + aligned;
                Ok(base)
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("write_words", self.lua.create_function(move |_, (a, words): (u32, Table)| {
                let mut buf = Vec::new();
                for pair in words.sequence_values::<u32>() {
                    if let Ok(w) = pair {
                        buf.extend_from_slice(&w.to_le_bytes());
                    }
                }
                if !buf.is_empty() {
                    s.lock().unwrap().mem.pending_writes.push(WriteOp::Bytes(a, buf));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("read_bytes", self.lua.create_function(move |lua, (a, len): (u32, usize)| {
                let n = len.min(4096);
                let out = lua.create_table()?;
                if let Ok(bytes) = s.lock().unwrap().pine.read_bytes(a, n) {
                    for (i, b) in bytes.into_iter().enumerate() {
                        out.set(i + 1, b)?;
                    }
                }
                Ok(out)
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("write_bytes", self.lua.create_function(move |_, (a, data): (u32, Value)| {
                let mut buf = Vec::new();
                match data {
                    Value::String(s) => buf.extend_from_slice(&s.as_bytes()),
                    Value::Table(t) => {
                        for pair in t.sequence_values::<u8>() {
                            if let Ok(b) = pair { buf.push(b); }
                        }
                    }
                    _ => {}
                }
                if !buf.is_empty() {
                    s.lock().unwrap().mem.pending_writes.push(WriteOp::Bytes(a, buf));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("read_string", self.lua.create_function(move |_, (a, max_len): (u32, Option<usize>)| {
                let n = max_len.unwrap_or(128).min(4096);
                if let Ok(bytes) = s.lock().unwrap().pine.read_bytes(a, n) {
                    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                    return Ok(String::from_utf8_lossy(&bytes[..end]).into_owned());
                }
                Ok(String::new())
            }).unwrap()).unwrap();
            let s = st.clone();
            mem.set("write_string", self.lua.create_function(move |_, (a, text): (u32, String)| {
                let mut buf = text.into_bytes();
                buf.push(0);
                s.lock().unwrap().mem.pending_writes.push(WriteOp::Bytes(a, buf));
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Mem", mem).map_err(|e| e.to_string())?;

        // ---- GHMODS.Shop (God Hand Shop Powerups: Life Gauge, Tension Gauge, Roulette Orbs, Combo Slots) ----
        let shop = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            shop.set("get_vital_upgrades", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.vital_upgrades)).unwrap()).unwrap();
            let s = st.clone();
            shop.set("set_vital_upgrades", self.lua.create_function(move |_, lv: u8| {
                let mut st = s.lock().unwrap();
                let c = lv.min(13);
                if valid_ptr(st.mem.save_ptr) {
                    let save = st.mem.save_ptr;
                    let max_hp = 100u32 + (c as u32) * 20;
                    st.mem.pending_writes.push(WriteOp::U8(save + 0x154, c));
                    st.mem.pending_writes.push(WriteOp::U32(save + 0x80, max_hp));
                    if valid_ptr(st.mem.player_ptr) {
                        let p = st.mem.player_ptr;
                        st.mem.pending_writes.push(WriteOp::U16(p + 0x548, max_hp as u16));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            shop.set("get_tension_upgrades", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.tension_upgrades)).unwrap()).unwrap();
            let s = st.clone();
            shop.set("set_tension_upgrades", self.lua.create_function(move |_, lv: u8| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let save = st.mem.save_ptr;
                    st.mem.pending_writes.push(WriteOp::U8(save + 0x155, lv.min(5)));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            shop.set("get_orb_upgrades", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.max_orbs)).unwrap()).unwrap();
            let s = st.clone();
            shop.set("set_orb_upgrades", self.lua.create_function(move |_, lv: u8| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let save = st.mem.save_ptr;
                    st.mem.pending_writes.push(WriteOp::U8(save + 0x156, lv.min(6)));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            shop.set("get_combo_max", self.lua.create_function(move |_, idx: u32| {
                let mut st = s.lock().unwrap();
                if idx < 6 && valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x1D0 + idx * 36;
                    return Ok(st.pine.read_u32(a).unwrap_or(0));
                }
                Ok(0)
            }).unwrap()).unwrap();
            let s = st.clone();
            shop.set("set_combo_max", self.lua.create_function(move |_, (idx, slots): (u32, u32)| {
                let mut st = s.lock().unwrap();
                if idx < 6 && valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x1D0 + idx * 36;
                    st.mem.pending_writes.push(WriteOp::U32(a, slots.clamp(1, 6)));
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Shop", shop).map_err(|e| e.to_string())?;

        // ---- GHMODS.Log ----
        let log_tbl = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let push = |s: &Arc<Mutex<SharedState>>, tag: &str, msg: String| {
                let mut st = s.lock().unwrap();
                st.log_seq = st.log_seq.wrapping_add(1);
                let seq = st.log_seq;
                let id = st.current_mod_id.clone();
                let line = if tag.is_empty() { format!("[{}] {}", id, msg) } else { format!("[{}] [{}] {}", tag, id, msg) };
                st.logs.push((seq, line));
                if st.logs.len() > 200 {
                    let drain = st.logs.len() - 200;
                    st.logs.drain(0..drain);
                }
            };
            let s = st.clone();
            log_tbl.set("info", self.lua.create_function(move |_, msg: String| { push(&s, "", msg); Ok(()) }).unwrap()).unwrap();
            let s = st.clone();
            log_tbl.set("warn", self.lua.create_function(move |_, msg: String| { push(&s, "WARN", msg); Ok(()) }).unwrap()).unwrap();
            let s = st.clone();
            log_tbl.set("error", self.lua.create_function(move |_, msg: String| { push(&s, "ERROR", msg); Ok(()) }).unwrap()).unwrap();
            let s = st.clone();
            log_tbl.set("_push_for", self.lua.create_function(move |_, (mid, tag, msg): (String, String, String)| {
                let mut st = s.lock().unwrap();
                st.log_seq = st.log_seq.wrapping_add(1);
                let seq = st.log_seq;
                let line = if tag.is_empty() { format!("[{}] {}", mid, msg) } else { format!("[{}] [{}] {}", tag, mid, msg) };
                st.logs.push((seq, line));
                if st.logs.len() > 200 {
                    let drain = st.logs.len() - 200;
                    st.logs.drain(0..drain);
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Log", log_tbl).map_err(|e| e.to_string())?;

        // ---- GHMODS.load_file(rel_path) (modular multi-file Lua mod loader) ----
        {
            let s = st.clone();
            gh.set("load_file", self.lua.create_function(move |lua, rel: String| {
                let p = std::path::Path::new(&rel);
                if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_))) {
                    return Err(mlua::Error::runtime("load_file: path must stay inside mod folder"));
                }
                let (mod_id, full) = {
                    let st = s.lock().unwrap();
                    (st.current_mod_id.clone(), st.current_mod_dir.join(p))
                };
                let src = fs::read_to_string(&full)
                    .map_err(|e| mlua::Error::runtime(format!("load_file({rel}): {e}")))?;
                lua.load(src.trim_start_matches('\u{FEFF}'))
                    .set_name(format!("@{mod_id}/{rel}"))
                    .eval::<Value>()
            }).unwrap()).unwrap();
        }

        // ---- GHMODS.Camera ----
        let cam = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            cam.set("get_ptr", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().mem.camera_ptr)).unwrap()).unwrap();
            let s = st.clone();
            cam.set("get_fov", self.lua.create_function(move |_, ()| {
                let mut st = s.lock().unwrap();
                let cp = st.mem.camera_ptr;
                Ok(if valid_ptr(cp) { st.pine.read_f32(cp + 0x250).unwrap_or(31.0) } else { 31.0 })
            }).unwrap()).unwrap();
            let s = st.clone();
            cam.set("set_fov", self.lua.create_function(move |_, fov: f32| {
                let st = &mut *s.lock().unwrap();
                if valid_ptr(st.mem.camera_ptr) {
                    st.mem.pending_writes.push(WriteOp::U32(st.mem.camera_ptr + 0x250, fov.clamp(10.0, 120.0).to_bits()));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            cam.set("get_orbit", self.lua.create_function(move |_, ()| {
                let mut st = s.lock().unwrap();
                let cp = st.mem.camera_ptr;
                if valid_ptr(cp) {
                    let pitch = st.pine.read_f32(cp + 0x410).unwrap_or(0.0);
                    let yaw = st.pine.read_f32(cp + 0x414).unwrap_or(0.0);
                    let dist = st.pine.read_f32(cp + 0x420).unwrap_or(4.0);
                    return Ok((pitch, yaw, dist));
                }
                Ok((0.0, 0.0, 4.0))
            }).unwrap()).unwrap();
            let s = st.clone();
            cam.set("set_frozen", self.lua.create_function(move |_, on: bool| {
                let mut st = s.lock().unwrap();
                let v = if on { st.mem.stp_flags | 0x0080_0000 } else { st.mem.stp_flags & !0x0080_0000 };
                st.mem.stp_flags = v;
                st.mem.pending_writes.push(WriteOp::U32(ee::STP_FLAGS, v));
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Camera", cam).map_err(|e| e.to_string())?;

        // ---- GHMODS.Combat ----
        let cmb = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            cmb.set("set_attack_speed", self.lua.create_function(move |_, mult: f32| {
                s.lock().unwrap().mem.pending_writes.push(WriteOp::U32(ee::SHM_ANIM_SPEED, mult.max(0.0).to_bits()));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            cmb.set("set_wall_collision", self.lua.create_function(move |_, enabled: bool| {
                let mut st = s.lock().unwrap();
                set_live_flag_bit(&mut st, 1, !enabled);
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            cmb.set("set_god_free", self.lua.create_function(move |_, on: bool| {
                let mut st = s.lock().unwrap();
                let v = if on { st.mem.dbg_flags[0] | 0x0008_0000 } else { st.mem.dbg_flags[0] & !0x0008_0000 };
                st.mem.dbg_flags[0] = v;
                st.mem.pending_writes.push(WriteOp::U32(ee::DBG_FLAGS0, v));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            cmb.set("set_muteki", self.lua.create_function(move |_, on: bool| {
                let mut st = s.lock().unwrap();
                let v = if on { st.mem.dbg_flags[0] | 0x0000_0008 } else { st.mem.dbg_flags[0] & !0x0000_0008 };
                st.mem.dbg_flags[0] = v;
                st.mem.pending_writes.push(WriteOp::U32(ee::DBG_FLAGS0, v));
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            cmb.set("set_pummel_anywhere", self.lua.create_function(move |_, on: bool| {
                let mut st = s.lock().unwrap();
                // Data-driven via boot-time hook_pummel_anywhere (SHM_LIVE_FLAGS bit 2) — zero runtime code patching
                set_live_flag_bit(&mut st, 4, on);
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            cmb.set("set_one_hit_dizzy", self.lua.create_function(move |_, on: bool| {
                s.lock().unwrap().mem.one_hit_dizzy = on;
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Combat", cmb).map_err(|e| e.to_string())?;

        // ---- GHMODS.Technique & GHMODS.Roulette ----
        let tech = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            tech.set("id", self.lua.create_function(move |_, key: String| {
                Ok(s.lock().unwrap().specs_tech.get(&normalize_key(&key)).copied())
            }).unwrap()).unwrap();
            let s = st.clone();
            tech.set("unlock_all", self.lua.create_function(move |_, ()| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let base = st.mem.save_ptr + 0xB0;
                    for i in 0..128u32 {
                        st.mem.pending_writes.push(WriteOp::U8(base + i, 1));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            tech.set("equip", self.lua.create_function(move |_, (combo_idx, slot_idx, key_or_id, lv): (u32, u32, Value, Option<u8>)| {
                let mut st = s.lock().unwrap();
                let sid = match key_or_id {
                    Value::Integer(n) => n as i32,
                    Value::String(k) => {
                        let key = normalize_key(&k.to_str().map(|x| x.to_string()).unwrap_or_default());
                        *st.specs_tech.get(&key).ok_or_else(|| mlua::Error::RuntimeError(format!("unknown skill {}", key)))? as i32
                    }
                    _ => return Err(mlua::Error::RuntimeError("expected skill id or key".into())),
                };
                if combo_idx < 6 && slot_idx < 6 && valid_ptr(st.mem.save_ptr) {
                    let base = st.mem.save_ptr + 0x1B0 + combo_idx * 0x24;
                    st.mem.pending_writes.push(WriteOp::U32(base + slot_idx * 4, sid as u32));
                    st.mem.pending_writes.push(WriteOp::U8(base + 0x18 + slot_idx, lv.unwrap_or(1)));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            tech.set("set_max_slots", self.lua.create_function(move |_, (combo_idx, slots): (u32, u32)| {
                let mut st = s.lock().unwrap();
                if combo_idx < 6 && valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x1B0 + combo_idx * 0x24 + 0x20;
                    st.mem.pending_writes.push(WriteOp::U32(a, slots.clamp(1, 6)));
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Technique", tech).map_err(|e| e.to_string())?;

        let rou = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            rou.set("id", self.lua.create_function(move |_, key: String| {
                Ok(s.lock().unwrap().specs_roulette.get(&normalize_key(&key)).copied())
            }).unwrap()).unwrap();
            let s = st.clone();
            rou.set("unlock_all", self.lua.create_function(move |_, ()| {
                let mut st = s.lock().unwrap();
                if valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x130;
                    st.mem.pending_writes.push(WriteOp::U32(a, 0xFFFF_FFFF));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            rou.set("equip", self.lua.create_function(move |_, (slot_idx, reel_id): (u32, u8)| {
                let mut st = s.lock().unwrap();
                if slot_idx < 10 && valid_ptr(st.mem.save_ptr) {
                    let a = st.mem.save_ptr + 0x98 + slot_idx;
                    st.mem.pending_writes.push(WriteOp::U8(a, reel_id));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            rou.set("set_entry", self.lua.create_function(move |_, (rid, price, orbs, shop): (u32, Option<u32>, Option<u32>, Option<u32>)| {
                let mut st = s.lock().unwrap();
                let base = ee::GHMODS_TABLES + rid * 20;
                if let Some(p) = price {
                    st.mem.pending_writes.push(WriteOp::U32(base + 12, p));
                }
                if orbs.is_some() || shop.is_some() {
                    if let Ok(cur) = st.pine.read_u32(base + 16) {
                        let o = orbs.unwrap_or((cur >> 8) & 0xFF) & 0xFF;
                        let sh = shop.unwrap_or(cur & 0xFF) & 0xFF;
                        st.mem.pending_writes.push(WriteOp::U32(base + 16, (o << 8) | sh));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("Roulette", rou).map_err(|e| e.to_string())?;

        // ---- GHMODS.AI (Generic Faction, Target Override & Behavior Controller) ----
        let ai = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            ai.set("set_faction", self.lua.create_function(move |_, (ptr, faction): (u32, String)| {
                if valid_ptr(ptr) {
                    let tag = parse_faction_tag(&faction);
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.faction = tag;
                        e.is_ally = tag == FACTION_ALLY;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1624, tag));
                    if tag == 0 {
                        st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1628, 0));
                    }
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            ai.set("get_faction", self.lua.create_function(move |_, ptr: u32| {
                let st = s.lock().unwrap();
                let tag = st.mem.enemies.iter().find(|x| x.ptr == ptr).map(|x| x.faction).unwrap_or(0);
                Ok(faction_name(tag))
            }).unwrap()).unwrap();

            let s = st.clone();
            ai.set("set_target", self.lua.create_function(move |_, (ptr, target_ptr): (u32, Option<u32>)| {
                if valid_ptr(ptr) {
                    let tgt = target_ptr.filter(|&p| valid_ptr(p) && p != ptr).unwrap_or(0);
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.ai_target = tgt;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1628, tgt));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            ai.set("clear_target", self.lua.create_function(move |_, ptr: u32| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.ai_target = 0;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1628, 0));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            ai.set("set_behavior", self.lua.create_function(move |_, (ptr, opts): (u32, Table)| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    let cur = st.mem.enemies.iter().find(|x| x.ptr == ptr).map(|x| x.ai_flags).unwrap_or(0);
                    let mut next = cur;
                    if let Ok(Some(v)) = opts.get::<Option<bool>>("passive") {
                        if v { next |= 1; } else { next &= !1; }
                    }
                    if let Ok(Some(v)) = opts.get::<Option<bool>>("aggressive") {
                        if v { next |= 2; } else { next &= !2; }
                    }
                    if let Ok(Some(v)) = opts.get::<Option<bool>>("no_grab") {
                        if v { next |= 4; } else { next &= !4; }
                    }
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.ai_flags = next;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x162C, next));
                }
                Ok(())
            }).unwrap()).unwrap();

            let s = st.clone();
            ai.set("set_action", self.lua.create_function(move |_, (ptr, act, sub_act): (u32, u8, u8)| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F4, act));
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F5, sub_act));
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F6, 0));
                    st.mem.pending_writes.push(WriteOp::U8(ptr + 0x2F7, 0));
                }
                Ok(())
            }).unwrap()).unwrap();
        }
        gh.set("AI", ai).map_err(|e| e.to_string())?;

        // ---- GHMODS.Ally (Shortcut facade over GHMODS.AI player faction) ----
        let ally = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            ally.set("convert", self.lua.create_function(move |_, ptr: u32| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.faction = FACTION_ALLY;
                        e.is_ally = true;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1624, FACTION_ALLY));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ally.set("restore", self.lua.create_function(move |_, ptr: u32| {
                if valid_ptr(ptr) {
                    let mut st = s.lock().unwrap();
                    if let Some(e) = st.mem.enemies.iter_mut().find(|x| x.ptr == ptr) {
                        e.faction = 0;
                        e.is_ally = false;
                        e.ai_target = 0;
                    }
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1624, 0));
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1628, 0));
                }
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            ally.set("restore_all", self.lua.create_function(move |_, ()| {
                let mut st = s.lock().unwrap();
                let mut ptrs = Vec::new();
                for e in &mut st.mem.enemies {
                    if e.is_ally {
                        e.faction = 0;
                        e.is_ally = false;
                        e.ai_target = 0;
                        ptrs.push(e.ptr);
                    }
                }
                for ptr in &ptrs {
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1624, 0));
                    st.mem.pending_writes.push(WriteOp::U32(ptr + 0x1628, 0));
                }
                Ok(ptrs.len())
            }).unwrap()).unwrap();
            let s = st.clone();
            ally.set("count", self.lua.create_function(move |_, ()| {
                Ok(s.lock().unwrap().mem.enemies.iter().filter(|e| e.is_ally).count())
            }).unwrap()).unwrap();
        }
        gh.set("Ally", ally).map_err(|e| e.to_string())?;

        // ---- GHMODS.Sym (All 10,553 SLUS-21503 Functions & Addresses) ----
        let sym = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            sym.set("count", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().symbol_list.len())).unwrap()).unwrap();
            let s = st.clone();
            sym.set("addr", self.lua.create_function(move |_, name: String| {
                Ok(s.lock().unwrap().symbols.get(&name).map(|e| e.start))
            }).unwrap()).unwrap();
            let s = st.clone();
            sym.set("info", self.lua.create_function(move |lua, name: String| {
                let st = s.lock().unwrap();
                if let Some(e) = st.symbols.get(&name) {
                    let t = lua.create_table()?;
                    t.set("name", e.name.as_str())?;
                    t.set("start", e.start)?;
                    t.set("end", e.end)?;
                    t.set("size", e.size)?;
                    return Ok(Some(t));
                }
                Ok(None)
            }).unwrap()).unwrap();
            let s = st.clone();
            sym.set("find", self.lua.create_function(move |lua, (pat, limit): (String, Option<usize>)| {
                let st = s.lock().unwrap();
                let q = pat.to_ascii_lowercase();
                let cap = limit.unwrap_or(200);
                let out = lua.create_table()?;
                let mut n = 0usize;
                for e in &st.symbol_list {
                    if e.name.to_ascii_lowercase().contains(&q) {
                        n += 1;
                        let t = lua.create_table()?;
                        t.set("name", e.name.as_str())?;
                        t.set("start", e.start)?;
                        t.set("end", e.end)?;
                        t.set("size", e.size)?;
                        out.set(n, t)?;
                        if cap > 0 && n >= cap { break; }
                    }
                }
                Ok(out)
            }).unwrap()).unwrap();
            let sym_mt = self.lua.create_table().map_err(|e| e.to_string())?;
            let s = st.clone();
            sym_mt.set("__index", self.lua.create_function(move |_, (_tbl, key): (Table, String)| {
                Ok(s.lock().unwrap().symbols.get(&key).map(|e| e.start))
            }).unwrap()).unwrap();
            let _ = sym.set_metatable(Some(sym_mt));
        }
        gh.set("Sym", sym).map_err(|e| e.to_string())?;

        // ---- GHMODS.Fn (Wrap & Invoke/Patch ALL 10,553 Functions via In-Guest MIPS RPC Mailbox) ----
        let fn_tbl = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let resolve_addr = |st: &SharedState, target: Value| -> mlua::Result<u32> {
                match target {
                    Value::Integer(n) => Ok(n as u32),
                    Value::Number(n) => Ok(n as u32),
                    Value::String(k) => {
                        let name = k.to_str()?.to_string();
                        st.symbols.get(&name).map(|e| e.start)
                            .ok_or_else(|| mlua::Error::RuntimeError(format!("unknown symbol '{}'", name)))
                    }
                    _ => Err(mlua::Error::RuntimeError("expected function name or address".into())),
                }
            };
            let s = st.clone();
            fn_tbl.set("call", self.lua.create_function(move |_, args: mlua::Variadic<Value>| {
                let target = args.first().cloned().ok_or_else(|| mlua::Error::RuntimeError("Fn.call needs target".into()))?;
                let get_u32 = |i: usize| -> u32 {
                    match args.get(i) {
                        Some(Value::Integer(n)) => *n as u32,
                        Some(Value::Number(f)) => *f as u32,
                        _ => 0,
                    }
                };
                let get_f32 = |i: usize| -> f32 {
                    match args.get(i) {
                        Some(Value::Number(f)) => *f as f32,
                        Some(Value::Integer(n)) => *n as f32,
                        _ => 0.0,
                    }
                };
                {
                    let mut st = s.lock().unwrap();
                    let va = resolve_addr(&st, target)?;
                    if !valid_ptr(va) {
                        return Err(mlua::Error::RuntimeError(format!("invalid fn addr 0x{:08X}", va)));
                    }
                    let mut b = PineBatch::new();
                    b.write_u32(ee::GHMODS_CMD + 0x04, va);
                    b.write_u32(ee::GHMODS_CMD + 0x08, get_u32(1));
                    b.write_u32(ee::GHMODS_CMD + 0x0C, get_u32(2));
                    b.write_u32(ee::GHMODS_CMD + 0x10, get_u32(3));
                    b.write_u32(ee::GHMODS_CMD + 0x14, get_u32(4));
                    b.write_u32(ee::GHMODS_CMD + 0x20, get_f32(5).to_bits());
                    b.write_u32(ee::GHMODS_CMD + 0x24, get_f32(6).to_bits());
                    b.write_u32(ee::GHMODS_CMD + 0x28, get_f32(7).to_bits());
                    b.write_u32(ee::GHMODS_CMD + 0x2C, get_f32(8).to_bits());
                    b.write_u32(ee::GHMODS_CMD + 0x00, 1);
                    st.pine.exec(&b).map_err(mlua::Error::RuntimeError)?;
                }
                for _ in 0..40 {
                    let done = {
                        let mut st = s.lock().unwrap();
                        if let Ok(buf) = st.pine.read_bytes(ee::GHMODS_CMD, 0x34) {
                            if rd_u32(&buf, 0) == 2 {
                                let v0 = rd_u32(&buf, 0x18);
                                let v1 = rd_u32(&buf, 0x1C);
                                let f0 = rd_f32(&buf, 0x30);
                                let _ = st.pine.write_u32(ee::GHMODS_CMD, 0);
                                Some((v0, v1, f0))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some(res) = done {
                        return Ok(res);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(mlua::Error::RuntimeError("RPC timeout waiting for GHMODS_CMD".into()))
            }).unwrap()).unwrap();
            let s = st.clone();
            fn_tbl.set("nop", self.lua.create_function(move |_, target: Value| {
                let mut st = s.lock().unwrap();
                let va = resolve_addr(&st, target)?;
                for off in [0u32, 4] {
                    if !st.mem.patched_words.contains_key(&(va + off)) {
                        if let Ok(orig) = st.pine.read_u32(va + off) {
                            st.mem.patched_words.insert(va + off, orig);
                        }
                    }
                }
                st.mem.pending_writes.push(WriteOp::U32(va, 0x03E0_0008));
                st.mem.pending_writes.push(WriteOp::U32(va + 4, 0));
                st.mem.need_flush_cache = true;
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            fn_tbl.set("force_return", self.lua.create_function(move |_, (target, val): (Value, i32)| {
                let mut st = s.lock().unwrap();
                let va = resolve_addr(&st, target)?;
                let imm = (val as i16) as u16 as u32;
                for off in [0u32, 4] {
                    if !st.mem.patched_words.contains_key(&(va + off)) {
                        if let Ok(orig) = st.pine.read_u32(va + off) {
                            st.mem.patched_words.insert(va + off, orig);
                        }
                    }
                }
                st.mem.pending_writes.push(WriteOp::U32(va, 0x03E0_0008));
                st.mem.pending_writes.push(WriteOp::U32(va + 4, 0x2402_0000 | imm));
                st.mem.need_flush_cache = true;
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            fn_tbl.set("restore", self.lua.create_function(move |_, target: Value| {
                let mut st = s.lock().unwrap();
                let va = resolve_addr(&st, target)?;
                let mut changed = false;
                for off in [0u32, 4] {
                    if let Some(orig) = st.mem.patched_words.remove(&(va + off)) {
                        st.mem.pending_writes.push(WriteOp::U32(va + off, orig));
                        changed = true;
                    }
                }
                if changed {
                    st.mem.need_flush_cache = true;
                }
                Ok(())
            }).unwrap()).unwrap();

            let fn_mt = self.lua.create_table().map_err(|e| e.to_string())?;
            let s = st.clone();
            fn_mt.set("__index", self.lua.create_function(move |lua, (tbl, key): (Table, String)| {
                let va = {
                    let st = s.lock().unwrap();
                    st.symbols.get(&key).map(|e| e.start)
                };
                if let Some(addr) = va {
                    let call_fn: Function = tbl.get("call")?;
                    let wrapper = lua.create_function(move |_, args: mlua::Variadic<Value>| {
                        let mut call_args = mlua::MultiValue::new();
                        call_args.push_back(Value::Integer(addr as i64));
                        for v in args {
                            call_args.push_back(v);
                        }
                        call_fn.call::<(u32, u32, f32)>(call_args)
                    })?;
                    return Ok(Some(wrapper));
                }
                Ok(None)
            }).unwrap()).unwrap();
            let _ = fn_tbl.set_metatable(Some(fn_mt));
        }
        gh.set("Fn", fn_tbl).map_err(|e| e.to_string())?;

        // ---- GHMODS.Mod (per-mod persistent JSON/KV config & sandboxed file loader) ----
        let json_to_lua = |lua: &Lua, val: &JsonVal| -> mlua::Result<Value> {
            fn conv(lua: &Lua, v: &JsonVal) -> mlua::Result<Value> {
                match v {
                    JsonVal::Null => Ok(Value::Nil),
                    JsonVal::Bool(b) => Ok(Value::Boolean(*b)),
                    JsonVal::Int(n) => Ok(Value::Integer(*n)),
                    JsonVal::Float(f) => Ok(Value::Number(*f)),
                    JsonVal::Str(s) => Ok(Value::String(lua.create_string(s)?)),
                    JsonVal::Arr(a) => {
                        let t = lua.create_table()?;
                        for (i, item) in a.iter().enumerate() {
                            t.set(i + 1, conv(lua, item)?)?;
                        }
                        Ok(Value::Table(t))
                    }
                    JsonVal::Obj(m) => {
                        let t = lua.create_table()?;
                        for (k, item) in m {
                            t.set(k.as_str(), conv(lua, item)?)?;
                        }
                        Ok(Value::Table(t))
                    }
                }
            }
            conv(lua, val)
        };
        let _ = json_to_lua;

        fn lua_to_json(v: Value) -> JsonVal {
            match v {
                Value::Nil => JsonVal::Null,
                Value::Boolean(b) => JsonVal::Bool(b),
                Value::Integer(n) => JsonVal::Int(n),
                Value::Number(f) => JsonVal::Float(f),
                Value::String(s) => JsonVal::Str(s.to_str().map(|x| x.to_string()).unwrap_or_default()),
                Value::Table(t) => {
                    let mut is_arr = true;
                    let mut max_idx = 0usize;
                    let mut count = 0usize;
                    for pair in t.clone().pairs::<Value, Value>().flatten() {
                        count += 1;
                        if let Value::Integer(n) = pair.0 {
                            if n >= 1 {
                                max_idx = max_idx.max(n as usize);
                                continue;
                            }
                        }
                        is_arr = false;
                        break;
                    }
                    if is_arr && count > 0 && max_idx == count {
                        let mut arr = Vec::with_capacity(count);
                        for i in 1..=count {
                            arr.push(lua_to_json(t.get(i).unwrap_or(Value::Nil)));
                        }
                        JsonVal::Arr(arr)
                    } else {
                        let mut map = BTreeMap::new();
                        for (k, val) in t.pairs::<Value, Value>().flatten() {
                            let ks = match k {
                                Value::String(s) => s.to_str().map(|x| x.to_string()).unwrap_or_default(),
                                Value::Integer(n) => n.to_string(),
                                _ => continue,
                            };
                            map.insert(ks, lua_to_json(val));
                        }
                        JsonVal::Obj(map)
                    }
                }
                _ => JsonVal::Null,
            }
        }

        let mod_tbl = self.lua.create_table().map_err(|e| e.to_string())?;
        {
            let s = st.clone();
            mod_tbl.set("current_id", self.lua.create_function(move |_, ()| Ok(s.lock().unwrap().current_mod_id.clone())).unwrap()).unwrap();
            let s = st.clone();
            mod_tbl.set("_save_value_for", self.lua.create_function(move |_, (mid, k, v): (String, String, String)| {
                let st = s.lock().unwrap();
                let dir = st.mods_dir.join(if mid.is_empty() { &st.current_mod_id } else { &mid });
                let path = dir.join("config.kv");
                let mut map = BTreeMap::new();
                if let Ok(txt) = fs::read_to_string(&path) {
                    for line in txt.lines() {
                        if let Some((ek, ev)) = line.split_once('=') {
                            map.insert(ek.to_string(), ev.to_string());
                        }
                    }
                }
                map.insert(k, v);
                let body: String = map.iter().map(|(a, b)| format!("{}={}\n", a, b)).collect();
                let _ = fs::write(path, body);
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mod_tbl.set("_load_value_for", self.lua.create_function(move |_, (mid, k, default): (String, String, Option<String>)| {
                let st = s.lock().unwrap();
                let dir = st.mods_dir.join(if mid.is_empty() { &st.current_mod_id } else { &mid });
                let path = dir.join("config.kv");
                if let Ok(txt) = fs::read_to_string(path) {
                    for line in txt.lines() {
                        if let Some((ek, ev)) = line.split_once('=') {
                            if ek == k { return Ok(Some(ev.to_string())); }
                        }
                    }
                }
                Ok(default)
            }).unwrap()).unwrap();
            let s = st.clone();
            mod_tbl.set("_read_config_for", self.lua.create_function(move |lua, mid: String| {
                let path = {
                    let st = s.lock().unwrap();
                    st.mods_dir.join(&mid).join("config.json")
                };
                if let Ok(txt) = fs::read_to_string(&path) {
                    if let Ok(val) = parse_json(&txt) {
                        fn conv(lua: &Lua, v: &JsonVal) -> mlua::Result<Value> {
                            match v {
                                JsonVal::Null => Ok(Value::Nil),
                                JsonVal::Bool(b) => Ok(Value::Boolean(*b)),
                                JsonVal::Int(n) => Ok(Value::Integer(*n)),
                                JsonVal::Float(f) => Ok(Value::Number(*f)),
                                JsonVal::Str(s) => Ok(Value::String(lua.create_string(s)?)),
                                JsonVal::Arr(a) => {
                                    let t = lua.create_table()?;
                                    for (i, item) in a.iter().enumerate() { t.set(i + 1, conv(lua, item)?)?; }
                                    Ok(Value::Table(t))
                                }
                                JsonVal::Obj(m) => {
                                    let t = lua.create_table()?;
                                    for (k, item) in m { t.set(k.as_str(), conv(lua, item)?)?; }
                                    Ok(Value::Table(t))
                                }
                            }
                        }
                        if let Ok(Value::Table(tbl)) = conv(lua, &val) {
                            return Ok(tbl);
                        }
                    }
                }
                lua.create_table()
            }).unwrap()).unwrap();
            let s = st.clone();
            mod_tbl.set("_write_config_for", self.lua.create_function(move |_, (mid, tbl): (String, Table)| {
                let path = {
                    let st = s.lock().unwrap();
                    st.mods_dir.join(&mid).join("config.json")
                };
                let json = lua_to_json(Value::Table(tbl)).to_pretty_json();
                fs::write(&path, json).map_err(|e| mlua::Error::runtime(format!("save config: {}", e)))?;
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mod_tbl.set("_load_file_for", self.lua.create_function(move |lua, (mid, rel, env): (String, String, Option<Table>)| {
                let p = std::path::Path::new(&rel);
                if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_))) {
                    return Err(mlua::Error::runtime("load_file: path must stay inside mod folder"));
                }
                let full = {
                    let st = s.lock().unwrap();
                    let dir = if mid.is_empty() { st.current_mod_dir.clone() } else { st.mods_dir.join(&mid) };
                    dir.join(p)
                };
                let src = fs::read_to_string(&full)
                    .map_err(|e| mlua::Error::runtime(format!("load_file({}): {}", rel, e)))?;
                let mut chunk = lua
                    .load(src.trim_start_matches('\u{FEFF}'))
                    .set_name(format!("@{}/{}", mid, rel));
                if let Some(e) = env {
                    chunk = chunk.set_environment(e);
                }
                chunk.eval::<mlua::MultiValue>()
            }).unwrap()).unwrap();
            mod_tbl.set("_btn_mask", self.lua.create_function(|_, btn: String| Ok(btn_mask(&btn))).unwrap()).unwrap();
            let s = st.clone();
            mod_tbl.set("save_value", self.lua.create_function(move |_, (k, v): (String, String)| {
                let st = s.lock().unwrap();
                let path = st.mods_dir.join(&st.current_mod_id).join("config.kv");
                let mut map = BTreeMap::new();
                if let Ok(txt) = fs::read_to_string(&path) {
                    for line in txt.lines() {
                        if let Some((ek, ev)) = line.split_once('=') { map.insert(ek.to_string(), ev.to_string()); }
                    }
                }
                map.insert(k, v);
                let body: String = map.iter().map(|(a, b)| format!("{}={}\n", a, b)).collect();
                let _ = fs::write(path, body);
                Ok(())
            }).unwrap()).unwrap();
            let s = st.clone();
            mod_tbl.set("load_value", self.lua.create_function(move |_, (k, default): (String, Option<String>)| {
                let st = s.lock().unwrap();
                let path = st.mods_dir.join(&st.current_mod_id).join("config.kv");
                if let Ok(txt) = fs::read_to_string(path) {
                    for line in txt.lines() {
                        if let Some((ek, ev)) = line.split_once('=') {
                            if ek == k { return Ok(Some(ev.to_string())); }
                        }
                    }
                }
                Ok(default)
            }).unwrap()).unwrap();
        }
        gh.set("Mod", mod_tbl).map_err(|e| e.to_string())?;

        let hk = self.lua.create_table().map_err(|e| e.to_string())?;
        gh.set("Hook", hk).map_err(|e| e.to_string())?;
        g.set("GHMODS", gh).map_err(|e| e.to_string())?;

        // Declarative Mod Framework Bootstrap:
        // - Per-mod sandboxed environment with persistent `GHMODS.current_mod` & `MOD`
        // - Callable declarative registries: `GHMODS.Perk`, `GHMODS.Technique`, `GHMODS.Roulette`,
        //   `GHMODS.Keybind`, `GHMODS.HUD`, `GHMODS.Localization`, `take_ownership`
        // - Dynamic hooks with `:remove()` handles & exact `mod_id` attribution
        // - Unified composable `calculate(self, ctx)` pipeline across all mods
        self.lua.load(r##"
            local base_loaded = {}
            if type(package) == "table" and type(package.loaded) == "table" then
                for k, _ in pairs(package.loaded) do base_loaded[k] = true end
            end

            local state = {}
            local function init_state()
                state = {
                    mods = {},
                    mod_order = {},
                    hooks = {
                        init = {}, frame = {}, room_change = {}, key_press = {}, key_release = {},
                        overlay_load = {}, enemy_spawn = {}, enemy_death = {}, enemy_dizzy = {},
                        player_hit = {}, player_heal = {}, player_death = {}, enemy_hit = {},
                        attack = {}, room_clear = {}, tension_full = {}, calculate = {},
                    },
                    perks = {},
                    perk_order = {},
                    techniques = {},
                    technique_order = {},
                    roulettes = {},
                    roulette_order = {},
                    keybinds = {},
                    huds = {},
                    rules = {},
                    rule_order = {},
                    timers = {},
                    custom_events = {},
                    statuses = {},
                    loc = {},
                    lang = "en-us",
                    calc_speed_was_active = false,
                    calc_god_free_was_active = false,
                    calc_muteki_was_active = false,
                    calc_gravity_was_active = false,
                }
                GHMODS.Mods = state.mods
                GHMODS.Perks = state.perks
                GHMODS.Techniques = state.techniques
                GHMODS.Roulettes = state.roulettes
                GHMODS.Keybinds = state.keybinds
                GHMODS.HUDs = state.huds
                GHMODS.Rules = state.rules
            end
            init_state()

            -- Math & Spatial Helpers
            GHMODS.Math = {
                clamp = function(v, lo, hi)
                    if v < lo then return lo elseif v > hi then return hi else return v end
                end,
                lerp = function(a, b, t) return a + (b - a) * t end,
                dist = function(x1, y1, z1, x2, y2, z2)
                    local dx, dy, dz = (x2 or 0) - (x1 or 0), (y2 or 0) - (y1 or 0), (z2 or 0) - (z1 or 0)
                    return math.sqrt(dx * dx + dy * dy + dz * dz)
                end,
                dist2d = function(x1, z1, x2, z2)
                    local dx, dz = (x2 or 0) - (x1 or 0), (z2 or 0) - (z1 or 0)
                    return math.sqrt(dx * dx + dz * dz)
                end,
                angle_between = function(x1, z1, x2, z2)
                    return math.atan((x2 or 0) - (x1 or 0), (z2 or 0) - (z1 or 0))
                end,
                chance = function(p) return math.random() < (p or 0) end,
            }

            -- High-level Enemy & AI batch helpers (zero extra IPC overhead over cached get_all)
            local function match_enemy_opts(e, opts)
                if not opts then return true end
                if opts.exclude_ally and e.is_ally then return false end
                if opts.only_ally and not e.is_ally then return false end
                if opts.only_ffa and not e.is_ffa then return false end
                if opts.only_demon and not e.is_demon_host then return false end
                if opts.exclude_dizzy and e.is_dizzy then return false end
                if opts.max_dist and e.distance > opts.max_dist then return false end
                if opts.min_hp and e.hp < opts.min_hp then return false end
                if opts.max_hp and e.hp > opts.max_hp then return false end
                if opts.faction and e.faction ~= opts.faction then return false end
                if type(opts.filter) == "function" and not opts.filter(e) then return false end
                return true
            end

            function GHMODS.Enemy.for_each(fn, opts)
                if type(fn) ~= "function" then return 0 end
                local n = 0
                for _, e in ipairs(GHMODS.Enemy.get_all()) do
                    if match_enemy_opts(e, opts) then
                        n = n + 1
                        fn(e)
                    end
                end
                return n
            end

            function GHMODS.Enemy.get_nearest(opts)
                local best, best_d = nil, 1e30
                for _, e in ipairs(GHMODS.Enemy.get_all()) do
                    if match_enemy_opts(e, opts) and e.distance < best_d then
                        best, best_d = e, e.distance
                    end
                end
                return best
            end

            function GHMODS.Enemy.get_in_radius(x, y, z, radius, opts)
                local r2 = (radius or 0) * (radius or 0)
                local out = {}
                for _, e in ipairs(GHMODS.Enemy.get_all()) do
                    if match_enemy_opts(e, opts) then
                        local dx, dy, dz = e.x - x, e.y - y, e.z - z
                        if (dx * dx + dy * dy + dz * dz) <= r2 then
                            out[#out + 1] = e
                        end
                    end
                end
                return out
            end

            function GHMODS.Enemy.damage_all(amount, opts)
                return GHMODS.Enemy.for_each(function(e) GHMODS.Enemy.damage(e.ptr, amount) end, opts)
            end

            function GHMODS.Enemy.dizzy_all(val, opts)
                local v = val or 200
                return GHMODS.Enemy.for_each(function(e) GHMODS.Enemy.set_dizzy(e.ptr, v) end, opts)
            end

            function GHMODS.Enemy.kill_all(opts)
                return GHMODS.Enemy.for_each(function(e) GHMODS.Enemy.kill(e.ptr) end, opts)
            end

            function GHMODS.Enemy.teleport_to_player(ptr, dist, y_offset)
                local px, py, pz = GHMODS.Player.get_pos()
                local rot = GHMODS.Player.get_rot()
                local d = dist or 2.5
                GHMODS.Enemy.set_pos(ptr, px + math.sin(rot) * d, py + (y_offset or 0), pz + math.cos(rot) * d)
            end

            function GHMODS.Enemy.push(ptr, dx, dy, dz)
                local e = GHMODS.Enemy.get_by_ptr(ptr)
                if e then
                    GHMODS.Enemy.set_pos(ptr, e.x + (dx or 0), e.y + (dy or 0), e.z + (dz or 0))
                end
            end

            function GHMODS.AI.set_all_faction(faction, opts)
                return GHMODS.Enemy.for_each(function(e) GHMODS.AI.set_faction(e.ptr, faction) end, opts)
            end

            function GHMODS.AI.set_all_behavior(behavior_opts, filter_opts)
                return GHMODS.Enemy.for_each(function(e) GHMODS.AI.set_behavior(e.ptr, behavior_opts) end, filter_opts)
            end

            function __ghmods_reset()
                if type(package) == "table" and type(package.loaded) == "table" then
                    for k, _ in pairs(package.loaded) do
                        if not base_loaded[k] then package.loaded[k] = nil end
                    end
                end
                init_state()
            end

            local function make_key(mod, key)
                if type(key) ~= "string" or key == "" then error("object registration requires non-empty 'key'") end
                if mod and mod.prefix and mod.prefix ~= "" then
                    local p = mod.prefix .. "_"
                    if key:sub(1, #p) == p then return key end
                    return p .. key
                end
                return key
            end

            local function add_hook(bucket, mod_id, fn, extra)
                if type(fn) ~= "function" then error("hook callback must be a function") end
                local entry = { mod_id = mod_id or "global", fn = fn, active = true }
                if extra then for k, v in pairs(extra) do entry[k] = v end end
                local list = state.hooks[bucket]
                list[#list + 1] = entry
                return {
                    remove = function() entry.active = false end,
                    is_active = function() return entry.active end,
                }
            end

            local function register_perk(mod, def)
                if type(def) ~= "table" then error("GHMODS.Perk expects a table") end
                local raw_key = def.key or def.id
                local full_key = make_key(mod, raw_key)
                local mod_id = (mod and mod.id) or "global"
                def.key = full_key
                def.id = full_key
                def.mod_id = mod_id
                def.mod = mod
                def.name = def.name or (def.loc_txt and def.loc_txt.name) or raw_key
                def.description = def.description or (def.loc_txt and def.loc_txt.text) or ""
                def.config = def.config or {}
                if def.active == nil then def.active = false end
                if not state.perks[full_key] then
                    state.perk_order[#state.perk_order + 1] = full_key
                end
                state.perks[full_key] = def
                GHMODS.Powerup.register({
                    id = full_key,
                    mod_id = mod_id,
                    name = def.name,
                    description = def.description,
                    active = def.active,
                    regen_hp = def.regen_hp or def.config.regen_hp or 0,
                    attack_speed = def.attack_speed or def.config.attack_speed or 1.0,
                    god_free = def.god_free or def.config.god_free or false,
                    zero_gravity = def.zero_gravity or def.config.zero_gravity or false,
                    no_clip = def.no_clip or def.config.no_clip or false,
                })
                return def
            end

            local function register_technique(mod, def)
                if type(def) ~= "table" then error("GHMODS.Technique expects a table") end
                local raw_key = def.key or def.id
                local full_key = make_key(mod, raw_key)
                def.key = full_key
                def.mod_id = (mod and mod.id) or "global"
                def.mod = mod
                def.config = def.config or {}
                if def.skill_id == nil then
                    def.skill_id = GHMODS.Technique.id(full_key) or (def.base and GHMODS.Technique.id(def.base))
                end
                if not state.techniques[full_key] then
                    state.technique_order[#state.technique_order + 1] = full_key
                end
                state.techniques[full_key] = def
                return def
            end

            local function register_roulette(mod, def)
                if type(def) ~= "table" then error("GHMODS.Roulette expects a table") end
                local raw_key = def.key or def.id
                local full_key = make_key(mod, raw_key)
                def.key = full_key
                def.mod_id = (mod and mod.id) or "global"
                def.mod = mod
                def.config = def.config or {}
                local rid = def.roulette_id or GHMODS.Roulette.id(full_key) or (def.base and GHMODS.Roulette.id(def.base))
                def.roulette_id = rid
                if rid and (def.price or def.orbs or def.shop_flag) then
                    GHMODS.Roulette.set_entry(rid, def.price, def.orbs, def.shop_flag)
                end
                if not state.roulettes[full_key] then
                    state.roulette_order[#state.roulette_order + 1] = full_key
                end
                state.roulettes[full_key] = def
                return def
            end

            local function register_keybind(mod, def)
                if type(def) ~= "table" then error("GHMODS.Keybind expects a table") end
                local full_key = make_key(mod, def.key or def.button)
                local mask = GHMODS.Mod._btn_mask(def.button or "")
                def.key = full_key
                def.mod_id = (mod and mod.id) or "global"
                def.mod = mod
                def.mask = mask
                def.active = (def.active ~= false)
                state.keybinds[full_key] = def
                return {
                    key = full_key,
                    def = def,
                    remove = function() def.active = false end,
                }
            end

            local function register_hud(mod, def)
                if type(def) ~= "table" then error("GHMODS.HUD expects a table") end
                local full_key = make_key(mod, def.key)
                def.key = full_key
                def.mod_id = (mod and mod.id) or "global"
                def.mod = mod
                def.z = def.z or 0
                def.active = (def.active ~= false)
                state.huds[full_key] = def
                return {
                    key = full_key,
                    def = def,
                    remove = function() def.active = false end,
                }
            end

            local function register_loc(mod, tbl)
                if type(tbl) ~= "table" then return end
                for lang, entries in pairs(tbl) do
                    if type(entries) == "table" then
                        state.loc[lang] = state.loc[lang] or {}
                        for k, v in pairs(entries) do
                            state.loc[lang][k] = v
                        end
                    else
                        state.loc[state.lang] = state.loc[state.lang] or {}
                        state.loc[state.lang][lang] = entries
                    end
                end
            end

            function GHMODS.loc(key, vars_or_fallback)
                local dict = state.loc[state.lang] or state.loc["en-us"]
                local text = dict and dict[key]
                if not text then
                    if type(vars_or_fallback) == "string" then return vars_or_fallback end
                    return key
                end
                if type(vars_or_fallback) == "table" then
                    return (text:gsub("{([%w_]+)}", function(k)
                        local v = vars_or_fallback[k]
                        return v ~= nil and tostring(v) or ("{" .. k .. "}")
                    end))
                end
                return text
            end

            function GHMODS.take_ownership(kind, key, patch)
                if type(patch) ~= "table" then error("take_ownership expects a patch table") end
                local target_tbl = (kind == "perk" and state.perks)
                    or (kind == "technique" and state.techniques)
                    or (kind == "roulette" and state.roulettes)
                    or (kind == "hud" and state.huds)
                if not target_tbl then error("take_ownership: unknown kind '" .. tostring(kind) .. "'") end
                local obj = target_tbl[key]
                if not obj then
                    obj = { key = key, config = {} }
                    target_tbl[key] = obj
                    if kind == "technique" then
                        obj.skill_id = GHMODS.Technique.id(key)
                        state.technique_order[#state.technique_order + 1] = key
                    elseif kind == "roulette" then
                        obj.roulette_id = GHMODS.Roulette.id(key)
                        state.roulette_order[#state.roulette_order + 1] = key
                    elseif kind == "perk" then
                        state.perk_order[#state.perk_order + 1] = key
                    end
                end
                for k, v in pairs(patch) do
                    if k == "config" and type(v) == "table" and type(obj.config) == "table" then
                        for ck, cv in pairs(v) do obj.config[ck] = cv end
                    else
                        obj[k] = v
                    end
                end
                if kind == "roulette" and obj.roulette_id and (patch.price or patch.orbs or patch.shop_flag) then
                    GHMODS.Roulette.set_entry(obj.roulette_id, patch.price, patch.orbs, patch.shop_flag)
                end
                return obj
            end

            GHMODS.Technique.take_ownership = function(key, patch) return GHMODS.take_ownership("technique", key, patch) end
            GHMODS.Roulette.take_ownership = function(key, patch) return GHMODS.take_ownership("roulette", key, patch) end

            local function register_rule(mod, def)
                if type(def) ~= "table" then error("GHMODS.Rule expects a table") end
                local raw_key = def.key or def.id
                local full_key = make_key(mod, raw_key)
                local mod_id = (mod and mod.id) or "global"
                def.key = full_key
                def.mod_id = mod_id
                def.mod = mod
                def.trigger = def.trigger or "frame"
                def.cooldown = tonumber(def.cooldown) or 0
                def.cooldown_rem = 0
                def.once_per_room = def.once_per_room == true
                def.fired_room = nil
                def.allow_in_menu = def.allow_in_menu == true
                if def.active == nil then def.active = true end
                function def:enable() self.active = true end
                function def:disable() self.active = false end
                function def:remove() self.active = false; state.rules[full_key] = nil end
                if not state.rules[full_key] then
                    state.rule_order[#state.rule_order + 1] = full_key
                end
                state.rules[full_key] = def
                return def
            end

            local function make_timer_proxy(mod_id)
                local function add_timer(interval, fn, repeating, opts)
                    if type(fn) ~= "function" then error("GHMODS.Timer callback must be a function") end
                    local sec = math.max(0.0, tonumber(interval) or 0.0)
                    local t = {
                        mod_id = mod_id,
                        fn = fn,
                        interval = sec,
                        remaining = sec,
                        repeating = repeating,
                        ignore_pause = opts and opts.ignore_pause == true,
                        paused = false,
                        active = true,
                    }
                    state.timers[#state.timers + 1] = t
                    return {
                        cancel = function() t.active = false end,
                        pause = function() t.paused = true end,
                        resume = function() t.paused = false end,
                        is_active = function() return t.active end,
                    }
                end
                return {
                    after = function(sec, fn, opts) return add_timer(sec, fn, false, opts) end,
                    every = function(sec, fn, opts) return add_timer(sec, fn, true, opts) end,
                    cancel_all = function()
                        for i = 1, #state.timers do
                            if state.timers[i].mod_id == mod_id then
                                state.timers[i].active = false
                            end
                        end
                    end,
                }
            end

            local function make_event_proxy(mod_id)
                local function sub(name, fn, once)
                    if type(name) ~= "string" or name == "" then error("GHMODS.Event name must be non-empty string") end
                    if type(fn) ~= "function" then error("GHMODS.Event callback must be a function") end
                    local list = state.custom_events[name]
                    if not list then list = {}; state.custom_events[name] = list end
                    local entry = { mod_id = mod_id, fn = fn, once = once, active = true }
                    list[#list + 1] = entry
                    return {
                        remove = function() entry.active = false end,
                        is_active = function() return entry.active end,
                    }
                end
                return {
                    on = function(name, fn) return sub(name, fn, false) end,
                    once = function(name, fn) return sub(name, fn, true) end,
                    emit = function(name, ...)
                        local list = state.custom_events[name]
                        if not list then return 0 end
                        local count = 0
                        for i = 1, #list do
                            local e = list[i]
                            if e.active then
                                if e.once then e.active = false end
                                count = count + 1
                                local ok, err = pcall(e.fn, ...)
                                if not ok then
                                    GHMODS.Log._push_for(e.mod_id or "mod", "ERROR", "Event(" .. tostring(name) .. "): " .. tostring(err))
                                end
                            end
                        end
                        return count
                    end,
                }
            end

            local function make_status_proxy(mod_id)
                local function norm_target(t)
                    if t == nil or t == "player" then return "player" end
                    return t
                end
                return {
                    apply = function(target, id, def)
                        local tk = norm_target(target)
                        if type(id) ~= "string" or id == "" then error("GHMODS.Status id must be non-empty string") end
                        def = type(def) == "table" and def or {}
                        local bucket = state.statuses[tk]
                        if not bucket then bucket = {}; state.statuses[tk] = bucket end
                        local prev = bucket[id]
                        local dur = def.duration and math.max(0, tonumber(def.duration) or 0) or nil
                        local st_obj = {
                            id = id,
                            target = tk,
                            mod_id = mod_id,
                            duration = dur,
                            remaining = dur,
                            tick = def.tick and math.max(0.01, tonumber(def.tick) or 1.0) or nil,
                            tick_accum = 0.0,
                            persist_room = def.persist_room == true,
                            stacks = def.stacks or (prev and (prev.stacks + 1) or 1),
                            data = def.data or (prev and prev.data) or {},
                            on_apply = def.on_apply,
                            on_tick = def.on_tick,
                            on_expire = def.on_expire,
                            on_remove = def.on_remove,
                        }
                        bucket[id] = st_obj
                        if type(st_obj.on_apply) == "function" then
                            local ok, err = pcall(st_obj.on_apply, st_obj)
                            if not ok then
                                GHMODS.Log._push_for(mod_id, "ERROR", "Status(" .. id .. ").on_apply: " .. tostring(err))
                            end
                        end
                        return st_obj
                    end,
                    has = function(target, id)
                        local b = state.statuses[norm_target(target)]
                        return b ~= nil and b[id] ~= nil
                    end,
                    get = function(target, id)
                        local b = state.statuses[norm_target(target)]
                        return b and b[id] or nil
                    end,
                    get_all = function(target)
                        return state.statuses[norm_target(target)] or {}
                    end,
                    remove = function(target, id)
                        local tk = norm_target(target)
                        local b = state.statuses[tk]
                        if b and b[id] then
                            local s = b[id]
                            b[id] = nil
                            if type(s.on_remove) == "function" then
                                local ok, err = pcall(s.on_remove, s)
                                if not ok then
                                    GHMODS.Log._push_for(s.mod_id or mod_id, "ERROR", "Status(" .. id .. ").on_remove: " .. tostring(err))
                                end
                            end
                        end
                    end,
                    clear = function(target)
                        local tk = norm_target(target)
                        local b = state.statuses[tk]
                        if not b then return end
                        state.statuses[tk] = nil
                        for id, s in pairs(b) do
                            if type(s.on_remove) == "function" then
                                local ok, err = pcall(s.on_remove, s)
                                if not ok then
                                    GHMODS.Log._push_for(s.mod_id or mod_id, "ERROR", "Status(" .. id .. ").on_remove: " .. tostring(err))
                                end
                            end
                        end
                    end,
                }
            end

            -- Wire global default Hook / declarative constructors (scoped proxies bind exact mod_id)
            local function make_hook_proxy(mod_id)
                return {
                    on_init = function(fn) return add_hook("init", mod_id, fn) end,
                    on_frame = function(fn) return add_hook("frame", mod_id, fn) end,
                    on_room_change = function(fn) return add_hook("room_change", mod_id, fn) end,
                    on_room_clear = function(fn) return add_hook("room_clear", mod_id, fn) end,
                    on_key_press = function(btn, fn) return add_hook("key_press", mod_id, fn, { mask = GHMODS.Mod._btn_mask(btn or ""), btn = btn }) end,
                    on_key_release = function(btn, fn) return add_hook("key_release", mod_id, fn, { mask = GHMODS.Mod._btn_mask(btn or ""), btn = btn }) end,
                    on_overlay_load = function(fn) return add_hook("overlay_load", mod_id, fn) end,
                    on_enemy_spawn = function(fn) return add_hook("enemy_spawn", mod_id, fn) end,
                    on_enemy_death = function(fn) return add_hook("enemy_death", mod_id, fn) end,
                    on_enemy_dizzy = function(fn) return add_hook("enemy_dizzy", mod_id, fn) end,
                    on_player_hit = function(fn) return add_hook("player_hit", mod_id, fn) end,
                    on_player_heal = function(fn) return add_hook("player_heal", mod_id, fn) end,
                    on_player_death = function(fn) return add_hook("player_death", mod_id, fn) end,
                    on_tension_full = function(fn) return add_hook("tension_full", mod_id, fn) end,
                    on_enemy_hit = function(fn) return add_hook("enemy_hit", mod_id, fn) end,
                    on_attack = function(fn) return add_hook("attack", mod_id, fn) end,
                    on_calculate = function(fn) return add_hook("calculate", mod_id, fn) end,
                }
            end
            GHMODS.Hook = make_hook_proxy("global")
            GHMODS.Timer = make_timer_proxy("global")
            GHMODS.Event = make_event_proxy("global")
            GHMODS.Status = make_status_proxy("global")
            GHMODS.Perk = setmetatable({}, { __call = function(_, def) return register_perk(nil, def) end })
            GHMODS.Keybind = setmetatable({}, { __call = function(_, def) return register_keybind(nil, def) end })
            GHMODS.HUD = setmetatable({}, { __call = function(_, def) return register_hud(nil, def) end })
            GHMODS.Rule = setmetatable({}, { __call = function(_, def) return register_rule(nil, def) end })
            GHMODS.Localization = setmetatable({}, { __call = function(_, tbl) return register_loc(nil, tbl) end })
            setmetatable(GHMODS.Technique, { __call = function(_, def) return register_technique(nil, def) end })
            setmetatable(GHMODS.Roulette, { __call = function(_, def) return register_roulette(nil, def) end })

            function __ghmods_toggle_perk(id, active)
                local p = state.perks[id]
                if not p then return end
                p.active = active
                if active and type(p.on_enable) == "function" then
                    p:on_enable()
                elseif (not active) and type(p.on_disable) == "function" then
                    p:on_disable()
                end
            end

            function __ghmods_load_mod(meta, src)
                local mod_id = meta.id
                local cfg = GHMODS.Mod._read_config_for(mod_id)
                local env = nil
                local mod_obj = {
                    id = meta.id,
                    name = meta.name,
                    prefix = meta.prefix,
                    version = meta.version,
                    author = meta.author,
                    priority = meta.priority,
                    path = meta.path,
                    config = cfg,
                }
                function mod_obj:save_config()
                    GHMODS.Mod._write_config_for(mod_id, self.config)
                end
                function mod_obj:load_file(rel)
                    return GHMODS.Mod._load_file_for(mod_id, rel, env)
                end
                function mod_obj:save_value(k, v)
                    GHMODS.Mod._save_value_for(mod_id, tostring(k), tostring(v))
                end
                function mod_obj:load_value(k, def)
                    return GHMODS.Mod._load_value_for(mod_id, tostring(k), def)
                end

                local scoped_mod = setmetatable({
                    current_id = function() return mod_id end,
                    config = cfg,
                    save_config = function() mod_obj:save_config() end,
                    save_value = function(k, v) mod_obj:save_value(k, v) end,
                    load_value = function(k, def) return mod_obj:load_value(k, def) end,
                }, { __index = GHMODS.Mod })

                local scoped_powerup = setmetatable({
                    register = function(def) return register_perk(mod_obj, def) end,
                }, { __index = GHMODS.Powerup })

                local scoped_tech = setmetatable({}, {
                    __index = GHMODS.Technique,
                    __call = function(_, def) return register_technique(mod_obj, def) end,
                })
                local scoped_rou = setmetatable({}, {
                    __index = GHMODS.Roulette,
                    __call = function(_, def) return register_roulette(mod_obj, def) end,
                })

                local scoped_log = {
                    info = function(msg) GHMODS.Log._push_for(mod_id, "", tostring(msg)) end,
                    warn = function(msg) GHMODS.Log._push_for(mod_id, "WARN", tostring(msg)) end,
                    error = function(msg) GHMODS.Log._push_for(mod_id, "ERROR", tostring(msg)) end,
                }

                local scoped_gh = setmetatable({
                    current_mod = mod_obj,
                    Hook = make_hook_proxy(mod_id),
                    Timer = make_timer_proxy(mod_id),
                    Event = make_event_proxy(mod_id),
                    Status = make_status_proxy(mod_id),
                    Log = scoped_log,
                    Mod = scoped_mod,
                    Powerup = scoped_powerup,
                    Perk = setmetatable({}, { __call = function(_, def) return register_perk(mod_obj, def) end }),
                    Technique = scoped_tech,
                    Roulette = scoped_rou,
                    Keybind = setmetatable({}, { __call = function(_, def) return register_keybind(mod_obj, def) end }),
                    HUD = setmetatable({}, { __call = function(_, def) return register_hud(mod_obj, def) end }),
                    Rule = setmetatable({}, { __call = function(_, def) return register_rule(mod_obj, def) end }),
                    Localization = setmetatable({}, { __call = function(_, tbl) return register_loc(mod_obj, tbl) end }),
                    load_file = function(rel) return mod_obj:load_file(rel) end,
                }, { __index = GHMODS })

                env = setmetatable({
                    GHMODS = scoped_gh,
                    MOD = mod_obj,
                }, { __index = _G })

                state.mods[mod_id] = mod_obj
                state.mod_order[#state.mod_order + 1] = mod_id

                local chunk, err = load(src, "@" .. mod_id .. "/main.lua", "t", env)
                if not chunk then error(err) end
                chunk()
            end

            -- Unified Event & Composable Calculate Dispatcher
            function __ghmods_dispatch(event, ctx)
                local errs = {}
                local function safe_call(mod_id, label, fn, ...)
                    local ok, r1, r2 = pcall(fn, ...)
                    if not ok then
                        errs[#errs + 1] = { mod_id or "mod", label .. ": " .. tostring(r1) }
                        return nil
                    end
                    return r1, r2
                end

                -- 0. Status cleanup on enemy_death / room_change
                if event == "enemy_death" and ctx.enemy_ptr and state.statuses[ctx.enemy_ptr] then
                    local b = state.statuses[ctx.enemy_ptr]
                    state.statuses[ctx.enemy_ptr] = nil
                    for id, s in pairs(b) do
                        if type(s.on_remove) == "function" then
                            safe_call(s.mod_id, "Status(" .. id .. ").on_remove", s.on_remove, s, ctx)
                        end
                    end
                elseif event == "room_change" then
                    for tk, b in pairs(state.statuses) do
                        local any_left = false
                        for id, s in pairs(b) do
                            if s.persist_room and tk == "player" then
                                any_left = true
                            else
                                b[id] = nil
                                if type(s.on_remove) == "function" then
                                    safe_call(s.mod_id, "Status(" .. id .. ").on_remove", s.on_remove, s, ctx)
                                end
                            end
                        end
                        if not any_left then state.statuses[tk] = nil end
                    end
                end

                -- 1. Fire direct hooks for this event
                local list = state.hooks[event]
                if list then
                    for i = 1, #list do
                        local h = list[i]
                        if h.active then
                            if event == "init" or event == "frame" or event == "player_death" or event == "tension_full" then
                                safe_call(h.mod_id, "on_" .. event, h.fn, ctx)
                            elseif event == "room_change" then
                                safe_call(h.mod_id, "on_room_change", h.fn, ctx.room, ctx.old_room, ctx)
                            elseif event == "room_clear" then
                                safe_call(h.mod_id, "on_room_clear", h.fn, ctx.room, ctx)
                            elseif event == "player_hit" then
                                safe_call(h.mod_id, "on_player_hit", h.fn, ctx.damage, ctx.player.hp, ctx.player.max_hp, ctx)
                            elseif event == "player_heal" then
                                safe_call(h.mod_id, "on_player_heal", h.fn, ctx.amount, ctx.player.hp, ctx.player.max_hp, ctx)
                            elseif event == "enemy_hit" then
                                safe_call(h.mod_id, "on_enemy_hit", h.fn, ctx.enemy, ctx.damage, ctx)
                            elseif event == "enemy_dizzy" then
                                safe_call(h.mod_id, "on_enemy_dizzy", h.fn, ctx.enemy, ctx)
                            elseif event == "attack" then
                                safe_call(h.mod_id, "on_attack", h.fn, ctx.action_id, ctx.sub_action, ctx)
                            elseif event == "enemy_spawn" then
                                safe_call(h.mod_id, "on_enemy_spawn", h.fn, ctx.enemy, ctx)
                            elseif event == "enemy_death" then
                                safe_call(h.mod_id, "on_enemy_death", h.fn, ctx.enemy_ptr, ctx.enemy, ctx)
                            elseif event == "key_press" then
                                if h.mask ~= 0 and (ctx.pad_pressed & h.mask) ~= 0 then
                                    safe_call(h.mod_id, "on_key_press", h.fn, ctx)
                                end
                            elseif event == "key_release" then
                                if h.mask ~= 0 and (ctx.pad_released & h.mask) ~= 0 then
                                    safe_call(h.mod_id, "on_key_release", h.fn, ctx)
                                end
                            elseif event == "overlay_load" then
                                safe_call(h.mod_id, "on_overlay_load", h.fn, ctx.mod_ptr, ctx.overlay_count, ctx)
                            end
                        end
                    end
                end

                -- 1b. Tick Timers & Statuses on frame
                if event == "frame" then
                    local dt = tonumber(ctx.dt) or (1.0 / 60.0)
                    if #state.timers > 0 then
                        local alive = {}
                        for i = 1, #state.timers do
                            local t = state.timers[i]
                            if t.active then
                                if (not t.paused) and ((not ctx.paused) or t.ignore_pause) then
                                    t.remaining = t.remaining - dt
                                    if t.remaining <= 0 then
                                        if t.repeating then
                                            t.remaining = t.interval
                                        else
                                            t.active = false
                                        end
                                        safe_call(t.mod_id, "Timer", t.fn, ctx)
                                    end
                                end
                                if t.active then alive[#alive + 1] = t end
                            end
                        end
                        state.timers = alive
                    end

                    if not ctx.paused then
                        for tk, b in pairs(state.statuses) do
                            local any_left = false
                            for id, s in pairs(b) do
                                local expired = false
                                if s.tick then
                                    s.tick_accum = s.tick_accum + dt
                                    while s.tick_accum >= s.tick do
                                        s.tick_accum = s.tick_accum - s.tick
                                        if type(s.on_tick) == "function" then
                                            safe_call(s.mod_id, "Status(" .. id .. ").on_tick", s.on_tick, s, ctx)
                                        end
                                    end
                                end
                                if s.remaining then
                                    s.remaining = s.remaining - dt
                                    if s.remaining <= 0 then
                                        expired = true
                                        b[id] = nil
                                        if type(s.on_expire) == "function" then
                                            safe_call(s.mod_id, "Status(" .. id .. ").on_expire", s.on_expire, s, ctx)
                                        end
                                    end
                                end
                                if (not expired) and b[id] ~= nil then any_left = true end
                            end
                            if not any_left then state.statuses[tk] = nil end
                        end

                        for i = 1, #state.rule_order do
                            local r = state.rules[state.rule_order[i]]
                            if r and r.cooldown_rem > 0 then
                                r.cooldown_rem = math.max(0, r.cooldown_rem - dt)
                            end
                        end
                    end
                end

                -- 1c. Evaluate declarative Rules matching this event
                for i = 1, #state.rule_order do
                    local r = state.rules[state.rule_order[i]]
                    if r and r.active and r.trigger == event and r.cooldown_rem <= 0 then
                        if ((not ctx.in_menu) or r.allow_in_menu) and ((not r.once_per_room) or r.fired_room ~= ctx.room) then
                            local cond = true
                            if type(r.when) == "function" then
                                cond = safe_call(r.mod_id, "Rule(" .. r.key .. ").when", r.when, ctx)
                            end
                            if cond then
                                r.cooldown_rem = r.cooldown
                                r.fired_room = ctx.room
                                if type(r.action) == "function" then
                                    safe_call(r.mod_id, "Rule(" .. r.key .. ").action", r.action, ctx, r)
                                end
                            end
                        end
                    end
                end

                -- 2. Fire declarative Keybinds on key_press
                if event == "key_press" then
                    for _, kb in pairs(state.keybinds) do
                        if kb.active and kb.mask ~= 0 and (ctx.pad_pressed & kb.mask) ~= 0 then
                            if (not ctx.in_menu) or kb.allow_in_menu then
                                if type(kb.on_press) == "function" then
                                    safe_call(kb.mod_id, "Keybind(" .. kb.key .. ")", kb.on_press, kb, ctx)
                                end
                            end
                        end
                    end
                end

                -- 3. Unified Composable `calculate(self, ctx)` pipeline across Perks, Techniques, Roulettes & calculate hooks
                local comp_dmg_mult = 1.0
                local comp_dmg_add = 0.0
                local comp_dizzy_add = 0.0
                local comp_heal = 0.0
                local comp_heal_pct = 0.0
                local comp_tension = 0.0
                local comp_orbs = 0
                local comp_gold = 0
                local comp_diff = 0
                local comp_dizzy_all = nil
                local comp_damage_all = 0
                local comp_speed_mult = 1.0
                local any_speed_mod = false
                local comp_god_free = false
                local comp_muteki = false
                local comp_gravity = nil

                local function merge_result(res)
                    if type(res) ~= "table" then return end
                    if type(res.damage_mult) == "number" then comp_dmg_mult = comp_dmg_mult * res.damage_mult end
                    if type(res.damage_add) == "number" then comp_dmg_add = comp_dmg_add + res.damage_add end
                    if type(res.dizzy_add) == "number" then comp_dizzy_add = comp_dizzy_add + res.dizzy_add end
                    if type(res.stun_add) == "number" then comp_dizzy_add = comp_dizzy_add + res.stun_add end
                    if type(res.heal) == "number" then comp_heal = comp_heal + res.heal end
                    if type(res.heal_pct) == "number" then comp_heal_pct = comp_heal_pct + res.heal_pct end
                    if type(res.tension_add) == "number" then comp_tension = comp_tension + res.tension_add end
                    if type(res.orbs_add) == "number" then comp_orbs = comp_orbs + res.orbs_add end
                    if type(res.gold_add) == "number" then comp_gold = comp_gold + res.gold_add end
                    if type(res.difficulty_add) == "number" then comp_diff = comp_diff + res.difficulty_add end
                    if type(res.dizzy_all) == "number" then
                        comp_dizzy_all = math.max(comp_dizzy_all or 0, res.dizzy_all)
                    end
                    if type(res.damage_all) == "number" then comp_damage_all = comp_damage_all + res.damage_all end
                    if type(res.speed_mult) == "number" then
                        comp_speed_mult = comp_speed_mult * res.speed_mult
                        any_speed_mod = true
                    end
                    if res.god_free == true then comp_god_free = true end
                    if res.muteki == true then comp_muteki = true end
                    if type(res.gravity) == "number" then comp_gravity = res.gravity end
                    if type(res.message) == "string" and res.message ~= "" then
                        GHMODS.UI.toast(res.message, res.duration or 2.0, {
                            no_box = true,
                            color = res.color or "#FFD868FF",
                            size = 9,
                        })
                    end
                end

                for i = 1, #state.perk_order do
                    local p = state.perks[state.perk_order[i]]
                    if p and p.active then
                        if event == "frame" and type(p.on_frame) == "function" then
                            safe_call(p.mod_id, "Perk(" .. p.key .. ").on_frame", p.on_frame, p, ctx.dt, ctx)
                        end
                        if type(p.calculate) == "function" then
                            merge_result(safe_call(p.mod_id, "Perk(" .. p.key .. ").calculate", p.calculate, p, ctx))
                        end
                    end
                end
                for i = 1, #state.technique_order do
                    local t = state.techniques[state.technique_order[i]]
                    if t and type(t.calculate) == "function" then
                        merge_result(safe_call(t.mod_id, "Technique(" .. t.key .. ").calculate", t.calculate, t, ctx))
                    end
                end
                for i = 1, #state.roulette_order do
                    local r = state.roulettes[state.roulette_order[i]]
                    if r and type(r.calculate) == "function" then
                        merge_result(safe_call(r.mod_id, "Roulette(" .. r.key .. ").calculate", r.calculate, r, ctx))
                    end
                end
                for i = 1, #state.hooks.calculate do
                    local h = state.hooks.calculate[i]
                    if h.active then
                        merge_result(safe_call(h.mod_id, "on_calculate", h.fn, ctx))
                    end
                end

                -- Apply composed deltas cleanly
                if event == "enemy_hit" and ctx.enemy and ctx.damage then
                    local base = ctx.damage
                    local target_dmg = math.floor(base * comp_dmg_mult + comp_dmg_add + 0.5)
                    local extra = target_dmg - base
                    if extra ~= 0 then
                        local new_hp = math.max(0, ctx.enemy.hp - extra)
                        GHMODS.Enemy.set_hp(ctx.enemy.ptr, new_hp)
                    end
                    if comp_dizzy_add ~= 0 then
                        GHMODS.Enemy.set_dizzy(ctx.enemy.ptr, math.max(0, math.floor(ctx.enemy.dizzy + comp_dizzy_add)))
                    end
                elseif event == "player_hit" and ctx.damage then
                    local base = ctx.damage
                    local target_dmg = math.max(0, math.floor(base * comp_dmg_mult + comp_dmg_add + 0.5))
                    local delta = base - target_dmg
                    if delta ~= 0 and ctx.player.max_hp > 0 then
                        local new_hp = math.max(1, math.min(ctx.player.max_hp, ctx.player.hp + delta))
                        GHMODS.Player.set_hp(new_hp)
                    end
                end
                local total_heal = comp_heal + (ctx.player.max_hp > 0 and (ctx.player.max_hp * comp_heal_pct) or 0)
                if total_heal ~= 0 and ctx.player.max_hp > 0 then
                    local nhp = math.max(1, math.min(ctx.player.max_hp, math.floor(ctx.player.hp + total_heal)))
                    GHMODS.Player.set_hp(nhp)
                end
                if comp_tension ~= 0 then
                    local nt = math.max(0, math.min(ctx.player.max_tension, ctx.player.tension + comp_tension))
                    GHMODS.Player.set_tension(nt)
                end
                if comp_orbs ~= 0 then
                    local no = math.max(0, math.min(ctx.player.max_orbs, ctx.player.orbs + comp_orbs))
                    GHMODS.Player.set_roulette_orbs(no)
                end
                if comp_gold ~= 0 then
                    GHMODS.Player.set_gold(math.max(0, math.floor(ctx.player.gold + comp_gold)))
                end
                if comp_diff ~= 0 then
                    GHMODS.Player.set_difficulty(math.max(0, math.min(0x1400, math.floor((ctx.player.difficulty or 0) + comp_diff))))
                end
                if comp_dizzy_all then
                    GHMODS.Enemy.dizzy_all(math.floor(comp_dizzy_all), { exclude_ally = true })
                end
                if comp_damage_all > 0 then
                    GHMODS.Enemy.damage_all(math.floor(comp_damage_all), { exclude_ally = true })
                end
                if event == "frame" then
                    if any_speed_mod then
                        GHMODS.Combat.set_attack_speed(comp_speed_mult)
                        state.calc_speed_was_active = true
                    elseif state.calc_speed_was_active then
                        GHMODS.Combat.set_attack_speed(1.0)
                        state.calc_speed_was_active = false
                    end
                    if comp_god_free then
                        GHMODS.Combat.set_god_free(true)
                        state.calc_god_free_was_active = true
                    elseif state.calc_god_free_was_active then
                        GHMODS.Combat.set_god_free(false)
                        state.calc_god_free_was_active = false
                    end
                    if comp_muteki then
                        GHMODS.Combat.set_muteki(true)
                        state.calc_muteki_was_active = true
                    elseif state.calc_muteki_was_active then
                        GHMODS.Combat.set_muteki(false)
                        state.calc_muteki_was_active = false
                    end
                    if comp_gravity ~= nil then
                        GHMODS.Player.set_gravity(comp_gravity)
                        state.calc_gravity_was_active = true
                    elseif state.calc_gravity_was_active then
                        GHMODS.Player.set_gravity(-0.015)
                        state.calc_gravity_was_active = false
                    end
                end

                -- 4. Render z-sorted declarative HUD widgets on frame
                if event == "frame" then
                    local active_huds = {}
                    for _, h in pairs(state.huds) do
                        if h.active then active_huds[#active_huds + 1] = h end
                    end
                    if #active_huds > 1 then
                        table.sort(active_huds, function(a, b)
                            if a.z ~= b.z then return a.z < b.z end
                            return a.key < b.key
                        end)
                    end
                    for i = 1, #active_huds do
                        local h = active_huds[i]
                        local show = true
                        if type(h.visible) == "function" then
                            show = safe_call(h.mod_id, "HUD(" .. h.key .. ").visible", h.visible, h, ctx)
                        elseif h.visible == false then
                            show = false
                        end
                        if show and type(h.draw) == "function" then
                            safe_call(h.mod_id, "HUD(" .. h.key .. ").draw", h.draw, h, GHMODS.UI, ctx)
                        end
                    end
                end

                return errs
            end
        "##).exec().map_err(|e| e.to_string())?;

        Ok(())
    }
}

/// Generates `sdk/ghmods_symbols.lua` with EmmyLua autocomplete entries for all 10,553 SLUS-21503 symbols.
pub fn generate_sdk_symbols(specs_dir: &Path, sdk_dir: &Path) -> Result<usize, String> {
    let (_, list) = parse_symbols(specs_dir);
    fs::create_dir_all(sdk_dir).map_err(|e| e.to_string())?;
    let mut out = String::with_capacity(list.len() * 96);
    out.push_str("---@meta\n-- Auto-generated EmmyLua symbol table for ALL SLUS-21503 functions.\n\n---@class GhSymTable\n");
    for e in &list {
        out.push_str(&format!("---@field {} integer # 0x{:08X}..0x{:08X} ({} bytes)\n", e.name, e.start, e.end, e.size));
    }
    out.push_str("\n---@class GhFnTable\n");
    for e in &list {
        out.push_str(&format!("---@field {} fun(a0?: integer, a1?: integer, a2?: integer, a3?: integer): integer, integer # 0x{:08X} ({}B)\n", e.name, e.start, e.size));
    }
    out.push_str("\nreturn {}\n");
    fs::write(sdk_dir.join("ghmods_symbols.lua"), out).map_err(|e| e.to_string())?;
    Ok(list.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lua_api_loads_all_10553_symbols_and_projects() {
        let root_buf = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
        let root = root_buf.as_path();
        let rt = LuaRuntime::new(&root.join("mods"), &root.join("specs"), &root.join("iso_work").join("poc_hostfs"))
            .expect("LuaRuntime::new");
        assert_eq!(rt.lua.load("return GHMODS.Sym.count()").eval::<usize>().unwrap(), 10553);
        let addr: u32 = rt.lua.load("return GHMODS.Sym.cCoreSave_setCombo").eval().unwrap();
        assert_eq!(addr, 0x001F_B7D8);
        let ty: String = rt.lua.load("return type(GHMODS.Fn.cEm00_setDevilFlag)").eval().unwrap();
        assert_eq!(ty, "function");

        let id_mtx = [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 1.0,
            0.0, 0.0, 0.0, 0.0,
        ];
        let pt = project_world(&id_mtx, 0.0, 0.0, 2.0, 1280.0, 720.0).unwrap();
        assert!((pt.0 - 640.0).abs() < 0.01 && (pt.1 - 360.0).abs() < 0.01);
    }

    #[test]
    fn declarative_api_isolation_perks_and_calculate_composition() {
        let root_buf = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
        let root = root_buf.as_path();
        let mut rt = LuaRuntime::new(&root.join("mods"), &root.join("specs"), &root.join("iso_work").join("poc_hostfs"))
            .expect("LuaRuntime::new");

        // Load two sandboxed mods and verify isolation, current_mod persistence, and calculate composition
        rt.lua.load(r#"
            __ghmods_reset()
            __ghmods_load_mod({ id = "mod_a", name = "Mod A", prefix = "ma", version = "1.0", author = "dev", priority = 0, path = "" }, [[
                secret_val = 42
                GHMODS.Localization { ["en-us"] = { hello = "Hi {name}!" } }
                GHMODS.Perk {
                    key = "fury",
                    name = "Fury",
                    active = true,
                    config = { mult = 1.5 },
                    calculate = function(self, ctx)
                        if ctx.event == "enemy_hit" then
                            return { damage_mult = self.config.mult, tension_add = 10 }
                        end
                    end,
                }
                _G.__test_mod_a_id = nil
                local h = GHMODS.Hook.on_frame(function()
                    _G.__test_mod_a_id = GHMODS.current_mod.id
                end)
                _G.__test_hook_handle = h
            ]])
            __ghmods_load_mod({ id = "mod_b", name = "Mod B", prefix = "mb", version = "1.0", author = "dev", priority = 1, path = "" }, [[
                _G.__test_leaked_secret = secret_val
                GHMODS.Perk {
                    key = "heavy",
                    name = "Heavy",
                    active = true,
                    calculate = function(self, ctx)
                        if ctx.event == "enemy_hit" then
                            return { damage_mult = 2.0, damage_add = 5 }
                        end
                    end,
                }
            ]])
        "#).exec().expect("load test mods");

        // Mod A's global did not leak to Mod B
        let leaked: Value = rt.lua.load("return _G.__test_leaked_secret").eval().unwrap();
        assert!(matches!(leaked, Value::Nil));

        // Localization works with placeholder substitution
        let loc_str: String = rt.lua.load(r#"return GHMODS.loc("hello", { name = "Gene" })"#).eval().unwrap();
        assert_eq!(loc_str, "Hi Gene!");

        // Dispatch frame: Mod A hook STILL sees current_mod.id == "mod_a" even after Mod B loaded
        let ctx = rt.build_event_ctx("frame", 0.016).unwrap();
        rt.dispatch_lua_event("frame", ctx);
        let seen_id: String = rt.lua.load("return _G.__test_mod_a_id").eval().unwrap();
        assert_eq!(seen_id, "mod_a");

        // Dynamic hook removal works
        rt.lua.load("_G.__test_hook_handle:remove(); _G.__test_mod_a_id = 'removed'").exec().unwrap();
        let ctx2 = rt.build_event_ctx("frame", 0.016).unwrap();
        rt.dispatch_lua_event("frame", ctx2);
        let after_rm: String = rt.lua.load("return _G.__test_mod_a_id").eval().unwrap();
        assert_eq!(after_rm, "removed");

        // Composable calculate on enemy_hit: base=10 * 1.5 * 2.0 + 5 = 35 -> extra=25 -> new_hp = 100 - 25 = 75
        let ctx_hit = rt.build_event_ctx("enemy_hit", 0.016).unwrap();
        let em = rt.lua.create_table().unwrap();
        em.set("ptr", 0x0080_0000u32).unwrap();
        em.set("hp", 100i16).unwrap();
        em.set("dizzy", 0u32).unwrap();
        ctx_hit.set("enemy", em).unwrap();
        ctx_hit.set("damage", 10i16).unwrap();
        rt.shared.lock().unwrap().mem.pending_writes.clear();
        rt.dispatch_lua_event("enemy_hit", ctx_hit);
        let writes_len = rt.shared.lock().unwrap().mem.pending_writes.len();
        assert!(writes_len >= 1, "expected composed enemy_hit HP write");
    }

    #[test]
    fn creative_api_ai_rules_timers_events_and_statuses() {
        let root_buf = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
        let root = root_buf.as_path();
        let mut rt = LuaRuntime::new(&root.join("mods"), &root.join("specs"), &root.join("iso_work").join("poc_hostfs"))
            .expect("LuaRuntime::new");

        // Seed synthetic player + 2 enemies (1 hostile, 1 ally)
        {
            let mut st = rt.shared.lock().unwrap();
            st.mem.player_ptr = 0x0080_1000;
            st.mem.player_hp = 40;
            st.mem.player_max_hp = 100;
            st.mem.player_pos = [0.0, 0.0, 0.0];
            st.mem.enemies = vec![
                CachedEnemy {
                    ptr: 0x0081_0000, kind: 0x201, obj_id: 1, hp: 100, max_hp: 100,
                    pos: [2.0, 0.0, 0.0], ..Default::default()
                },
                CachedEnemy {
                    ptr: 0x0082_0000, kind: 0x215, obj_id: 2, hp: 100, max_hp: 100,
                    is_ally: true, faction: FACTION_ALLY,
                    pos: [1.0, 0.0, 0.0], ..Default::default()
                },
            ];
        }

        rt.lua.load(r#"
            __ghmods_reset()
            _G.__res = { rule_fires = 0, timer_after = 0, timer_every = 0, evt_seen = 0, burn_ticks = 0, burn_expired = 0 }

            __ghmods_load_mod({ id = "creator_a", name = "Creator A", prefix = "ca", version = "1.0", author = "dev", priority = 0, path = "" }, [[
                -- User's exact creative example: Gene HP < 50 -> dizzy all hostile enemies (with 5s cooldown)
                GHMODS.Rule {
                    key = "low_hp_shockwave",
                    cooldown = 5.0,
                    when = function(ctx) return ctx.player.hp > 0 and ctx.player.hp < 50 end,
                    action = function(ctx)
                        local cnt = GHMODS.Enemy.dizzy_all(200, { exclude_ally = true })
                        _G.__res.rule_fires = _G.__res.rule_fires + cnt
                        GHMODS.Event.emit("shockwave_fired", cnt)
                    end,
                }

                -- Timers
                GHMODS.Timer.after(0.5, function() _G.__res.timer_after = _G.__res.timer_after + 1 end)
                local rep = GHMODS.Timer.every(0.25, function() _G.__res.timer_every = _G.__res.timer_every + 1 end)
                _G.__rep_handle = rep

                -- Timed Status (DoT burn on hostile enemy)
                GHMODS.Status.apply(0x00810000, "burn", {
                    duration = 0.6,
                    tick = 0.25,
                    on_tick = function(s)
                        _G.__res.burn_ticks = _G.__res.burn_ticks + 1
                        GHMODS.Enemy.damage(s.target, 10)
                    end,
                    on_expire = function()
                        _G.__res.burn_expired = _G.__res.burn_expired + 1
                    end,
                })
            ]])

            __ghmods_load_mod({ id = "creator_b", name = "Creator B", prefix = "cb", version = "1.0", author = "dev", priority = 1, path = "" }, [[
                GHMODS.Event.on("shockwave_fired", function(cnt)
                    _G.__res.evt_seen = _G.__res.evt_seen + cnt
                end)
            ]])
        "#).exec().expect("load creative test mods");

        // Tick 3 frames of 0.25s each (0.75s total)
        for _ in 0..3 {
            let ctx = rt.build_event_ctx("frame", 0.25).unwrap();
            rt.dispatch_lua_event("frame", ctx);
        }

        let (rf, ta, te, es, bt, be): (i32, i32, i32, i32, i32, i32) = rt.lua.load(
            "return _G.__res.rule_fires, _G.__res.timer_after, _G.__res.timer_every, _G.__res.evt_seen, _G.__res.burn_ticks, _G.__res.burn_expired"
        ).eval().unwrap();

        assert_eq!(rf, 1, "rule should dizzy only the 1 hostile enemy and respect 5s cooldown");
        assert_eq!(es, 1, "cross-mod Event.emit should reach creator_b");
        assert_eq!(ta, 1, "Timer.after(0.5) should fire once in 0.75s");
        assert_eq!(te, 3, "Timer.every(0.25) should fire 3 times in 0.75s");
        assert!(bt >= 2, "Status burn should tick at least twice before 0.6s expiry");
        assert_eq!(be, 1, "Status burn should expire cleanly after 0.6s");

        // Verify GHMODS.AI faction/target/behavior + Enemy.get_nearest + Player.get_hp_ratio
        let (nearest_ptr, ffa_tag, hp_ratio): (u32, String, f32) = rt.lua.load(r#"
            local n = GHMODS.Enemy.get_nearest({ exclude_ally = true })
            GHMODS.AI.set_faction(n.ptr, "ffa")
            GHMODS.AI.set_target(n.ptr, 0x00820000)
            GHMODS.AI.set_behavior(n.ptr, { aggressive = true, no_grab = true })
            return n.ptr, GHMODS.AI.get_faction(n.ptr), GHMODS.Player.get_hp_ratio()
        "#).eval().unwrap();
        assert_eq!(nearest_ptr, 0x0081_0000);
        assert_eq!(ffa_tag, "ffa");
        assert!((hp_ratio - 0.4).abs() < 0.01);

        // Verify pending writes include FFA_TAG (0x46464121), target override, and behavior flags (2|4 = 6)
        let st = rt.shared.lock().unwrap();
        assert!(st.mem.pending_writes.iter().any(|w| matches!(w, WriteOp::U32(0x0081_1624, FACTION_FFA))));
        assert!(st.mem.pending_writes.iter().any(|w| matches!(w, WriteOp::U32(0x0081_1628, 0x0082_0000))));
        assert!(st.mem.pending_writes.iter().any(|w| matches!(w, WriteOp::U32(0x0081_162C, 6))));
    }
}
