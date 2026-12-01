//! Lunar-GH Native Desktop Launcher (Windows x64 & Linux/Steam Deck).
//! Original Celestial Glass-Deck Architecture:
//! - Full-bleed midnight-indigo & shattered lunar-gold backdrop + live floating starlight dust
//! - Slim far-left translucent icon rail with custom vector Lunar crescent emblem
//! - Open top atmospheric hero stage (`LUNAR-GH` lockup + molten lunar-gold `LAUNCH GAME` CTA)
//! - Floating frosted-glass workspace deck with built-in Master-Detail Mod Inspector

use crate::lua_api::{LuaRuntime, TelemetrySnapshot};
use crate::mods::{compile_mods, load_mod_manifest, parse_json, resolve_load_order, ModManifest};
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily,
    FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Vec2,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const KEYART_PNG: &[u8] = include_bytes!("../assets/lunar_keyart.png");

// Original Lunar-GH Celestial Midnight + Silver + Pale Lunar-Gold palette
const BG_NIGHT: Color32 = Color32::from_rgb(7, 10, 18);
const GLASS_RAIL: Color32 = Color32::from_rgba_premultiplied(7, 10, 18, 226);
const GLASS_DECK: Color32 = Color32::from_rgba_premultiplied(9, 13, 24, 232);
const GLASS_CARD: Color32 = Color32::from_rgba_premultiplied(15, 21, 36, 208);
const GLASS_CARD_SEL: Color32 = Color32::from_rgba_premultiplied(24, 33, 56, 232);
const GLASS_INPUT: Color32 = Color32::from_rgb(10, 14, 24);
const GLASS_BTN: Color32 = Color32::from_rgb(19, 27, 46);
const GLASS_BTN_HOVER: Color32 = Color32::from_rgb(28, 40, 68);

const RIM_BLUE: Color32 = Color32::from_rgb(46, 64, 102);
const RIM_SOFT: Color32 = Color32::from_rgb(30, 42, 68);

const LUNAR_GOLD: Color32 = Color32::from_rgb(232, 196, 104);
const LUNAR_GOLD_HOVER: Color32 = Color32::from_rgb(246, 214, 132);
const STAR_BLUE: Color32 = Color32::from_rgb(138, 180, 248);

const TEXT_SNOW: Color32 = Color32::from_rgb(242, 245, 252);
const TEXT_MIST: Color32 = Color32::from_rgb(156, 169, 196);
const TEXT_DIM: Color32 = Color32::from_rgb(100, 114, 142);

const OK_MINT: Color32 = Color32::from_rgb(104, 228, 168);
const ERR_CORAL: Color32 = Color32::from_rgb(248, 118, 122);

#[derive(Debug, Clone)]
pub struct LauncherConfig {
    pub pcsx2_path: String,
    pub iso_path: String,
    pub textures_dir: String,
}

impl LauncherConfig {
    pub fn load(path: &Path, root: &Path) -> Self {
        let mut cfg = Self {
            pcsx2_path: std::env::var("PCSX2_PATH").unwrap_or_else(|_| {
                if cfg!(windows) { "pcsx2-qt.exe".into() } else { "pcsx2-qt".into() }
            }),
            iso_path: std::env::var("GOD_HAND_ISO")
                .unwrap_or_else(|_| root.join("iso_work").join("God Hand (USA).iso").display().to_string()),
            textures_dir: String::new(),
        };
        if let Ok(txt) = fs::read_to_string(path) {
            if let Ok(v) = parse_json(&txt) {
                if let Some(o) = v.as_obj() {
                    if let Some(s) = o.get("pcsx2_path").and_then(|x| x.as_str()) { cfg.pcsx2_path = s.into(); }
                    if let Some(s) = o.get("iso_path").and_then(|x| x.as_str()) { cfg.iso_path = s.into(); }
                    if let Some(s) = o.get("textures_dir").and_then(|x| x.as_str()) { cfg.textures_dir = s.into(); }
                }
            }
        }
        cfg
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "");
        let j = format!(
            "{{\n  \"pcsx2_path\": \"{}\",\n  \"iso_path\": \"{}\",\n  \"textures_dir\": \"{}\"\n}}\n",
            esc(&self.pcsx2_path), esc(&self.iso_path), esc(&self.textures_dir)
        );
        fs::write(path, j).map_err(|e| e.to_string())
    }
}

fn list_all_mods(mods_dir: &Path) -> Vec<ModManifest> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(mods_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() && p.join("mod.json").exists() {
                if let Ok(m) = load_mod_manifest(&p) { out.push(m); }
            }
        }
    }
    out.sort_by(|a, b| (a.priority, &a.id).cmp(&(b.priority, &b.id)));
    out
}

fn patch_json_field(mod_dir: &Path, key: &str, new_val_literal: &str) -> Result<(), String> {
    let p = mod_dir.join("mod.json");
    let txt = fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let mut root = parse_json(&txt)?;
    let new_val = parse_json(new_val_literal)?;
    let obj = root.as_obj_mut().ok_or("mod.json root must be a JSON object")?;
    obj.insert(key.to_string(), new_val);
    fs::write(&p, root.to_pretty_json()).map_err(|e| e.to_string())
}

fn open_path_os(p: &Path) {
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", &p.display().to_string()]).spawn();
    #[cfg(not(target_os = "windows"))]
    let _ = Command::new("xdg-open").arg(p).spawn();
}

