//! Host mod orchestrator: `mod.json` + `patches.toml` compiler, dependency resolver & Key->ID Registry.
//! Modders author readable JSON/TOML/Lua files inside `mods/<mod_id>/`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::iso_mini::extract_iso_file;
use crate::poc_core::{
    build_ghmods_core_bin, build_manifest_bin, build_runtime_bin, patch_boot_elf_for_hostfs,
    patch_elf_dynamic_tables, RUNTIME_FLAG_INF_HEALTH, RUNTIME_FLAG_INF_ROULETTE,
};
use crate::DatArchive;

const SLD_DAT_ENTRIES: [usize; 2] = [4, 5];
const MAX_SKILL_SLOTS: u32 = 128; // cCoreSave.skill[0x80] hard boundary before god_reel_mask (+0x130)
const ROULETTE_TABLE_VA: u32 = 0x0042_AD58;
const ROULETTE_COUNT: usize = 31;
const ELF_BASE_VA: u32 = 0x0010_0000;
const ELF_FILE_OFF: usize = 0x1000;

// ---- Zero-dependency RFC 8259 JSON value, parser, and serializer ----

#[derive(Debug, Clone, PartialEq)]
pub enum JsonVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(BTreeMap<String, JsonVal>),
}

impl JsonVal {
    pub fn as_str(&self) -> Option<&str> {
        match self { JsonVal::Str(s) => Some(s), _ => None }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonVal::Int(n) => Some(*n),
            JsonVal::Float(f) => Some(*f as i64),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonVal::Float(f) => Some(*f),
            JsonVal::Int(n) => Some(*n as f64),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self { JsonVal::Bool(b) => Some(*b), _ => None }
    }
    pub fn as_arr(&self) -> Option<&[JsonVal]> {
        match self { JsonVal::Arr(a) => Some(a), _ => None }
    }
    pub fn as_obj(&self) -> Option<&BTreeMap<String, JsonVal>> {
        match self { JsonVal::Obj(m) => Some(m), _ => None }
    }
    pub fn as_obj_mut(&mut self) -> Option<&mut BTreeMap<String, JsonVal>> {
        match self { JsonVal::Obj(m) => Some(m), _ => None }
    }
    pub fn to_pretty_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out, 0);
        out.push('\n');
        out
    }
    fn write_json(&self, out: &mut String, indent: usize) {
        match self {
            JsonVal::Null => out.push_str("null"),
            JsonVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsonVal::Int(n) => out.push_str(&n.to_string()),
            JsonVal::Float(f) => {
                if f.is_finite() { out.push_str(&f.to_string()); } else { out.push_str("null"); }
            }
            JsonVal::Str(s) => write_json_escaped(out, s),
            JsonVal::Arr(a) => {
                if a.is_empty() { out.push_str("[]"); return; }
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 { out.push_str(", "); }
                    v.write_json(out, indent);
                }
                out.push(']');
            }
            JsonVal::Obj(m) => {
                if m.is_empty() { out.push_str("{}"); return; }
                out.push_str("{\n");
                let pad = "  ".repeat(indent + 1);
                for (i, (k, v)) in m.iter().enumerate() {
                    out.push_str(&pad);
                    write_json_escaped(out, k);
                    out.push_str(": ");
                    v.write_json(out, indent + 1);
                    if i + 1 < m.len() { out.push(','); }
                    out.push('\n');
                }
                out.push_str(&"  ".repeat(indent));
                out.push('}');
            }
        }
    }
}

