# Lunar-GH & GHMODS Modding Guide (SLUS-21503)

Create full gameplay, balance, AI, HUD, and asset mods for **God Hand (PS2 NTSC-U `SLUS-21503`)** on **PCSX2** using only readable JSON, TOML, and Lua 5.4 — without touching Rust, hex editors, or ISO repacking.

---

## 1. Create Your First Mod in 5 Minutes

Create a new folder inside `mods/`, for example `mods/my_first_mod/`:

1. **`mod.json`** (required metadata):
```json
{
  "id": "my_first_mod",
  "name": "My First Mod",
  "author": "YourName",
  "version": "1.0.0",
  "prefix": "mfm",
  "priority": 100,
  "enabled": true,
  "target_serials": ["SLUS-21503"],
  "description": "Short summary shown in Lunar-GH."
}
```
2. **`patches.toml`** (optional declarative data & runtime patches)
3. **`main.lua`** (optional live Lua 5.4 script with Hot-Reload & native in-game PS2 GS HUD)

Open `lunar-gh.exe`, verify your mod appears in **Mods**, and click **LAUNCH GAME** (or **Hot-Reload** while PCSX2 is running).

---

## 2. `patches.toml` Reference

### `[[technique]]` — Edit or Add Skill Shop Techniques
- Edit vanilla technique (slots `0..113`) or append custom technique (`#120..127`):
```toml
[[technique]]
key = "turbo_jab"
base = "straight_1"
price = 500
```

### `[[roulette]]` — Edit or Add Roulette Moves
- Uses the relocated Roulette table in 128 MB EE RAM (`0x02100000`):
```toml
[[roulette]]
id = 5
price = 400
orb_cost = 1
shop_flag = 1
```

### `[[runtime]]` — Built-in Frame Loop Presets & Memory Locks
```toml
[[runtime]]
preset = "infinite_health"

[[runtime]]
preset = "infinite_roulette"
min_orbs = 3
```
Or write arbitrary EE RAM every frame:
```toml
[[runtime]]
op = "write_u32" # write_u8 | write_u16 | write_u32
addr = "0x005686F0"
value = 999999
```

### `[[powerup]]` — Selectable Powerups (Toggleable in GUI Overview)
```toml
[[powerup]]
id = "turbo_mode"
name = "Turbo Strikes"
description = "1.35x attack speed"
attack_speed = 1.35
god_free = false
zero_gravity = false
no_clip = false
```

### `[[dat_replace]]` / `[[file_override]]` / `[[texture]]`
- `[[file_override]]`: `target = "etc/core.bin"`, `source = "files/core.bin"` (served via HostFS + DJB2 fast-filter).
- `[[dat_replace]]`: replaces a specific slot `entry` inside a Clover `.DAT`/`.BIN` container cleanly.
- `[[texture]]`: copies PNG replacement to PCSX2 textures (`hash = "..."`, `source = "tex.png"`).

---

## 3. Declarative Lua 5.4 `GHMODS.*` API Reference

Reference `sdk/ghmods_api.lua` and `sdk/ghmods_symbols.lua` in VS Code (`Lua.workspace.library`) for full autocomplete — including **all 10,553 SLUS-21503 functions**.

Each mod runs in its own isolated Lua 5.4 sandbox with a permanently bound `MOD` / `GHMODS.current_mod` object (`id`, `name`, `prefix`, `version`, `path`, `config`, `save_config()`, `load_file(rel)`).