fn display_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for path in [
        r"C:\Windows\Fonts\segoeui.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        if let Ok(bytes) = fs::read(path) {
            fonts.font_data.insert("ui_sans".into(), FontData::from_owned(bytes).into());
            fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "ui_sans".into());
            break;
        }
    }
    let mut disp_loaded = false;
    for path in [
        r"C:\Windows\Fonts\segoeuib.ttf",
        r"C:\Windows\Fonts\seguisb.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ] {
        if let Ok(bytes) = fs::read(path) {
            fonts.font_data.insert("ui_disp".into(), FontData::from_owned(bytes).into());
            fonts.families.insert(FontFamily::Name("display".into()), vec!["ui_disp".into()]);
            disp_loaded = true;
            break;
        }
    }
    if !disp_loaded {
        let fb = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        fonts.families.insert(FontFamily::Name("display".into()), fb);
    }
    for path in [
        r"C:\Windows\Fonts\consola.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ] {
        if let Ok(bytes) = fs::read(path) {
            fonts.font_data.insert("ui_mono".into(), FontData::from_owned(bytes).into());
            fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "ui_mono".into());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut s = (*ctx.style()).clone();
    s.visuals = egui::Visuals::dark();
    s.visuals.override_text_color = Some(TEXT_SNOW);
    s.visuals.panel_fill = BG_NIGHT;
    s.visuals.window_fill = BG_NIGHT;
    s.visuals.extreme_bg_color = GLASS_INPUT;
    s.visuals.faint_bg_color = GLASS_CARD;
    s.visuals.widgets.noninteractive.bg_fill = GLASS_CARD;
    s.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SNOW);
    s.visuals.widgets.inactive.bg_fill = GLASS_BTN;
    s.visuals.widgets.inactive.weak_bg_fill = GLASS_BTN;
    s.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, RIM_BLUE);
    s.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_SNOW);
    s.visuals.widgets.inactive.corner_radius = CornerRadius::same(7);
    s.visuals.widgets.hovered.bg_fill = GLASS_BTN_HOVER;
    s.visuals.widgets.hovered.weak_bg_fill = GLASS_BTN_HOVER;
    s.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, STAR_BLUE);
    s.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    s.visuals.widgets.hovered.corner_radius = CornerRadius::same(7);
    s.visuals.widgets.active.bg_fill = Color32::from_rgb(34, 48, 80);
    s.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, LUNAR_GOLD);
    s.visuals.widgets.active.corner_radius = CornerRadius::same(7);
    s.visuals.selection.bg_fill = Color32::from_rgb(44, 62, 102);
    s.visuals.selection.stroke = Stroke::new(1.0_f32, LUNAR_GOLD);
    s.spacing.scroll = egui::style::ScrollStyle::thin();
    s.spacing.item_spacing = Vec2::new(8.0, 7.0);
    s.spacing.button_padding = Vec2::new(12.0, 6.0);
    ctx.set_style(s);
}

fn load_keyart_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let img = image::load_from_memory(KEYART_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let color_img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    Some(ctx.load_texture("lunar_keyart", color_img, TextureOptions::LINEAR))
}

/// Sleek frosted-glass secondary button (consistent dark celestial look, never plain white).
fn glass_button(ui: &mut egui::Ui, label: &str, min_h: f32) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).size(12.0).color(TEXT_SNOW))
        .fill(GLASS_BTN)
        .stroke(Stroke::new(1.0_f32, RIM_BLUE))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, min_h));
    ui.add(btn)
}

/// Crisp dark frosted vector arrow button (▲ / ▼) for load-order reordering.
fn order_arrow_btn(ui: &mut egui::Ui, up: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 24.0), Sense::click());
    let fill = if resp.hovered() { GLASS_BTN_HOVER } else { GLASS_BTN };
    let border = if resp.hovered() { LUNAR_GOLD } else { RIM_SOFT };
    let glyph = if resp.hovered() { LUNAR_GOLD } else { TEXT_MIST };
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(6), fill, Stroke::new(1.0_f32, border), StrokeKind::Inside);
    let c = rect.center();
    let st = Stroke::new(1.6_f32, glyph);
    if up {
        p.line_segment([Pos2::new(c.x - 4.0, c.y + 2.0), Pos2::new(c.x, c.y - 2.5)], st);
        p.line_segment([Pos2::new(c.x, c.y - 2.5), Pos2::new(c.x + 4.0, c.y + 2.0)], st);
    } else {
        p.line_segment([Pos2::new(c.x - 4.0, c.y - 2.0), Pos2::new(c.x, c.y + 2.5)], st);
        p.line_segment([Pos2::new(c.x, c.y + 2.5), Pos2::new(c.x + 4.0, c.y - 2.0)], st);
    }
    resp.on_hover_text(tip)
}

/// Styled dark text input (never falls back to OS light white background).
fn glass_input(ui: &mut egui::Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let mut r_out = None;
    egui::Frame::new()
        .fill(GLASS_INPUT)
        .stroke(Stroke::new(1.0_f32, RIM_BLUE))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            let te = egui::TextEdit::singleline(text)
                .hint_text(RichText::new(hint).color(TEXT_DIM))
                .text_color(TEXT_SNOW)
                .frame(false)
                .desired_width((width - 22.0).max(80.0));
            r_out = Some(ui.add(te));
        });
    r_out.unwrap()
}

/// Smooth animated lunar-gold pill switch.
fn lunar_toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(38.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let anim = ui.ctx().animate_bool_responsive(resp.id, *on);
    let r = rect.height() * 0.5;
    let track = if *on {
        if resp.hovered() { LUNAR_GOLD_HOVER } else { LUNAR_GOLD }
    } else if resp.hovered() {
        Color32::from_rgb(44, 58, 88)
    } else {
        Color32::from_rgb(28, 38, 60)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(r as u8),
        track,
        Stroke::new(1.0_f32, if *on { LUNAR_GOLD } else { RIM_BLUE }),
        StrokeKind::Inside,
    );
    let kx = egui::lerp((rect.left() + r)..=(rect.right() - r), anim);
    let knob_col = if *on { BG_NIGHT } else { TEXT_MIST };
    ui.painter().circle_filled(Pos2::new(kx, rect.center().y), r - 3.0, knob_col);
    resp
}

fn paint_lunar_emblem(p: &egui::Painter, c: Pos2) {
    p.circle_stroke(c, 21.0, Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(232, 196, 104, 90)));
    p.circle_filled(c, 18.0, Color32::from_rgb(13, 20, 36));
    p.circle_filled(Pos2::new(c.x - 1.5, c.y), 9.5, LUNAR_GOLD);
    p.circle_filled(Pos2::new(c.x + 3.0, c.y - 2.0), 8.2, Color32::from_rgb(13, 20, 36));
    p.circle_filled(Pos2::new(c.x + 6.5, c.y - 5.5), 1.6, TEXT_SNOW);
}