pub fn write_json_escaped(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

struct JsonParser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\r' | b'\n') {
            self.i += 1;
        }
    }
    fn parse_val(&mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        let b = *self.s.get(self.i).ok_or("unexpected EOF in JSON")?;
        match b {
            b'"' => Ok(JsonVal::Str(self.parse_str()?)),
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b't' => self.expect(b"true").map(|_| JsonVal::Bool(true)),
            b'f' => self.expect(b"false").map(|_| JsonVal::Bool(false)),
            b'n' => self.expect(b"null").map(|_| JsonVal::Null),
            b'-' | b'0'..=b'9' => self.parse_int(),
            _ => Err(format!("unexpected JSON byte '{}' at {}", b as char, self.i)),
        }
    }
    fn expect(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.s[self.i..].starts_with(lit) {
            self.i += lit.len();
            Ok(())
        } else {
            Err(format!("expected {:?} at {}", std::str::from_utf8(lit).unwrap_or(""), self.i))
        }
    }
    fn parse_str(&mut self) -> Result<String, String> {
        self.i += 1; // opening '"'
        let mut out = String::new();
        let mut seg_start = self.i;
        while self.i < self.s.len() {
            let b = self.s[self.i];
            match b {
                b'"' => {
                    let tail = std::str::from_utf8(&self.s[seg_start..self.i]).map_err(|e| e.to_string())?;
                    out.push_str(tail);
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    let head = std::str::from_utf8(&self.s[seg_start..self.i]).map_err(|e| e.to_string())?;
                    out.push_str(head);
                    self.i += 1;
                    let esc = *self.s.get(self.i).ok_or("unterminated JSON escape")?;
                    self.i += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            if self.i + 4 > self.s.len() {
                                return Err("truncated \\u escape".into());
                            }
                            let hex = std::str::from_utf8(&self.s[self.i..self.i + 4]).map_err(|e| e.to_string())?;
                            let cp = u16::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
                            self.i += 4;
                            if (0xD800..=0xDBFF).contains(&cp)
                                && self.i + 6 <= self.s.len()
                                && self.s[self.i] == b'\\'
                                && self.s[self.i + 1] == b'u'
                            {
                                let hex2 = std::str::from_utf8(&self.s[self.i + 2..self.i + 6]).map_err(|e| e.to_string())?;
                                let low = u16::from_str_radix(hex2, 16).map_err(|e| e.to_string())?;
                                self.i += 6;
                                let full = 0x10000 + (((cp as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                out.push(char::from_u32(full).unwrap_or('\u{FFFD}'));
                            } else {
                                out.push(char::from_u32(cp as u32).unwrap_or('\u{FFFD}'));
                            }
                        }
                        _ => out.push(esc as char),
                    }
                    seg_start = self.i;
                }
                _ => self.i += 1,
            }
        }
        Err("unterminated JSON string".into())
    }
    fn parse_int(&mut self) -> Result<JsonVal, String> {
        let start = self.i;
        let mut is_float = false;
        if self.s[self.i] == b'-' { self.i += 1; }
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() { self.i += 1; }
        if self.i < self.s.len() && self.s[self.i] == b'.' {
            is_float = true;
            self.i += 1;
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() { self.i += 1; }
        }
        if self.i < self.s.len() && matches!(self.s[self.i], b'e' | b'E') {
            is_float = true;
            self.i += 1;
            if self.i < self.s.len() && matches!(self.s[self.i], b'+' | b'-') { self.i += 1; }
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() { self.i += 1; }
        }
        let s = std::str::from_utf8(&self.s[start..self.i]).map_err(|e| e.to_string())?;
        if is_float {
            Ok(JsonVal::Float(s.parse::<f64>().map_err(|e| e.to_string())?))
        } else {
            Ok(JsonVal::Int(s.parse::<i64>().map_err(|e| e.to_string())?))
        }
    }
    fn parse_arr(&mut self) -> Result<JsonVal, String> {
        self.i += 1;
        let mut arr = Vec::new();
        self.skip_ws();
        if self.s.get(self.i) == Some(&b']') { self.i += 1; return Ok(JsonVal::Arr(arr)); }
        loop {
            arr.push(self.parse_val()?);
            self.skip_ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => { self.i += 1; return Ok(JsonVal::Arr(arr)); }
                _ => return Err(format!("expected ',' or ']' at {}", self.i)),
            }
        }
    }
    fn parse_obj(&mut self) -> Result<JsonVal, String> {
        self.i += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.s.get(self.i) == Some(&b'}') { self.i += 1; return Ok(JsonVal::Obj(map)); }
        loop {
            self.skip_ws();
            if self.s.get(self.i) != Some(&b'"') { return Err(format!("expected key at {}", self.i)); }
            let k = self.parse_str()?;
            self.skip_ws();
            if self.s.get(self.i) != Some(&b':') { return Err(format!("expected ':' at {}", self.i)); }
            self.i += 1;
            let v = self.parse_val()?;
            map.insert(k, v);
            self.skip_ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => { self.i += 1; return Ok(JsonVal::Obj(map)); }
                _ => return Err(format!("expected ',' or '}}' at {}", self.i)),
            }
        }
    }
}

pub fn parse_json(text: &str) -> Result<JsonVal, String> {
    let mut p = JsonParser { s: text.trim_start_matches('\u{FEFF}').as_bytes(), i: 0 };
    p.parse_val()
}

// ---- Minimal zero-dep TOML parser for `patches.toml` (`[[section]]` + `key = val`) ----

#[derive(Debug, Clone)]
pub struct TomlTable {
    pub kind: String,
    pub fields: BTreeMap<String, String>,
}

pub fn parse_patches_toml(text: &str) -> Result<Vec<TomlTable>, String> {
    let mut tables: Vec<TomlTable> = Vec::new();
    let mut current: Option<TomlTable> = None;
    for (lineno, raw) in text.trim_start_matches('\u{FEFF}').lines().enumerate() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() { continue; }
        if line.starts_with("[[") && line.ends_with("]]") {
            if let Some(t) = current.take() { tables.push(t); }
            let kind = line[2..line.len() - 2].trim().to_string();
            current = Some(TomlTable { kind, fields: BTreeMap::new() });
        } else if line.starts_with('[') && line.ends_with(']') {
            if let Some(t) = current.take() { tables.push(t); }
            let kind = line[1..line.len() - 1].trim().to_string();
            current = Some(TomlTable { kind, fields: BTreeMap::new() });
        } else if let Some((k, v)) = line.split_once('=') {
            let tbl = current.as_mut().ok_or_else(|| format!("line {}: key outside [[table]]", lineno + 1))?;
            let key = k.trim().to_string();
            let val = unquote_toml(v.trim());
            tbl.fields.insert(key, val);
        } else {
            return Err(format!("line {}: invalid TOML syntax: {}", lineno + 1, line));
        }
    }
    if let Some(t) = current { tables.push(t); }
    Ok(tables)
}