### Declarative Object Constructors (Recommended)
```lua
-- Register localized strings with `{placeholder}` support
GHMODS.Localization {
    ["en-us"] = { dmg_boost = "Fury +{pct}%!" },
}

-- Register a toggleable Perk with composable `calculate(self, ctx)`
GHMODS.Perk {
    key = "fury_ring",
    name = "Fury Ring",
    description = "+50% damage and +10 tension on every hit.",
    active = true,
    config = { mult = 1.5, tension = 10 },
    calculate = function(self, ctx)
        if ctx.event == "enemy_hit" then
            return { damage_mult = self.config.mult, tension_add = self.config.tension }
        end
    end,
}

-- Register a reactive Rule (triggers automatically on any condition/event)
GHMODS.Rule {
    key = "desperation_shockwave",
    cooldown = 5.0,
    when = function(ctx) return ctx.player.hp > 0 and ctx.player.hp < 50 end,
    action = function()
        GHMODS.Enemy.dizzy_all(200, { exclude_ally = true })
        GHMODS.UI.toast("DESPERATION SHOCKWAVE!", 2.0)
    end,
}

-- Register a menu-aware Keybind & a z-sorted native PS2 GS HUD widget
GHMODS.Keybind { key = "refill", button = "L3", on_press = function() GHMODS.Player.set_tension(120) end }
GHMODS.HUD {
    key = "status",
    z = 10,
    visible = function(_, ctx) return ctx.player.max_hp > 0 and not ctx.in_menu end,
    draw = function(_, ui, ctx)
        ui.text(16, 54, string.format("HP:%d/%d", ctx.player.hp, ctx.player.max_hp), "#E8C468FF", 9)
    end,
}
```

- **Declarative Registries**: `GHMODS.Perk { ... }`, `GHMODS.Rule { ... }`, `GHMODS.Technique { ... }`, `GHMODS.Roulette { ... }`, `GHMODS.Keybind { ... }`, `GHMODS.HUD { ... }`, `GHMODS.Localization { ... }`, `GHMODS.loc(key, vars)`, `GHMODS.take_ownership(kind, key, patch)`
- **Composable `calculate(self, ctx)` Return Fields**: `damage_mult`, `damage_add`, `dizzy_add`/`stun_add`, `dizzy_all`, `damage_all`, `heal`, `heal_pct`, `tension_add`, `orbs_add`, `gold_add`, `difficulty_add`, `speed_mult`, `god_free`, `muteki`, `gravity`, `message`, `color`, `duration` — automatically merged across all loaded mods in priority order.
- **Creative Primitives (`Timer`, `Event`, `Status`, `Math`)**:
  - `GHMODS.Timer`: `after(sec, fn, opts?)`, `every(sec, fn, opts?)`, `cancel_all()` (pause-aware, mod-scoped, returns `:cancel()/:pause()/:resume()` handle).
  - `GHMODS.Event`: `on(name, fn)`, `once(name, fn)`, `emit(name, ...)` (cross-mod pub/sub event bus).
  - `GHMODS.Status`: `apply(target, id, def)`, `has`, `get`, `get_all`, `remove`, `clear` (timed buffs/debuffs/DoT on `"player"` or any enemy `ptr`, auto-cleaned on death/room change).
  - `GHMODS.Math`: `clamp`, `lerp`, `dist`, `dist2d`, `angle_between`, `chance`.