fn paint_rail_icon(p: &egui::Painter, c: Pos2, tab: Tab, col: Color32) {
    let st = Stroke::new(1.5_f32, col);
    match tab {
        Tab::Mods => {
            for (dx, dy) in [(-6.0, -6.0), (1.5, -6.0), (-6.0, 1.5), (1.5, 1.5)] {
                let r = Rect::from_min_size(Pos2::new(c.x + dx, c.y + dy), Vec2::splat(5.0));
                p.rect_stroke(r, CornerRadius::same(1), st, StrokeKind::Inside);
            }
        }
        Tab::Home => {
            let pts = [
                Pos2::new(c.x, c.y - 7.0),
                Pos2::new(c.x + 7.0, c.y),
                Pos2::new(c.x, c.y + 7.0),
                Pos2::new(c.x - 7.0, c.y),
                Pos2::new(c.x, c.y - 7.0),
            ];
            for w in pts.windows(2) { p.line_segment([w[0], w[1]], st); }
        }
        Tab::Paths => {
            let body = Rect::from_min_max(Pos2::new(c.x - 7.5, c.y - 4.0), Pos2::new(c.x + 7.5, c.y + 6.5));
            p.rect_stroke(body, CornerRadius::same(2), st, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 7.0, c.y - 4.0), Pos2::new(c.x - 5.0, c.y - 6.5)], st);
            p.line_segment([Pos2::new(c.x - 5.0, c.y - 6.5), Pos2::new(c.x - 0.5, c.y - 6.5)], st);
            p.line_segment([Pos2::new(c.x - 0.5, c.y - 6.5), Pos2::new(c.x + 1.5, c.y - 4.0)], st);
        }
        Tab::Registry => {
            for dy in [-5.0, 0.0, 5.0] {
                p.line_segment([Pos2::new(c.x - 7.0, c.y + dy), Pos2::new(c.x + 7.0, c.y + dy)], st);
            }
        }
        Tab::Log => {
            p.line_segment([Pos2::new(c.x - 6.5, c.y - 4.0), Pos2::new(c.x - 2.0, c.y)], st);
            p.line_segment([Pos2::new(c.x - 2.0, c.y), Pos2::new(c.x - 6.5, c.y + 4.0)], st);
            p.line_segment([Pos2::new(c.x + 0.5, c.y + 4.0), Pos2::new(c.x + 6.5, c.y + 4.0)], st);
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab { Mods, Home, Paths, Registry, Log }

#[derive(Clone)]
struct LogEntry {
    ok: bool,
    text: String,
}

enum RtCmd {
    Reload(PathBuf),
    TogglePowerup(String),
    Shutdown,
}

enum RtReply {
    Reloaded(Result<Vec<String>, String>),
}

struct RuntimeWorker {
    tx: Sender<RtCmd>,
    rx: Receiver<RtReply>,
    snap: Arc<Mutex<TelemetrySnapshot>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RuntimeWorker {
    fn spawn(mods_dir: PathBuf, specs_dir: PathBuf, out_dir: PathBuf) -> Option<Self> {
        let snap = Arc::new(Mutex::new(TelemetrySnapshot::default()));
        let snap_bg = snap.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let (tx, cmd_rx) = mpsc::channel::<RtCmd>();
        let (rep_tx, rx) = mpsc::channel::<RtReply>();

        let handle = thread::spawn(move || {
            let mut rt = match LuaRuntime::new(&mods_dir, &specs_dir, &out_dir) {
                Ok(r) => r,
                Err(e) => {
                    let _ = rep_tx.send(RtReply::Reloaded(Err(e)));
                    return;
                }
            };
            *snap_bg.lock().unwrap() = rt.telemetry();
            while !stop_bg.load(Ordering::Relaxed) {
                while let Ok(cmd) = cmd_rx.try_recv() {
                    match cmd {
                        RtCmd::Reload(dir) => {
                            let res = rt.reload_mods(&dir);
                            *snap_bg.lock().unwrap() = rt.telemetry();
                            let _ = rep_tx.send(RtReply::Reloaded(res));
                        }
                        RtCmd::TogglePowerup(id) => {
                            let _ = rt.toggle_powerup(&id);
                            *snap_bg.lock().unwrap() = rt.telemetry();
                        }
                        RtCmd::Shutdown => {
                            stop_bg.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                }
                let s = rt.step_frame();
                let sleep_ms = if s.connected && s.ghmods_active {
                    8
                } else if s.connected {
                    300
                } else {
                    500
                };
                *snap_bg.lock().unwrap() = s;
                thread::sleep(Duration::from_millis(sleep_ms));
            }
        });

        Some(Self { tx, rx, snap, stop, handle: Some(handle) })
    }
}

impl Drop for RuntimeWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(RtCmd::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct LunarApp {
    root: PathBuf,
    cfg: LauncherConfig,
    mods: Vec<ModManifest>,
    selected_id: Option<String>,
    selected_toml: String,
    custom_registry: Vec<(String, i64)>,
    order_err: String,
    search: String,
    tab: Tab,
    status_ok: bool,
    status_line: String,
    logs: Vec<LogEntry>,
    keyart: Option<TextureHandle>,
    worker: Option<RuntimeWorker>,
    telemetry: TelemetrySnapshot,
    last_log_seq: u64,
}

impl LunarApp {
    fn new(cc: &eframe::CreationContext<'_>, root: PathBuf) -> Self {
        install_fonts(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);
        let keyart = load_keyart_texture(&cc.egui_ctx);
        let cfg = LauncherConfig::load(&root.join("lunar-gh.json"), &root);
        let worker = RuntimeWorker::spawn(
            root.join("mods"),
            root.join("specs"),
            root.join("iso_work").join("poc_hostfs"),
        );
        let telemetry = worker
            .as_ref()
            .map(|w| w.snap.lock().unwrap().clone())
            .unwrap_or_default();
        let mut app = Self {
            root,
            cfg,
            mods: Vec::new(),
            selected_id: None,
            selected_toml: String::new(),
            custom_registry: Vec::new(),
            order_err: String::new(),
            search: String::new(),
            tab: Tab::Mods,
            status_ok: true,
            status_line: "Ready — Original God Hand ISO stays untouched.".into(),
            logs: vec![LogEntry { ok: true, text: "Lunar-GH ready (SLUS-21503 · 128 MB EE RAM · Lua 5.4 + 10,553 symbols).".into() }],
            keyart,
            worker,
            telemetry,
            last_log_seq: 0,
        };
        app.refresh_all();
        app
    }

    fn reload_lua_runtime(&mut self) {
        let mods_dir = self.root.join("mods");
        if let Some(w) = &self.worker {
            let _ = w.tx.send(RtCmd::Reload(mods_dir));
        }
    }

    fn refresh_all(&mut self) {
        self.mods = list_all_mods(&self.root.join("mods"));
        let enabled: Vec<_> = self.mods.iter().filter(|m| m.enabled).cloned().collect();
        self.order_err = resolve_load_order(enabled).err().unwrap_or_default();
        if self.selected_id.is_none() || !self.mods.iter().any(|m| Some(&m.id) == self.selected_id.as_ref()) {
            self.selected_id = self.mods.first().map(|m| m.id.clone());
        }
        self.reload_preview();
        self.reload_registry();
        self.reload_lua_runtime();
    }

    fn reload_preview(&mut self) {
        self.selected_toml = self
            .selected_id
            .as_ref()
            .and_then(|id| self.mods.iter().find(|x| &x.id == id))
            .map(|m| {
                let toml = fs::read_to_string(m.dir.join("patches.toml")).ok();
                let lua = fs::read_to_string(m.dir.join("main.lua")).ok();
                match (toml, lua) {
                    (Some(t), Some(l)) => format!("-- patches.toml --\n{}\n\n-- main.lua --\n{}", t.trim(), l.trim()),
                    (Some(t), None) => t,
                    (None, Some(l)) => l,
                    (None, None) => "# No patches.toml or main.lua in this mod folder.".into(),
                }
            })
            .unwrap_or_else(|| "# Select a mod.".into());
    }

    fn reload_registry(&mut self) {
        self.custom_registry.clear();
        let rp = self.root.join("iso_work").join("poc_hostfs").join("registry.json");
        if let Ok(txt) = fs::read_to_string(&rp) {
            if let Ok(v) = parse_json(&txt) {
                if let Some(tm) = v.as_obj().and_then(|o| o.get("techniques")).and_then(|x| x.as_obj()) {
                    for (k, val) in tm {
                        if let Some(id) = val.as_i64() {
                            if id >= 120 { self.custom_registry.push((k.clone(), id)); }
                        }
                    }
                }
            }
        }
        self.custom_registry.sort_by_key(|(_, id)| *id);
    }

    fn run_build(&mut self, launch_pcsx2: bool) {
        let mods_dir = self.root.join("mods");
        let vc = self.root.join("iso_work").join("vanilla_cache");
        let specs = self.root.join("specs");
        let out = self.root.join("iso_work").join("poc_hostfs");
        let tex = if self.cfg.textures_dir.is_empty() { None } else { Some(PathBuf::from(&self.cfg.textures_dir)) };
        let iso = if self.cfg.iso_path.is_empty() { None } else { Some(PathBuf::from(&self.cfg.iso_path)) };

        match compile_mods(&mods_dir, &vc, &specs, &out, tex.as_deref(), iso.as_deref()) {
            Ok(rep) => {
                self.reload_registry();
                let mut msg = format!(
                    "Compiled {} mod(s) · {} file(s) · {} tech & {} roulette patches",
                    rep.mods_loaded.len(), rep.merged_files.len(), rep.technique_patches, rep.roulette_patches
                );
                if launch_pcsx2 {
                    match Command::new(&self.cfg.pcsx2_path)
                        .args(["-fastboot", "-elf"])
                        .arg(out.join("SLUS_215.03"))
                        .arg("--")
                        .arg(&self.cfg.iso_path)
                        .spawn()
                    {
                        Ok(_) => msg.push_str(" · PCSX2 launched"),
                        Err(e) => {
                            let err = format!("PCSX2 launch failed: {}", e);
                            self.status_ok = false;
                            self.status_line = err.clone();
                            self.logs.push(LogEntry { ok: false, text: err });
                            return;
                        }
                    }
                }
                self.status_ok = true;
                self.status_line = msg.clone();
                self.logs.push(LogEntry { ok: true, text: msg });
            }
            Err(e) => {
                let err = format!("Build error: {}", e);
                self.status_ok = false;
                self.status_line = err.clone();
                self.logs.push(LogEntry { ok: false, text: err });
            }
        }
    }
}

impl eframe::App for LunarApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Re-assert dark celestial theme so OS light mode never overrides widgets
        if !ctx.style().visuals.dark_mode {
            apply_theme(ctx);
        }
        if let Some(w) = &self.worker {
            while let Ok(rep) = w.rx.try_recv() {
                match rep {
                    RtReply::Reloaded(Ok(names)) => {
                        let msg = format!("Hot-reloaded {} Lua mod(s): {:?}", names.len(), names);
                        self.status_ok = true;
                        self.status_line = msg.clone();
                        self.logs.push(LogEntry { ok: true, text: msg });
                    }
                    RtReply::Reloaded(Err(e)) => {
                        self.status_ok = false;
                        self.status_line = e.clone();
                        self.logs.push(LogEntry { ok: false, text: e });
                    }
                }
            }
            self.telemetry = w.snap.lock().unwrap().clone();
            if self.telemetry.log_seq > self.last_log_seq {
                for (seq, msg) in &self.telemetry.logs {
                    if *seq > self.last_log_seq {
                        let is_err = msg.contains("[ERROR]") || msg.contains("error");
                        self.logs.push(LogEntry { ok: !is_err, text: msg.clone() });
                    }
                }
                self.last_log_seq = self.telemetry.log_seq;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(if self.telemetry.connected { 33 } else { 100 }));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_NIGHT).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                let win = ui.max_rect();
                let p = ui.painter().clone();

                // 1. Full-bleed celestial midnight & shattered moon backdrop
                if let Some(tex) = &self.keyart {
                    let ts = tex.size_vec2();
                    let scale = (win.width() / ts.x).max(win.height() / ts.y);
                    let dw = ts.x * scale;
                    let dh = ts.y * scale;
                    let ux = ((dw - win.width()) * 0.5) / dw;
                    let uy = ((dh - win.height()) * 0.5) / dh;
                    let uv = Rect::from_min_max(Pos2::new(ux, uy), Pos2::new(1.0 - ux, 1.0 - uy));
                    p.image(tex.id(), win, uv, Color32::WHITE);
                }

                // 2. Subtle floating silver & pale-gold starlight dust
                let t = ui.input(|i| i.time) as f32;
                for i in 0..24 {
                    let fi = i as f32;
                    let bx = ((fi * 91.7).sin() * 0.5 + 0.5).clamp(0.08, 0.98);
                    let prog = (t * (0.012 + (fi % 4.0) * 0.004) + fi * 0.23) % 1.0;
                    let x = win.left() + (bx + (t * 0.4 + fi).sin() * 0.008) * win.width();
                    let y = win.bottom() - prog * win.height();
                    let a = (((1.0 - prog) * prog * 4.0).clamp(0.0, 1.0) * 140.0) as u8;
                    let r = 1.1 + (fi % 3.0) * 0.55;
                    let col = if i % 3 == 0 {
                        Color32::from_rgba_unmultiplied(232, 196, 104, a)
                    } else {
                        Color32::from_rgba_unmultiplied(166, 202, 255, a)
                    };
                    p.circle_filled(Pos2::new(x, y), r, col);
                }

                // 3. Far-Left Frosted Vertical Navigation Rail (80px)
                let rail_rect = Rect::from_min_max(win.min, Pos2::new(win.left() + 80.0, win.bottom()));
                p.rect_filled(rail_rect, CornerRadius::ZERO, GLASS_RAIL);
                p.line_segment([rail_rect.right_top(), rail_rect.right_bottom()], Stroke::new(1.0_f32, RIM_SOFT));
                self.ui_left_rail(ui, rail_rect);

                // 4. Right Main Column: Open Atmospheric Hero Stage + Floating Glass Deck
                let main_left = rail_rect.right();
                let hero_h = 186.0;
                let hero_rect = Rect::from_min_max(
                    Pos2::new(main_left + 26.0, win.top() + 18.0),
                    Pos2::new(win.right() - 26.0, win.top() + hero_h),
                );
                self.ui_top_hero(ui, hero_rect);

                let deck_rect = Rect::from_min_max(
                    Pos2::new(main_left + 24.0, win.top() + hero_h + 6.0),
                    Pos2::new(win.right() - 24.0, win.bottom() - 20.0),
                );
                p.rect(
                    deck_rect,
                    CornerRadius::same(14),
                    GLASS_DECK,
                    Stroke::new(1.0_f32, RIM_BLUE),
                    StrokeKind::Inside,
                );
                p.line_segment(
                    [Pos2::new(deck_rect.left() + 18.0, deck_rect.top() + 1.0), Pos2::new(deck_rect.right() - 18.0, deck_rect.top() + 1.0)],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(170, 204, 255, 55)),
                );

                let deck_inner = deck_rect.shrink2(Vec2::new(22.0, 18.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(deck_inner), |ui| {
                    match self.tab {
                        Tab::Mods => self.ui_deck_mods(ui),
                        Tab::Home => self.ui_deck_home(ui),
                        Tab::Paths => self.ui_deck_paths(ui),
                        Tab::Registry => self.ui_deck_registry(ui),
                        Tab::Log => self.ui_deck_log(ui),
                    }
                });
            });
    }
}

impl LunarApp {
    fn ui_left_rail(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let p = ui.painter().clone();
        paint_lunar_emblem(&p, Pos2::new(rect.center().x, rect.top() + 44.0));

        let items = [
            (Tab::Mods, "Mods"),
            (Tab::Home, "Overview"),
            (Tab::Paths, "Paths"),
            (Tab::Registry, "Registry"),
            (Tab::Log, "Log"),
        ];
        let mut y = rect.top() + 98.0;
        for (tab, lbl) in items {
            let active = self.tab == tab;
            let btn_rect = Rect::from_min_size(Pos2::new(rect.left() + 8.0, y), Vec2::new(64.0, 56.0));
            let resp = ui.interact(btn_rect, ui.id().with(lbl), Sense::click());
            if active {
                p.rect_filled(btn_rect, CornerRadius::same(10), Color32::from_rgba_unmultiplied(30, 44, 76, 175));
                let pill = Rect::from_min_size(Pos2::new(rect.left(), y + 14.0), Vec2::new(3.5, 28.0));
                p.rect_filled(pill, CornerRadius::same(2), LUNAR_GOLD);
            } else if resp.hovered() {
                p.rect_filled(btn_rect, CornerRadius::same(10), Color32::from_rgba_unmultiplied(24, 34, 58, 120));
            }
            let col = if active { LUNAR_GOLD } else if resp.hovered() { TEXT_SNOW } else { TEXT_MIST };
            paint_rail_icon(&p, Pos2::new(btn_rect.center().x, btn_rect.top() + 20.0), tab, col);
            p.text(
                Pos2::new(btn_rect.center().x, btn_rect.bottom() - 12.0),
                Align2::CENTER_CENTER,
                lbl,
                FontId::proportional(10.5),
                col,
            );
            if resp.clicked() { self.tab = tab; }
            y += 64.0;
        }

        p.text(
            Pos2::new(rect.center().x, rect.bottom() - 20.0),
            Align2::CENTER_CENTER,
            "v0.1.0",
            FontId::proportional(10.5),
            TEXT_DIM,
        );
    }

    fn ui_top_hero(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let p = ui.painter().clone();

        let lx = rect.left() + 4.0;
        p.text(
            Pos2::new(lx, rect.top() + 14.0),
            Align2::LEFT_TOP,
            "GOD HAND   //   SLUS-21503   //   PCSX2",
            display_font(11.0),
            LUNAR_GOLD,
        );

        let wm_y = rect.top() + 34.0;
        let f_wm = display_font(40.0);
        let lunar_g = p.layout_no_wrap("LUNAR".into(), f_wm.clone(), TEXT_SNOW);
        p.text(Pos2::new(lx + 2.0, wm_y + 3.0), Align2::LEFT_TOP, "LUNAR", f_wm.clone(), Color32::from_rgba_unmultiplied(0, 0, 0, 170));
        p.text(Pos2::new(lx, wm_y), Align2::LEFT_TOP, "LUNAR", f_wm.clone(), TEXT_SNOW);
        let gh_x = lx + lunar_g.size().x + 2.0;
        p.text(Pos2::new(gh_x + 2.0, wm_y + 3.0), Align2::LEFT_TOP, "-GH", f_wm.clone(), Color32::from_rgba_unmultiplied(0, 0, 0, 170));
        p.text(Pos2::new(gh_x, wm_y), Align2::LEFT_TOP, "-GH", f_wm, LUNAR_GOLD);

        let enabled_cnt = self.mods.iter().filter(|m| m.enabled).count();
        let iso_ok = Path::new(&self.cfg.iso_path).exists();
        let pcsx2_ok = Path::new(&self.cfg.pcsx2_path).exists();

        p.text(
            Pos2::new(lx, rect.top() + 88.0),
            Align2::LEFT_TOP,
            "Non-destructive mod loader · 128 MB EE RAM · DJB2 HostFS",
            FontId::proportional(13.0),
            TEXT_MIST,
        );

        let status_rect = Rect::from_min_max(Pos2::new(lx, rect.bottom() - 40.0), Pos2::new(rect.right() - 430.0, rect.bottom() - 8.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(status_rect), |ui| {
            ui.horizontal_centered(|ui| {
                let pine_txt = if self.telemetry.connected {
                    format!("PINE Room 0x{:03X} · {} em", self.telemetry.room_id, self.telemetry.enemy_count)
                } else {
                    "PINE standby".into()
                };
                for (dot_col, txt) in [
                    (LUNAR_GOLD, format!("{} active mod(s)", enabled_cnt)),
                    (if iso_ok { OK_MINT } else { ERR_CORAL }, if iso_ok { "ISO verified".into() } else { "ISO missing".into() }),
                    (if pcsx2_ok { OK_MINT } else { ERR_CORAL }, if pcsx2_ok { "PCSX2 ready".into() } else { "PCSX2 missing".into() }),
                    (if self.telemetry.connected { OK_MINT } else { STAR_BLUE }, pine_txt),
                ] {
                    let (dr, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                    ui.painter().circle_filled(dr.center(), 3.5, dot_col);
                    ui.label(RichText::new(txt).size(12.0).color(TEXT_SNOW));
                    ui.add_space(8.0);
                }
            });
        });

        let cta_rect = Rect::from_min_max(
            Pos2::new(rect.right() - 425.0, rect.bottom() - 86.0),
            Pos2::new(rect.right(), rect.bottom() - 10.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(cta_rect), |ui| {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                ui.horizontal(|ui| {
                    let can_run = self.order_err.is_empty();
                    let reload_btn = egui::Button::new(RichText::new("Hot-Reload").size(12.5).strong().color(STAR_BLUE))
                        .fill(GLASS_BTN)
                        .stroke(Stroke::new(1.0_f32, RIM_BLUE))
                        .corner_radius(CornerRadius::same(9))
                        .min_size(Vec2::new(88.0, 44.0));
                    if ui.add(reload_btn).on_hover_text("Reload all main.lua scripts live via PINE").clicked() {
                        self.reload_lua_runtime();
                    }
                    ui.add_space(4.0);
                    let build_btn = egui::Button::new(RichText::new("Build").size(13.0).strong().color(TEXT_SNOW))
                        .fill(GLASS_BTN)
                        .stroke(Stroke::new(1.0_f32, RIM_BLUE))
                        .corner_radius(CornerRadius::same(9))
                        .min_size(Vec2::new(74.0, 44.0));
                    if ui.add_enabled(can_run, build_btn).clicked() {
                        self.run_build(false);
                    }
                    ui.add_space(5.0);
                    let launch_btn = egui::Button::new(RichText::new("LAUNCH GAME").font(display_font(13.5)).color(BG_NIGHT))
                        .fill(if can_run { LUNAR_GOLD } else { Color32::from_rgb(82, 78, 66) })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(9))
                        .min_size(Vec2::new(154.0, 44.0));
                    if ui.add_enabled(can_run, launch_btn).clicked() {
                        self.run_build(true);
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(&self.status_line)
                        .size(11.5)
                        .color(if self.status_ok { TEXT_MIST } else { ERR_CORAL }),
                );
            });
        });
    }

    fn ui_deck_mods(&mut self, ui: &mut egui::Ui) {
        if !self.order_err.is_empty() {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(64, 20, 26, 210))
                .stroke(Stroke::new(1.0_f32, ERR_CORAL))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.label(RichText::new(format!("Load Order Error: {}", self.order_err)).size(12.5).color(ERR_CORAL).strong());
                });
            ui.add_space(8.0);
        }

        let avail = ui.available_size();
        let left_w = (avail.x * 0.57).max(380.0);
        let right_w = (avail.x - left_w - 22.0).max(260.0);

        let mut action: Option<(PathBuf, &'static str, String)> = None;
        let mut clicked_id: Option<String> = None;

        ui.horizontal_top(|ui| {
            // Left inside glass deck: Mod Load Order
            ui.allocate_ui_with_layout(Vec2::new(left_w, avail.y), Layout::top_down(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("MOD LOAD ORDER").font(display_font(12.5)).color(LUNAR_GOLD));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if glass_button(ui, "Open mods/", 28.0).clicked() { open_path_os(&self.root.join("mods")); }
                        if glass_button(ui, "Refresh", 28.0).clicked() { self.refresh_all(); }
                        glass_input(ui, &mut self.search, "Search mods...", 168.0);
                    });
                });
                ui.add_space(10.0);

                egui::ScrollArea::vertical().id_salt("deck_mods_scroll").show(ui, |ui| {
                    let q = self.search.to_lowercase();
                    if self.mods.is_empty() {
                        ui.label(RichText::new("No mods installed yet. Place mod folders into mods/.").color(TEXT_MIST));
                    }
                    let card_inner_w = (left_w - 34.0).max(260.0);
                    // Reserve explicit room for index(24) + toggle(44) + arrows(64) + spacing so text NEVER collides
                    let text_col_w = (card_inner_w - 150.0).max(140.0);

                    for (idx, m) in self.mods.iter().enumerate() {
                        if !q.is_empty() && !m.name.to_lowercase().contains(&q) && !m.id.to_lowercase().contains(&q) {
                            continue;
                        }
                        let selected = self.selected_id.as_deref() == Some(m.id.as_str());
                        let fill = if selected { GLASS_CARD_SEL } else { GLASS_CARD };
                        let border = if selected { LUNAR_GOLD } else { RIM_SOFT };

                        ui.push_id(&m.id, |ui| {
                            egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0_f32, border))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(14, 11))
                                .show(ui, |ui| {
                                    ui.set_width(card_inner_w);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("{:02}", idx + 1))
                                                .monospace()
                                                .size(12.0)
                                                .color(if m.enabled { LUNAR_GOLD } else { TEXT_DIM }),
                                        );
                                        let mut en = m.enabled;
                                        if lunar_toggle(ui, &mut en).on_hover_cursor(egui::CursorIcon::PointingHand).changed() {
                                            action = Some((m.dir.clone(), "enabled", en.to_string()));
                                            clicked_id = Some(m.id.clone());
                                        }
                                        ui.add_space(4.0);

                                        // Constrained text column (clickable to select without stealing toggle/arrow clicks)
                                        let text_resp = ui.allocate_ui_with_layout(
                                            Vec2::new(text_col_w, 0.0),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        RichText::new(&m.name)
                                                            .size(14.0)
                                                            .strong()
                                                            .color(if m.enabled { TEXT_SNOW } else { TEXT_MIST }),
                                                    );
                                                    ui.label(RichText::new(format!("v{} · {}", m.version, m.prefix)).size(11.5).color(STAR_BLUE));
                                                });
                                                let sub = if m.description.is_empty() {
                                                    format!("by {} · priority {}", m.author, m.priority)
                                                } else {
                                                    m.description.clone()
                                                };
                                                ui.add(egui::Label::new(RichText::new(sub).size(11.5).color(TEXT_MIST)).wrap());
                                            },
                                        ).response;
                                        if text_resp.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                            clicked_id = Some(m.id.clone());
                                        }

                                        // Right-aligned crisp vector arrows
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if order_arrow_btn(ui, false, "Load later").clicked() {
                                                action = Some((m.dir.clone(), "priority", (m.priority + 10).to_string()));
                                            }
                                            if order_arrow_btn(ui, true, "Load earlier").clicked() {
                                                action = Some((m.dir.clone(), "priority", (m.priority - 10).to_string()));
                                            }
                                        });
                                    });
                                });
                        });
                        ui.add_space(7.0);
                    }
                });
            });

            // Vertical frosted hairline separator
            let sep_x = ui.cursor().left() + 8.0;
            let sep_top = ui.cursor().top();
            ui.painter().line_segment(
                [Pos2::new(sep_x, sep_top), Pos2::new(sep_x, sep_top + avail.y)],
                Stroke::new(1.0_f32, RIM_SOFT),
            );
            ui.add_space(18.0);

            // Right inside glass deck: Live Mod Inspector + patches.toml preview
            ui.allocate_ui_with_layout(Vec2::new(right_w, avail.y), Layout::top_down(Align::Min), |ui| {
                ui.label(RichText::new("MOD INSPECTOR").font(display_font(12.5)).color(STAR_BLUE));
                ui.add_space(6.0);
                if let Some(m) = self.selected_id.as_ref().and_then(|id| self.mods.iter().find(|x| &x.id == id)).cloned() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&m.name).size(16.0).strong().color(TEXT_SNOW));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(if m.enabled { "ACTIVE" } else { "DISABLED" })
                                    .size(11.0)
                                    .strong()
                                    .color(if m.enabled { OK_MINT } else { TEXT_DIM }),
                            );
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("id: {} · author: {} · prefix: {} · priority: {}", m.id, m.author, m.prefix, m.priority))
                                .size(11.5)
                                .color(TEXT_MIST),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if glass_button(ui, "Edit patches.toml", 28.0).clicked() { open_path_os(&m.dir.join("patches.toml")); }
                        if glass_button(ui, "Open Folder", 28.0).clicked() { open_path_os(&m.dir); }
                    });
                    ui.add_space(10.0);
                    egui::Frame::new()
                        .fill(GLASS_INPUT)
                        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new((right_w - 26.0).max(160.0), (avail.y - 145.0).max(120.0)));
                            egui::ScrollArea::both().id_salt("deck_toml_scroll").show(ui, |ui| {
                                ui.label(RichText::new(&self.selected_toml).monospace().size(11.5).color(Color32::from_rgb(196, 214, 242)));
                            });
                        });
                } else {
                    ui.label(RichText::new("Select a mod on the left to inspect its patches.toml.").color(TEXT_MIST));
                }
            });
        });

        if let Some(id) = clicked_id {
            self.selected_id = Some(id);
            self.reload_preview();
        }
        if let Some((dir, key, val)) = action {
            if let Err(e) = patch_json_field(&dir, key, &val) {
                self.status_ok = false;
                self.status_line = format!("Failed updating mod.json: {}", e);
            } else {
                self.refresh_all();
            }
        }
    }

    fn ui_deck_home(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("SYSTEM OVERVIEW").font(display_font(13.0)).color(LUNAR_GOLD));
        ui.add_space(12.0);
        let enabled = self.mods.iter().filter(|m| m.enabled).count();
        let cards = [
            ("Active Mods", format!("{} / {}", enabled, self.mods.len()), "Resolved deterministically by dependencies & priority."),
            ("HostFS Fast-Filter", "DJB2 @ 0x02012000".into(), "Bypasses unmodified vanilla files in 0 ms — instant boot."),
            ("128 MB EE RAM", "0x02000000 / 0x02100000".into(), "Runtime MIPS hook core + relocated Roulette table."),
            ("Dynamic Registry", format!("{} Custom IDs", self.custom_registry.len()), "Persistent String-Key -> ID mapping with zero collisions."),
        ];

        // Compute width outside rows and clamp safely >= 120px (prevents negative-width panic)
        let total_w = ui.available_width().max(300.0);
        let card_outer_w = ((total_w - 14.0) * 0.5).max(140.0);
        let card_inner_w = (card_outer_w - 34.0).max(100.0);

        for row in cards.chunks(2) {
            ui.horizontal(|ui| {
                for (i, (title, val, desc)) in row.iter().enumerate() {
                    if i > 0 { ui.add_space(14.0); }
                    egui::Frame::new()
                        .fill(GLASS_CARD)
                        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(card_inner_w, 96.0));
                            ui.set_max_width(card_inner_w);
                            ui.label(RichText::new(*title).size(12.0).color(STAR_BLUE));
                            ui.label(RichText::new(val).font(display_font(20.0)).color(TEXT_SNOW));
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(RichText::new(*desc).size(11.5).color(TEXT_MIST)).wrap());
                        });
                }
            });
            ui.add_space(14.0);
        }

        ui.add_space(4.0);
        ui.label(RichText::new("MOD POWERUPS & LIVE TELEMETRY").font(display_font(12.5)).color(STAR_BLUE));
        ui.add_space(8.0);
        let powerups = self.telemetry.powerups.clone();
        if powerups.is_empty() {
            ui.label(RichText::new("No custom powerups registered yet. Add [[powerup]] in patches.toml or GHMODS.Powerup.register(...) in main.lua.").size(12.0).color(TEXT_MIST));
        } else {
            egui::ScrollArea::vertical().id_salt("home_powerups_scroll").show(ui, |ui| {
                for pu in &powerups {
                    egui::Frame::new()
                        .fill(if pu.active { GLASS_CARD_SEL } else { GLASS_CARD })
                        .stroke(Stroke::new(1.0_f32, if pu.active { LUNAR_GOLD } else { RIM_SOFT }))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(14, 9))
                        .show(ui, |ui| {
                            ui.set_width(total_w - 28.0);
                            ui.horizontal(|ui| {
                                let mut on = pu.active;
                                if lunar_toggle(ui, &mut on).on_hover_cursor(egui::CursorIcon::PointingHand).changed() {
                                    if let Some(w) = &self.worker {
                                        let _ = w.tx.send(RtCmd::TogglePowerup(pu.id.clone()));
                                    }
                                }
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(format!("{}  ({})", pu.name, pu.mod_id)).size(13.0).strong().color(TEXT_SNOW));
                                    if !pu.description.is_empty() {
                                        ui.label(RichText::new(&pu.description).size(11.5).color(TEXT_MIST));
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            });
        }
    }

    fn ui_deck_paths(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("EMULATOR & DISC PATHS").font(display_font(13.0)).color(LUNAR_GOLD));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let save = egui::Button::new(RichText::new("Save Paths").size(12.5).strong().color(BG_NIGHT))
                    .fill(LUNAR_GOLD)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(7))
                    .min_size(Vec2::new(118.0, 32.0));
                if ui.add(save).clicked() {
                    match self.cfg.save(&self.root.join("lunar-gh.json")) {
                        Ok(()) => {
                            self.status_ok = true;
                            self.status_line = "Paths saved to lunar-gh.json".into();
                            self.logs.push(LogEntry { ok: true, text: "Saved lunar-gh.json".into() });
                        }
                        Err(e) => {
                            self.status_ok = false;
                            self.status_line = format!("Save failed: {}", e);
                        }
                    }
                }
            });
        });
        ui.add_space(12.0);
        let fw = (ui.available_width() - 106.0).max(260.0);

        // PCSX2
        ui.horizontal(|ui| {
            ui.label(RichText::new("PCSX2 Executable").size(13.0).strong());
            let ok = Path::new(&self.cfg.pcsx2_path).exists();
            ui.label(RichText::new(if ok { "● Found" } else { "● Missing" }).size(11.5).color(if ok { OK_MINT } else { ERR_CORAL }));
        });
        ui.horizontal(|ui| {
            glass_input(ui, &mut self.cfg.pcsx2_path, "Select pcsx2-qt.exe...", fw);
            if glass_button(ui, "Browse...", 31.0).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Executable", &["exe", "AppImage"]).pick_file() {
                    self.cfg.pcsx2_path = p.display().to_string();
                }
            }
        });
        ui.add_space(12.0);

        // ISO
        ui.horizontal(|ui| {
            ui.label(RichText::new("God Hand (USA) ISO — SLUS-21503 (Read-Only)").size(13.0).strong());
            let ok = Path::new(&self.cfg.iso_path).exists();
            ui.label(RichText::new(if ok { "● Found" } else { "● Missing" }).size(11.5).color(if ok { OK_MINT } else { ERR_CORAL }));
        });
        ui.horizontal(|ui| {
            glass_input(ui, &mut self.cfg.iso_path, "Select God Hand (USA).iso...", fw);
            if glass_button(ui, "Browse...", 31.0).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("PS2 Disc Image", &["iso", "chd"]).pick_file() {
                    self.cfg.iso_path = p.display().to_string();
                }
            }
        });
        ui.add_space(12.0);

        // Textures
        ui.label(RichText::new("PCSX2 HD Texture Replacement Folder (Optional)").size(13.0).strong());
        ui.horizontal(|ui| {
            glass_input(ui, &mut self.cfg.textures_dir, "Optional replacements folder...", fw);
            if glass_button(ui, "Browse...", 31.0).clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.cfg.textures_dir = p.display().to_string();
                }
            }
        });
    }

    fn ui_deck_registry(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("PERSISTENT KEY -> ID REGISTRY").font(display_font(13.0)).color(LUNAR_GOLD));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if glass_button(ui, "Reload", 28.0).clicked() { self.reload_registry(); }
            });
        });
        ui.add_space(10.0);
        if self.custom_registry.is_empty() {
            ui.label(RichText::new("Click Build to generate custom technique IDs in registry.json.").color(TEXT_MIST));
        } else {
            for (k, id) in &self.custom_registry {
                egui::Frame::new()
                    .fill(GLASS_CARD)
                    .stroke(Stroke::new(1.0_f32, RIM_SOFT))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(k).monospace().size(13.0).color(TEXT_SNOW));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("Technique ID #{}", id)).monospace().size(12.5).color(LUNAR_GOLD));
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        }
    }

    fn ui_deck_log(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("BUILD & LAUNCH CONSOLE").font(display_font(13.0)).color(LUNAR_GOLD));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if glass_button(ui, "Clear", 28.0).clicked() { self.logs.clear(); }
            });
        });
        ui.add_space(8.0);
        egui::Frame::new()
            .fill(GLASS_INPUT)
            .stroke(Stroke::new(1.0_f32, RIM_SOFT))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical().id_salt("deck_log_scroll").show(ui, |ui| {
                    for e in &self.logs {
                        ui.label(
                            RichText::new(&e.text)
                                .monospace()
                                .size(12.0)
                                .color(if e.ok { OK_MINT } else { ERR_CORAL }),
                        );
                    }
                });
            });
    }
}

pub fn run_native_gui(root: PathBuf) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Lunar-GH")
            .with_inner_size([1180.0, 700.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Lunar-GH",
        options,
        Box::new(move |cc| Ok(Box::new(LunarApp::new(cc, root)))),
    )
    .map_err(|e| format!("GUI error: {}", e))
}