fn strip_toml_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut esc = false;
    for (idx, ch) in line.char_indices() {
        if esc { esc = false; continue; }
        match quote {
            Some('"') => match ch {
                '\\' => esc = true,
                '"' => quote = None,
                _ => {}
            },
            Some('\'') => if ch == '\'' { quote = None; },
            _ => match ch {
                '"' | '\'' => quote = Some(ch),
                '#' => return &line[..idx],
                _ => {}
            },
        }
    }
    line
}

fn unquote_toml(v: &str) -> String {
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1]
            .replace("\\n", "\n")
            .replace("\\r", "\r")
            .replace("\\t", "\t")
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

fn parse_u32_any(s: &str) -> Result<u32, String> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).map_err(|e| e.to_string())
    } else {
        s.parse::<u32>().map_err(|e| e.to_string())
    }
}

fn parse_i32_any(s: &str) -> Result<i32, String> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        i32::from_str_radix(hex, 16).map_err(|e| e.to_string())
    } else {
        s.parse::<i32>().map_err(|e| e.to_string())
    }
}

// ---- Mod Manifest (`mod.json`) & Topological Resolver ----

#[derive(Debug, Clone)]
pub struct ModManifest {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub prefix: String,
    pub priority: i32,
    pub dependencies: Vec<String>,
    pub conflicts: Vec<String>,
    pub provides: Vec<String>,
    pub target_serials: Vec<String>,
    pub enabled: bool,
    pub dir: PathBuf,
}