- **`GHMODS.Player`**: `get_ptr`, `get_hp`, `set_hp`, `get_max_hp`, `set_max_hp`, `get_hp_ratio`, `heal`, `damage(amt, non_lethal?)`, `get_tension`, `set_tension`, `add_tension`, `get_roulette_orbs`, `set_roulette_orbs`, `add_orbs`, `get_pos`, `set_pos`, `get_rot`, `set_rot`, `get_action`, `set_action`, `get_anim_speed`, `teleport_forward(dist)`, `get_gold`, `set_gold`, `add_gold`, `get_difficulty`, `set_difficulty`, `set_gravity`, `set_vertical_velocity`, `set_wall_collision`, `set_attack_speed`, `give_skill`, `set_combo_slot`, `set_roulette_slot`, `unlock_god_reel`, `set_keys`
- **`GHMODS.Enemy`, `GHMODS.AI` & `GHMODS.Ally`**:
  - `GHMODS.Enemy`: `count`, `get_all`, `get_by_ptr`, `get_nearest(opts?)`, `get_in_radius(x, y, z, r, opts?)`, `for_each(fn, opts?)`, `set_hp`, `set_max_hp`, `damage`, `heal`, `kill`, `damage_all(amt, opts?)`, `dizzy_all(val?, opts?)`, `kill_all(opts?)`, `set_dizzy`, `hits_to_dizzy(ptr, stun_per_hit)`, `set_pos`, `set_rot`, `set_action`, `teleport_to_player(ptr, dist?, y_off?)`, `push(ptr, dx, dy, dz)`, `set_demon_host`
  - `GHMODS.AI`: `set_faction(ptr, "player"|"enemy"|"ffa")`, `get_faction(ptr)`, `set_target(ptr, target_ptr?)`, `clear_target(ptr)`, `set_behavior(ptr, { passive?, aggressive?, no_grab? })`, `set_action(ptr, act, sub_act)`, `set_all_faction(faction, opts?)`, `set_all_behavior(behavior, opts?)`
  - `GHMODS.Ally` (shortcut over `GHMODS.AI` player faction): `convert(ptr)`, `restore(ptr)`, `restore_all()`, `count()`
- **`GHMODS.Combat` & `GHMODS.Camera`**: `set_attack_speed`, `set_wall_collision`, `set_god_free`, `set_muteki`, `set_pummel_anywhere`, `set_one_hit_dizzy`, `Camera.get_fov`/`set_fov`/`get_orbit`/`set_frozen`
- **`GHMODS.Technique` & `GHMODS.Roulette` & `GHMODS.Powerup`**: `Technique.id`/`unlock_all`/`equip`/`set_max_slots`/`take_ownership`, `Roulette.id`/`unlock_all`/`equip`/`set_entry`/`take_ownership`, `Powerup.register`/`is_active`/`set_active`
- **`GHMODS.Input` & `GHMODS.World`**: `is_held`, `just_pressed`, `just_released`, `room_id`, `frame_count`, `is_paused`, `in_menu`, `menu_kind`, `set_60fps`, `set_enemies_frozen`, `project(wx, wy, wz, sw, sh)`
- **`GHMODS.UI`** (native PS2 GS UI rendered inside the game framebuffer via `Draw_Poly_sc` & `cMessDrawFont`, `640x448` canvas, up to 64 commands + 48 native 3D enemy `cIDBase_trans` bars): `text`, `rect`, `bar`, `badge`, `enemy_bar`, `circle`, `line`, `world_text`, `world_bar`, `world_badge`, `toast`, `screen_size`
- **`GHMODS.Hook`** (all return a handle with `:remove()`): `on_init`, `on_frame`, `on_room_change`, `on_room_clear`, `on_key_press`, `on_key_release`, `on_overlay_load`, `on_enemy_spawn`, `on_enemy_death`, `on_enemy_dizzy`, `on_player_hit`, `on_player_heal`, `on_player_death`, `on_tension_full`, `on_enemy_hit`, `on_attack`, `on_calculate`
- **`GHMODS.Sym` & `GHMODS.Fn`** (all **10,553** SLUS-21503 functions):
  - `GHMODS.Sym.count()`, `GHMODS.Sym.find("cEm00")`, `GHMODS.Sym.cCoreSave_setCombo`
  - `GHMODS.Fn.<AnyFunctionName>(a0, a1, a2, a3, f12, f13, f14, f15)` (calls in-guest via `0x02018000` RPC mailbox returning `v0, v1, f0`), `GHMODS.Fn.nop(name)`, `GHMODS.Fn.force_return(name, val)`, `GHMODS.Fn.restore(name)`
- **`GHMODS.Mem` & `GHMODS.Mod` & `GHMODS.Log`**: raw EE memory R/W, `patch_u32` (auto-flushes EE cache & restores on reload), `flush_cache`, persistent per-mod `MOD.config` / `MOD:save_config()`, `MOD:load_file(rel)`, `Log.info`/`warn`/`error`.