fn str_list(obj: &BTreeMap<String, JsonVal>, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(|v| v.as_arr())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

pub fn load_mod_manifest(mod_dir: &Path) -> Result<ModManifest, String> {
    let text = fs::read_to_string(mod_dir.join("mod.json"))
        .map_err(|e| format!("{}: read mod.json: {}", mod_dir.display(), e))?;
    let val = parse_json(&text)?;
    let obj = val.as_obj().ok_or("mod.json root must be an object")?;
    let id = obj.get("id").and_then(|v| v.as_str()).ok_or("mod.json missing 'id'")?.to_string();
    let prefix = obj.get("prefix").and_then(|v| v.as_str()).unwrap_or(&id).to_string();
    let mut target_serials = str_list(obj, "target_serials");
    if target_serials.is_empty() { target_serials.push("SLUS-21503".into()); }
    Ok(ModManifest {
        name: obj.get("name").and_then(|v| v.as_str()).unwrap_or(&id).to_string(),
        description: obj.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        version: obj.get("version").and_then(|v| v.as_str()).unwrap_or("0.1.0").to_string(),
        author: obj.get("author").and_then(|v| v.as_str()).unwrap_or("unknown").to_string(),
        prefix,
        priority: obj.get("priority").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
        dependencies: str_list(obj, "dependencies"),
        conflicts: str_list(obj, "conflicts"),
        provides: str_list(obj, "provides"),
        target_serials,
        enabled: obj.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
        id,
        dir: mod_dir.to_path_buf(),
    })
}

pub fn discover_mods(mods_dir: &Path) -> Result<Vec<ModManifest>, String> {
    if !mods_dir.exists() { return Ok(Vec::new()); }
    let mut out = Vec::new();
    for ent in fs::read_dir(mods_dir).map_err(|e| e.to_string())? {
        let p = ent.map_err(|e| e.to_string())?.path();
        if p.is_dir() && p.join("mod.json").exists() {
            let m = load_mod_manifest(&p)?;
            if m.enabled { out.push(m); }
        }
    }
    Ok(out)
}

/// Validates target serial, conflicts, dependencies (`provides`-aware), and sorts topologically by `(priority, id)`.
pub fn resolve_load_order(mods: Vec<ModManifest>) -> Result<Vec<ModManifest>, String> {
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut provider: HashMap<String, usize> = HashMap::new();
    for (idx, m) in mods.iter().enumerate() {
        if !m.target_serials.iter().any(|s| s == "SLUS-21503") {
            return Err(format!("mod '{}' does not target SLUS-21503", m.id));
        }
        if by_id.insert(m.id.clone(), idx).is_some() {
            return Err(format!("duplicate mod id '{}'", m.id));
        }
        provider.insert(m.id.clone(), idx);
        for p in &m.provides { provider.insert(p.clone(), idx); }
    }
    for m in &mods {
        for c in &m.conflicts {
            if let Some(&other) = provider.get(c) {
                if mods[other].id != m.id {
                    return Err(format!("mod '{}' conflicts with '{}'", m.id, mods[other].id));
                }
            }
        }
    }
    let n = mods.len();
    let mut indeg = vec![0usize; n];
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (idx, m) in mods.iter().enumerate() {
        for dep in &m.dependencies {
            let &d_idx = provider.get(dep)
                .ok_or_else(|| format!("mod '{}' missing dependency '{}'", m.id, dep))?;
            if d_idx != idx {
                adj[d_idx].push(idx);
                indeg[idx] += 1;
            }
        }
    }
    let mut ready: Vec<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut order = Vec::with_capacity(n);
    while !ready.is_empty() {
        ready.sort_by(|&a, &b| (mods[a].priority, &mods[a].id).cmp(&(mods[b].priority, &mods[b].id)));
        let cur = ready.remove(0);
        order.push(cur);
        for &nxt in &adj[cur] {
            indeg[nxt] -= 1;
            if indeg[nxt] == 0 { ready.push(nxt); }
        }
    }
    if order.len() != n {
        return Err("dependency cycle detected among mods".into());
    }
    Ok(order.into_iter().map(|i| mods[i].clone()).collect())
}

// ---- Persistent Key -> Integer-ID Registry ----

pub fn normalize_key(name: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    out.trim_end_matches('_').to_string()
}

#[derive(Debug, Default)]
pub struct Registry {
    pub techniques: BTreeMap<String, u32>,
    pub roulettes: BTreeMap<String, u32>,
    pub next_technique_id: u32,
    pub next_roulette_id: u32,
}

impl Registry {
    pub fn load_or_seed(registry_path: &Path, specs_dir: &Path) -> Result<Self, String> {
        let mut reg = Registry {
            techniques: BTreeMap::new(),
            roulettes: BTreeMap::new(),
            next_technique_id: 120,
            next_roulette_id: 31,
        };
        // Seed vanilla technique keys from specs/techniques_vanilla.json if present
        let tech_spec = specs_dir.join("techniques_vanilla.json");
        if tech_spec.exists() {
            let v = parse_json(&fs::read_to_string(&tech_spec).map_err(|e| e.to_string())?)?;
            if let Some(arr) = v.as_obj().and_then(|o| o.get("obtainable")).and_then(|x| x.as_arr()) {
                for item in arr {
                    if let Some(o) = item.as_obj() {
                        if let (Some(id), Some(name)) = (o.get("skill_id").and_then(|x| x.as_i64()), o.get("name").and_then(|x| x.as_str())) {
                            reg.techniques.insert(normalize_key(name), id as u32);
                        }
                    }
                }
            }
        }
        // Seed vanilla roulette keys from specs/roulette_vanilla.json if present
        let rou_spec = specs_dir.join("roulette_vanilla.json");
        if rou_spec.exists() {
            let v = parse_json(&fs::read_to_string(&rou_spec).map_err(|e| e.to_string())?)?;
            if let Some(arr) = v.as_obj().and_then(|o| o.get("entries")).and_then(|x| x.as_arr()) {
                for item in arr {
                    if let Some(o) = item.as_obj() {
                        if let Some(id) = o.get("id").and_then(|x| x.as_i64()) {
                            let id_u = id as u32;
                            reg.roulettes.entry(format!("roulette_{}", id_u)).or_insert(id_u);
                            if let Some(name) = o.get("name").and_then(|x| x.as_str()) {
                                reg.roulettes.insert(normalize_key(name), id_u);
                            }
                        }
                    }
                }
            }
        }
        // Merge existing persistent registry.json so mod IDs stay stable across runs
        if registry_path.exists() {
            let v = parse_json(&fs::read_to_string(registry_path).map_err(|e| e.to_string())?)?;
            if let Some(o) = v.as_obj() {
                if let Some(tm) = o.get("techniques").and_then(|x| x.as_obj()) {
                    for (k, val) in tm {
                        if let Some(id) = val.as_i64() {
                            let id = id as u32;
                            reg.techniques.insert(k.clone(), id);
                            if id >= reg.next_technique_id { reg.next_technique_id = id + 1; }
                        }
                    }
                }
                if let Some(rm) = o.get("roulettes").and_then(|x| x.as_obj()) {
                    for (k, val) in rm {
                        if let Some(id) = val.as_i64() {
                            let id = id as u32;
                            reg.roulettes.insert(k.clone(), id);
                            if id >= reg.next_roulette_id { reg.next_roulette_id = id + 1; }
                        }
                    }
                }
            }
        }
        Ok(reg)
    }

    pub fn get_or_alloc_technique(&mut self, key: &str) -> Result<u32, String> {
        if let Some(&id) = self.techniques.get(key) { return Ok(id); }
        if self.next_technique_id >= MAX_SKILL_SLOTS {
            return Err(format!(
                "custom technique limit reached (max {} slots in cCoreSave.skill) while allocating '{}'",
                MAX_SKILL_SLOTS, key
            ));
        }
        let id = self.next_technique_id;
        self.next_technique_id += 1;
        self.techniques.insert(key.to_string(), id);
        Ok(id)
    }

    pub fn get_or_alloc_roulette(&mut self, key: &str) -> u32 {
        if let Some(&id) = self.roulettes.get(key) { return id; }
        let id = self.next_roulette_id;
        self.next_roulette_id += 1;
        self.roulettes.insert(key.to_string(), id);
        id
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut tech = BTreeMap::new();
        for (k, v) in &self.techniques { tech.insert(k.clone(), JsonVal::Int(*v as i64)); }
        let mut rou = BTreeMap::new();
        for (k, v) in &self.roulettes { rou.insert(k.clone(), JsonVal::Int(*v as i64)); }
        let mut root = BTreeMap::new();
        root.insert("techniques".into(), JsonVal::Obj(tech));
        root.insert("roulettes".into(), JsonVal::Obj(rou));
        fs::write(path, JsonVal::Obj(root).to_pretty_json()).map_err(|e| e.to_string())
    }
}

// ---- Patch Compiler -> `mods_merged/` + `_manifest.bin` + patched `SLUS_215.03` ----

#[derive(Debug)]
pub struct BuildReport {
    pub mods_loaded: Vec<String>,
    pub merged_files: Vec<String>,
    pub technique_patches: usize,
    pub roulette_patches: usize,
    pub custom_techniques: Vec<(String, u32)>,
}

/// Reads a vanilla game file from `vanilla_cache`, auto-extracting it on demand from `iso_path` if missing.
pub fn read_vanilla_or_extract(vanilla_cache: &Path, iso_path: Option<&Path>, rel: &str) -> Result<Vec<u8>, String> {
    let cached = vanilla_cache.join(rel);
    if cached.exists() {
        return fs::read(&cached).map_err(|e| format!("read {}: {}", cached.display(), e));
    }
    let iso = iso_path.ok_or_else(|| {
        format!("missing {} (provide your God Hand ISO path so Lunar-GH can extract it non-destructively)", rel)
    })?;
    let bytes = extract_iso_file(iso, rel)?;
    if let Some(p) = cached.parent() {
        let _ = fs::create_dir_all(p);
    }
    let _ = fs::write(&cached, &bytes);
    Ok(bytes)
}

pub fn compile_mods(
    mods_dir: &Path,
    vanilla_cache: &Path,
    specs_dir: &Path,
    out_dir: &Path,
    pcsx2_textures_dir: Option<&Path>,
    iso_path: Option<&Path>,
) -> Result<BuildReport, String> {
    let mods = resolve_load_order(discover_mods(mods_dir)?)?;
    let merged_dir = out_dir.join("mods_merged");
    if merged_dir.exists() { fs::remove_dir_all(&merged_dir).map_err(|e| e.to_string())?; }
    fs::create_dir_all(&merged_dir).map_err(|e| e.to_string())?;

    let reg_path = out_dir.join("registry.json");
    let mut reg = Registry::load_or_seed(&reg_path, specs_dir)?;
    let mut elf = read_vanilla_or_extract(vanilla_cache, iso_path, "SLUS_215.03")?;
    let rou_off = (ROULETTE_TABLE_VA - ELF_BASE_VA) as usize + ELF_FILE_OFF;
    let mut roulette_table: Vec<u8> = elf[rou_off..rou_off + ROULETTE_COUNT * 20].to_vec();
    let mut dat_cache: HashMap<String, DatArchive> = HashMap::new();
    let mut merged_set: HashSet<String> = HashSet::new();

    let mut tech_patches = 0usize;
    let mut roulette_patches = 0usize;
    let mut custom_techniques = Vec::new();
    let mut runtime_flags: u32 = 0;
    let mut min_roulette_orbs: u32 = 3;
    let mut runtime_ops: Vec<(u32, u32, u32)> = Vec::new();

    for m in &mods {
        let pfile = m.dir.join("patches.toml");
        if !pfile.exists() { continue; }
        let tables = parse_patches_toml(&fs::read_to_string(&pfile).map_err(|e| e.to_string())?)?;
        for t in tables {
            match t.kind.as_str() {
                "technique" => {
                    if !dat_cache.contains_key("etc/core.bin") {
                        let bytes = read_vanilla_or_extract(vanilla_cache, iso_path, "etc/core.bin")?;
                        let dat = DatArchive::unpack(&bytes)
                            .map_err(|e| format!("etc/core.bin invalid DAT: {}", e))?;
                        dat_cache.insert("etc/core.bin".into(), dat);
                    }
                    let cb = dat_cache.get_mut("etc/core.bin").unwrap();
                    let skill_id: u32 = if let Some(id_s) = t.fields.get("skill_id") {
                        let id = parse_u32_any(id_s)?;
                        if id >= MAX_SKILL_SLOTS {
                            return Err(format!("mod '{}': skill_id {} exceeds limit {}", m.id, id, MAX_SKILL_SLOTS - 1));
                        }
                        id
                    } else if let Some(key) = t.fields.get("key") {
                        let norm = normalize_key(key);
                        if let Some(&id) = reg.techniques.get(&norm) {
                            id
                        } else {
                            let full_key = if norm.starts_with(&format!("{}_", m.prefix)) { norm } else { format!("{}_{}", m.prefix, norm) };
                            let new_id = reg.get_or_alloc_technique(&full_key)?;
                            custom_techniques.push((full_key, new_id));
                            new_id
                        }
                    } else {
                        return Err(format!("mod '{}': [[technique]] needs 'skill_id' or 'key'", m.id));
                    };

                    if skill_id < 120 {
                        apply_sld_patch(cb, skill_id, &t.fields)?;
                    } else {
                        let base_id = t.fields.get("base")
                            .and_then(|bk| reg.techniques.get(&normalize_key(bk)).copied())
                            .unwrap_or(0);
                        append_or_patch_custom_sld(cb, skill_id, base_id, &t.fields)?;
                    }
                    merged_set.insert("etc/core.bin".into());
                    tech_patches += 1;
                }
                "roulette" => {
                    let rid: usize = if let Some(id_s) = t.fields.get("id") {
                        parse_u32_any(id_s)? as usize
                    } else if let Some(key) = t.fields.get("key") {
                        let norm = normalize_key(key);
                        if let Some(&id) = reg.roulettes.get(&norm) {
                            id as usize
                        } else {
                            let full_key = if norm.starts_with(&format!("{}_", m.prefix)) { norm } else { format!("{}_{}", m.prefix, norm) };
                            reg.get_or_alloc_roulette(&full_key) as usize
                        }
                    } else {
                        return Err(format!("mod '{}': [[roulette]] needs 'id' or 'key'", m.id));
                    };
                    if rid < ROULETTE_COUNT {
                        apply_roulette_patch_buf(&mut elf[rou_off..], rid, &t.fields)?;
                    }
                    while roulette_table.len() < (rid + 1) * 20 {
                        let next_id = (roulette_table.len() / 20) as u32;
                        let mut cloned = roulette_table[0..20].to_vec();
                        cloned[0..4].copy_from_slice(&next_id.to_le_bytes());
                        roulette_table.extend_from_slice(&cloned);
                    }
                    apply_roulette_patch_buf(&mut roulette_table, rid, &t.fields)?;
                    roulette_patches += 1;
                }
                "dat_replace" => {
                    let archive = t.fields.get("archive").ok_or("[[dat_replace]] missing 'archive'")?.replace('\\', "/");
                    let entry_idx = parse_u32_any(t.fields.get("entry").ok_or("[[dat_replace]] missing 'entry'")?)? as usize;
                    let src_rel = t.fields.get("file").ok_or("[[dat_replace]] missing 'file'")?;
                    let payload = fs::read(m.dir.join(src_rel)).map_err(|e| format!("read {}: {}", src_rel, e))?;
                    if !dat_cache.contains_key(&archive) {
                        let raw = read_vanilla_or_extract(vanilla_cache, iso_path, &archive)?;
                        let dat = DatArchive::unpack(&raw).map_err(|e| format!("{} invalid DAT: {}", archive, e))?;
                        dat_cache.insert(archive.clone(), dat);
                    }
                    let dat = dat_cache.get_mut(&archive).unwrap();
                    if entry_idx >= dat.entries.len() {
                        return Err(format!("{} entry {} out of range ({})", archive, entry_idx, dat.entries.len()));
                    }
                    dat.entries[entry_idx].data = payload;
                    merged_set.insert(archive);
                }
                "file_override" => {
                    let target = t.fields.get("target").ok_or("[[file_override]] missing 'target'")?.replace('\\', "/");
                    let src = t.fields.get("source").ok_or("[[file_override]] missing 'source'")?;
                    let dst = merged_dir.join(&target);
                    if let Some(p) = dst.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
                    fs::copy(m.dir.join(src), &dst).map_err(|e| format!("copy {}: {}", src, e))?;
                    merged_set.insert(target);
                }
                "texture" => {
                    if let Some(tex_root) = pcsx2_textures_dir {
                        let src = t.fields.get("source").ok_or("[[texture]] missing 'source'")?;
                        let hash = t.fields.get("hash").ok_or("[[texture]] missing 'hash'")?;
                        fs::create_dir_all(tex_root).map_err(|e| e.to_string())?;
                        fs::copy(m.dir.join(src), tex_root.join(format!("{}.png", hash)))
                            .map_err(|e| format!("copy texture {}: {}", src, e))?;
                    }
                }
                "runtime" => {
                    if let Some(preset) = t.fields.get("preset") {
                        match preset.as_str() {
                            "infinite_health" => runtime_flags |= RUNTIME_FLAG_INF_HEALTH,
                            "infinite_roulette" => {
                                runtime_flags |= RUNTIME_FLAG_INF_ROULETTE;
                                if let Some(v) = t.fields.get("min_orbs") {
                                    min_roulette_orbs = parse_u32_any(v)?.clamp(1, 6);
                                }
                            }
                            other => return Err(format!("mod '{}': unknown [[runtime]] preset '{}'", m.id, other)),
                        }
                    } else if let Some(op) = t.fields.get("op") {
                        let kind: u32 = match op.as_str() {
                            "write_u8" => 1,
                            "write_u16" => 2,
                            "write_u32" => 4,
                            other => return Err(format!("mod '{}': unknown [[runtime]] op '{}'", m.id, other)),
                        };
                        let va = parse_u32_any(t.fields.get("addr").ok_or("[[runtime]] missing 'addr'")?)?;
                        let val = parse_u32_any(t.fields.get("value").ok_or("[[runtime]] missing 'value'")?)?;
                        if !(0x0010_0000..0x0800_0000).contains(&va) || (va % kind != 0) {
                            return Err(format!("mod '{}': invalid/unaligned [[runtime]] addr 0x{:08X}", m.id, va));
                        }
                        runtime_ops.push((kind, va, val));
                    } else {
                        return Err(format!("mod '{}': [[runtime]] needs 'preset' or 'op'", m.id));
                    }
                }
                "powerup" | "mips_patch" => {
                    // Runtime perks and dynamic MIPS patches are applied live by LuaRuntime
                }
                other => return Err(format!("mod '{}': unknown patch table [[{}]]", m.id, other)),
            }
        }
    }

    for (rel, dat) in dat_cache {
        let dst = merged_dir.join(&rel);
        if let Some(p) = dst.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
        fs::write(&dst, dat.repack()).map_err(|e| e.to_string())?;
    }

    let mut merged_files: Vec<String> = merged_set.into_iter().collect();
    merged_files.sort();
    fs::write(merged_dir.join("_manifest.bin"), build_manifest_bin(&merged_files)).map_err(|e| e.to_string())?;
    fs::write(merged_dir.join("_tables.bin"), &roulette_table).map_err(|e| e.to_string())?;
    fs::write(merged_dir.join("_runtime.bin"), build_runtime_bin(runtime_flags, min_roulette_orbs, &runtime_ops))
        .map_err(|e| e.to_string())?;

    patch_boot_elf_for_hostfs(&mut elf)?;
    patch_elf_dynamic_tables(&mut elf)?;
    fs::write(out_dir.join("SLUS_215.03"), &elf).map_err(|e| e.to_string())?;
    fs::write(out_dir.join("ghmods_core.bin"), build_ghmods_core_bin()).map_err(|e| e.to_string())?;
    reg.save(&reg_path)?;

    Ok(BuildReport {
        mods_loaded: mods.into_iter().map(|m| m.id).collect(),
        merged_files,
        technique_patches: tech_patches,
        roulette_patches,
        custom_techniques,
    })
}

fn apply_sld_fields(entry: &mut [u8], fields: &BTreeMap<String, String>) -> Result<(), String> {
    if let Some(v) = fields.get("flags") {
        entry[0..4].copy_from_slice(&parse_u32_any(v)?.to_le_bytes());
    }
    if let Some(v) = fields.get("slot_group") {
        entry[6..8].copy_from_slice(&(parse_u32_any(v)? as u16).to_le_bytes());
    }
    if let Some(v) = fields.get("prereq_id") {
        entry[14..16].copy_from_slice(&(parse_i32_any(v)? as i16).to_le_bytes());
    }
    if let Some(v) = fields.get("price") {
        let p = parse_u32_any(v)?.to_le_bytes();
        entry[24..28].copy_from_slice(&p);
        entry[28..32].copy_from_slice(&p);
        entry[32..36].copy_from_slice(&p);
    }
    if let Some(v) = fields.get("price_lv1") {
        entry[24..28].copy_from_slice(&parse_u32_any(v)?.to_le_bytes());
    }
    if let Some(v) = fields.get("price_lv2") {
        entry[28..32].copy_from_slice(&parse_u32_any(v)?.to_le_bytes());
    }
    if let Some(v) = fields.get("price_lv3") {
        entry[32..36].copy_from_slice(&parse_u32_any(v)?.to_le_bytes());
    }
    Ok(())
}

fn apply_sld_patch(dat: &mut DatArchive, skill_id: u32, fields: &BTreeMap<String, String>) -> Result<(), String> {
    let mut found = false;
    for idx in SLD_DAT_ENTRIES {
        let buf = &mut dat.entries[idx].data;
        if buf.len() < 24 || &buf[0..4] != b"SLD\0" {
            return Err(format!("etc/core.bin[{}] missing SLD header", idx));
        }
        let cnt = u32::from_le_bytes(buf[8..12].try_into().unwrap()) as usize;
        for i in 0..cnt {
            let off = 24 + i * 36;
            let sid = u16::from_le_bytes(buf[off + 4..off + 6].try_into().unwrap()) as u32;
            if sid != skill_id { continue; }
            found = true;
            apply_sld_fields(&mut buf[off..off + 36], fields)?;
        }
    }
    if !found { return Err(format!("skill_id {} not found in SLD table", skill_id)); }
    Ok(())
}

fn append_or_patch_custom_sld(
    dat: &mut DatArchive,
    skill_id: u32,
    base_id: u32,
    fields: &BTreeMap<String, String>,
) -> Result<(), String> {
    for idx in SLD_DAT_ENTRIES {
        let buf = &mut dat.entries[idx].data;
        if buf.len() < 24 || &buf[0..4] != b"SLD\0" {
            return Err(format!("etc/core.bin[{}] missing SLD header", idx));
        }
        let cnt = u32::from_le_bytes(buf[8..12].try_into().unwrap()) as usize;
        let mut existing = None;
        let mut base_off = 24usize;
        for i in 0..cnt {
            let off = 24 + i * 36;
            let sid = u16::from_le_bytes(buf[off + 4..off + 6].try_into().unwrap()) as u32;
            if sid == skill_id { existing = Some(off); break; }
            if sid == base_id { base_off = off; }
        }
        if let Some(off) = existing {
            apply_sld_fields(&mut buf[off..off + 36], fields)?;
        } else {
            let mut cloned = buf[base_off..base_off + 36].to_vec();
            let sid16 = (skill_id as u16).to_le_bytes();
            cloned[4..6].copy_from_slice(&sid16); // unique save slot; keep [12..14] from base for valid move/text ref
            apply_sld_fields(&mut cloned, fields)?;
            buf.extend_from_slice(&cloned);
            buf[8..12].copy_from_slice(&((cnt + 1) as u32).to_le_bytes());
        }
    }
    Ok(())
}

fn apply_roulette_patch_buf(buf: &mut [u8], id: usize, fields: &BTreeMap<String, String>) -> Result<(), String> {
    let off = id * 20;
    if let Some(v) = fields.get("price") {
        buf[off + 12..off + 16].copy_from_slice(&parse_u32_any(v)?.to_le_bytes());
    }
    let mut cost_shop = u32::from_le_bytes(buf[off + 16..off + 20].try_into().unwrap());
    if let Some(v) = fields.get("orbs") {
        let orbs = parse_u32_any(v)? & 0xFF;
        cost_shop = (cost_shop & !0xFF00) | (orbs << 8);
    }
    if let Some(v) = fields.get("shop_flag") {
        let flag = parse_u32_any(v)? & 0xFF;
        cost_shop = (cost_shop & !0xFF) | flag;
    }
    buf[off + 16..off + 20].copy_from_slice(&cost_shop.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_mod(id: &str, prio: i32, deps: &[&str], conflicts: &[&str]) -> ModManifest {
        ModManifest {
            id: id.into(), name: id.into(), description: String::new(), version: "1.0".into(), author: "t".into(),
            prefix: id.into(), priority: prio,
            dependencies: deps.iter().map(|s| s.to_string()).collect(),
            conflicts: conflicts.iter().map(|s| s.to_string()).collect(),
            provides: vec![], target_serials: vec!["SLUS-21503".into()],
            enabled: true, dir: PathBuf::new(),
        }
    }

    #[test]
    fn resolver_handles_deps_priority_and_conflicts() {
        let res = resolve_load_order(vec![
            mk_mod("b", 10, &["a"], &[]),
            mk_mod("c", -5, &[], &[]),
            mk_mod("a", 0, &[], &[]),
        ]).unwrap();
        let ids: Vec<&str> = res.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "a", "b"]);

        assert!(resolve_load_order(vec![mk_mod("x", 0, &[], &["y"]), mk_mod("y", 0, &[], &[])]).is_err());
        assert!(resolve_load_order(vec![mk_mod("x", 0, &["y"], &[]), mk_mod("y", 0, &["x"], &[])]).is_err());
    }

    #[test]
    fn toml_parser_reads_modder_friendly_patches() {
        let src = r#"
            # Make Left Jab 1 super cheap
            [[technique]]
            key = "left_jab_1"
            price_lv1 = 100

            [[roulette]]
            id = 0
            orbs = 1
            price = 500
        "#;
        let t = parse_patches_toml(src).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].kind, "technique");
        assert_eq!(t[0].fields.get("key").unwrap(), "left_jab_1");
        assert_eq!(t[1].fields.get("price").unwrap(), "500");
    }

    #[test]
    fn json_utf8_float_and_toml_single_quote_hash() {
        let j = parse_json(r#"{"name": "Gene — \u0047\u0048", "mult": 1.75, "ok": true}"#).unwrap();
        let o = j.as_obj().unwrap();
        assert_eq!(o.get("name").and_then(|v| v.as_str()), Some("Gene — GH"));
        assert!((o.get("mult").and_then(|v| v.as_f64()).unwrap() - 1.75).abs() < 1e-6);
        let round = parse_json(&j.to_pretty_json()).unwrap();
        assert_eq!(round, j);

        let toml = "[[powerup]]\nname = 'Perk #1' # comment\n";
        let t = parse_patches_toml(toml).unwrap();
        assert_eq!(t[0].fields.get("name").unwrap(), "Perk #1");
    }
}
