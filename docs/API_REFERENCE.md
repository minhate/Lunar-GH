# GHMODS Lua 5.4 API Reference

Complete reference for all **24 namespaces** and **206 functions** in the Lunar-GH Lua 5.4 runtime for *God Hand* (`SLUS-21503`).

> **IDE Autocomplete:** Add [`sdk/`](../sdk/) to VS Code's `Lua.workspace.library` setting for full type annotations and hover docs via [`sdk/ghmods_api.lua`](../sdk/ghmods_api.lua).

---

## Table of Contents

1. [Sandbox, Mod Context & Hot-Reload](#1-sandbox-mod-context--hot-reload)
2. [Declarative Constructors (`GHMODS.*`)](#2-declarative-constructors-ghmods)
3. [Composable `calculate(self, ctx)` Schema](#3-composable-calculateself-ctx-schema)
4. [Lifecycle Hooks (`GHMODS.Hook`)](#4-lifecycle-hooks-ghmodshook)
5. [Player (`GHMODS.Player`)](#5-player-ghmodsplayer)
6. [Enemy (`GHMODS.Enemy`)](#6-enemy-ghmodsenemy)
7. [Enemy AI & Factions (`GHMODS.AI` & `GHMODS.Ally`)](#7-enemy-ai--factions-ghmodsai--ghmodsally)
8. [Combat Modifiers (`GHMODS.Combat`)](#8-combat-modifiers-ghmodscombat)
9. [Timers, Cross-Mod Events & Status Effects (`Timer`, `Event`, `Status`)](#9-timers-cross-mod-events--status-effects)
10. [Input, Camera & World (`Input`, `Camera`, `World`)](#10-input-camera--world)
11. [Shop, Techniques, Roulettes & Powerups](#11-shop-techniques-roulettes--powerups)
12. [Native PS2 GS UI (`GHMODS.UI`)](#12-native-ps2-gs-ui-ghmodsui)
13. [Memory, Symbols & MIPS RPC (`Mem`, `Sym`, `Fn`)](#13-memory-symbols--mips-rpc)
14. [Mod Persistence, Math & Logging (`Mod`, `Math`, `Log`)](#14-mod-persistence-math--logging)
15. [Complete Mod Recipes](#15-complete-mod-recipes)

---

## 1. Sandbox, Mod Context & Hot-Reload

Each mod in `mods/<mod_id>/` runs inside an isolated Lua 5.4 sandbox:
- **Safe globals only**: `os`, `io`, `debug`, and `package.loadlib` are removed.
- **Mod globals**: `MOD` (alias `GHMODS.current_mod`) exposes `{ id, name, version, author, config }`.
- **Error isolation**: Exceptions inside any hook, rule, perk, timer, event, status, or HUD callback are caught and logged without crashing other mods or the emulator.
- **Live hot-reload**: Reloading a mod cleanly unregisters all of its hooks, rules, perks, timers, statuses, HUD layers, keybinds, and event listeners before re-executing `main.lua`.

---

## 2. Declarative Constructors (`GHMODS.*`)

| Function | Signature | Description |
|---|---|---|
| `GHMODS.Perk` | `(def: table) -> table` | Register a composable passive/reactive perk participating in `calculate(self, ctx)`. Fields: `key`, `name?`, `desc?`, `config?`, `powerup?`, `priority?`, `enabled?`, `loc_vars?`, `calculate(self, ctx)`. |
| `GHMODS.Rule` | `(def: table) -> table` | Declarative trigger-action rule. Fields: `key`, `trigger?` (`"frame"` default or any hook name), `cooldown?` (seconds), `once_per_room?`, `allow_in_menu?`, `active?` (bool or `fn(ctx)`), `when(ctx) -> bool`, `action(ctx)`. |
| `GHMODS.Keybind` | `(def: table) -> handle` | Register a controller keybind (`key`, `button` or `buttons`, `on_press(ctx)`, `on_release?`, `allow_in_menu?`). Returns handle with `:remove()`. |
| `GHMODS.HUD` | `(def: table) -> handle` | Register a z-sorted native PS2 GS HUD layer (`key`, `z?`, `visible?(ctx)`, `draw(ctx)`). Returns handle with `:remove()`. |
| `GHMODS.Localization` | `(tbl: table)` | Register localized strings for the current mod (`{ en = { ... } }`). |
| `GHMODS.loc` | `(key: string, vars_or_fallback?) -> string` | Look up a localized string with `{1}`, `{2}` template substitution. |
| `GHMODS.take_ownership` | `(kind: string, key: string, patch: table) -> table` | Patch an existing registered object (`"perk"`, `"rule"`, `"hud"`, `"keybind"`) from another mod without editing its source. |
| `GHMODS.load_file` | `(rel_path: string) -> any` | Load and execute a secondary `.lua` file inside the current mod's directory (sandboxed). |

---

## 3. Composable `calculate(self, ctx)` Schema

Multiple mods can implement `Perk.calculate(self, ctx)` or `GHMODS.Hook.on_calculate(fn)` simultaneously; Lunar-GH merges their returned modifiers multiplicatively/additively each tick.

### Context (`ctx`) Fields
- `ctx.dt` (`number`): Frame delta time in seconds.
- `ctx.frame` (`integer`): Monotonic runtime tick counter.
- `ctx.room` (`integer`): Current room/stage ID.
- `ctx.in_menu` (`boolean`), `ctx.paused` (`boolean`), `ctx.enemy_count` (`integer`).
- `ctx.pad_held`, `ctx.pad_pressed`, `ctx.pad_released` (`integer`): 16-bit DualShock 2 button masks.
- `ctx.player`: `{ ptr, hp, max_hp, hp_ratio, tension, max_tension, orbs, gold, difficulty, x, y, z, rot_y, anim_speed }`.
- `ctx.enemies`: Array of [`CachedEnemy`](#cachedenemy-fields) snapshots.

### Composable Return Fields
Return a table with any combination of:
- `attack_speed_mult` (`number`): Multiplies Gene's attack animation/hitbox speed.
- `damage_mult` (`number`): Scales outgoing hit damage.
- `tension_gain` (`number`), `heal` (`number`), `heal_pct` (`number`), `gold` (`number`), `orbs` (`integer`).
- `dizzy_all` (`number`), `damage_all` (`number`): Instant room-wide enemy dizzy/damage.
- `difficulty_add` (`number`): Additive difficulty level delta.
- `gravity` (`number`): Overrides Gene's vertical gravity while active (restored automatically when inactive).
- `god_free` (`boolean`), `muteki` (`boolean`), `one_hit_dizzy` (`boolean`), `pummel_anywhere` (`boolean`), `wall_collision` (`boolean`): Auto-restored when no active perk requests them.

---

## 4. Lifecycle Hooks (`GHMODS.Hook`)

All hooks accept `fn(...)` and automatically clean up on hot-reload:

| Hook | Callback Arguments | Fired When |
|---|---|---|
| `on_init` | `()` | Once after mod loads and PCSX2 connects |
| `on_frame` | `(dt, ctx)` | Every gameplay tick (skipped in menu unless handled via `Rule`) |
| `on_calculate` | `(ctx) -> table?` | Composable modifier pass each frame |
| `on_attack` | `(ctx)` | Gene begins an attack animation |
| `on_player_hit` | `(dmg, new_hp, old_hp)` | Gene loses HP |
| `on_player_heal` | `(amount, new_hp, old_hp)` | Gene gains HP |
| `on_player_death` | `(old_hp)` | Gene's HP transitions from `> 0` to `<= 0` |
| `on_enemy_spawn` | `(enemy)` | New living `cEm` appears in the room |
| `on_enemy_hit` | `(enemy, dmg)` | An enemy loses HP |
| `on_enemy_dizzy` | `(enemy)` | An enemy's dizzy gauge reaches threshold |
| `on_enemy_death` | `(enemy)` | An enemy's HP drops to `<= 0` |
| `on_room_change` | `(new_room, old_room)` | Stage/room ID changes |
| `on_room_clear` | `(room_id)` | Last hostile enemy in a non-empty room dies |
| `on_tension_full` | `(tension, max_tension)` | Gene's tension gauge reaches maximum |
| `on_overlay_load` | `(overlay_name)` | A `.REL` overlay module loads |
| `on_key_press` | `(btn_name, ctx)` | DualShock 2 button rising edge |
| `on_key_release` | `(btn_name, ctx)` | DualShock 2 button falling edge |

---

## 5. Player (`GHMODS.Player`)

| Category | Functions |
|---|---|
| **Identity & State** | `get_ptr()`, `get_action() -> act, sub_act`, `set_action(act, sub_act?)`, `get_anim_speed()`, `set_attack_speed(mult)` |
| **Vitals** | `get_hp()`, `set_hp(v)`, `get_max_hp()`, `set_max_hp(v)`, `get_hp_ratio()`, `heal(amt)`, `damage(amt, non_lethal?)` |
| **Tension & Orbs** | `get_tension()`, `set_tension(v)`, `get_max_tension()`, `add_tension(delta)`, `get_roulette_orbs()`, `set_roulette_orbs(v)`, `add_orbs(delta)` |
| **Economy & Difficulty** | `get_gold()`, `set_gold(v)`, `add_gold(delta)`, `set_keys(v)`, `get_difficulty()`, `set_difficulty(level)` |
| **Transform & Physics** | `get_pos() -> x, y, z`, `set_pos(x, y, z)`, `get_rot() -> rad`, `set_rot(rad)`, `teleport_forward(dist)`, `set_gravity(g)`, `set_vertical_velocity(vy)`, `set_wall_collision(enabled)` |
| **Skills & Roulettes** | `give_skill(id)`, `unlock_god_reel(id)`, `set_combo_slot(combo_idx, slot_idx, tech_id, level?)`, `set_roulette_slot(slot_idx, reel_id)` |

---

## 6. Enemy (`GHMODS.Enemy`)

### `CachedEnemy` Fields
Each entry returned by `get_all()`, `get_by_ptr()`, `get_nearest()`, `get_in_radius()`, `for_each()`, or enemy hooks contains:
`ptr`, `hp`, `max_hp`, `dizzy`, `act`, `sub_act`, `x`, `y`, `z`, `dist` (distance to Gene), `faction` (`"enemy"|"player"|"ffa"`), `is_ally` (`bool`), `ai_target` (`u32`), `ai_flags` (`u32`), `kind` (`u16`, `0x200..0x27F`).

### Filter Options (`opts?`)
Query and bulk helpers accept an optional filter table:
`{ faction = "enemy"|"player"|"ffa", exclude_faction = "player", alive_only = true, max_dist = 15.0 }`.

### Functions
- **Queries**: `count()`, `get_all() -> CachedEnemy[]`, `get_by_ptr(ptr) -> CachedEnemy?`, `get_nearest(opts?) -> CachedEnemy?`, `get_in_radius(x, y, z, radius, opts?) -> CachedEnemy[]`, `for_each(fn, opts?)`
- **HP & Status**: `set_hp(ptr, v)`, `set_max_hp(ptr, v)`, `damage(ptr, amt)`, `heal(ptr, amt)`, `kill(ptr)`, `set_dizzy(ptr, v)`, `hits_to_dizzy(ptr, hits)`, `set_demon_host(ptr, on)`
- **Room-Wide Bulk**: `damage_all(amt, opts?) -> count`, `dizzy_all(val, opts?) -> count`, `kill_all(opts?) -> count`
- **Movement & Actions**: `set_pos(ptr, x, y, z)`, `set_rot(ptr, rad)`, `set_action(ptr, act, sub_act?)`, `teleport_to_player(ptr, dist_in_front?)`, `push(ptr, dx, dy, dz)`
- **Legacy Tag**: `set_ally_tag(ptr, is_ally)` *(prefer [`GHMODS.AI.set_faction`](#7-enemy-ai--factions-ghmodsai--ghmodsally))*

---

## 7. Enemy AI & Factions (`GHMODS.AI` & `GHMODS.Ally`)

Powered by the in-guest MIPS AI router (`hook_ally_tick @ 0x00208BE0`) and Clover's native collision matrix (`cHitUnit_setGroup @ 0x001FD988`):
- **`"enemy"`** (Group `1`): Standard hostile AI targeting Gene (and opposing Allies/FFA).
- **`"player"`** (Group `0`): Allied AI fighting hostile Enemies & FFA; never damages Gene or other Allies.
- **`"ffa"`** (Group `3`): Native free-for-all collision bucket; damages and takes damage from every actor (except self).
- Note: Slot `cEm+0x690` (flying-body wall-bounce bowling hitbox) is preserved at vanilla Group `0` so launched enemies never hurt Gene.

| Namespace | Function | Description |
|---|---|---|
| `GHMODS.AI` | `set_faction(ptr, faction)` | Set `"enemy"`, `"player"`, or `"ffa"`. |
| `GHMODS.AI` | `get_faction(ptr) -> string` | Returns `"enemy"`, `"player"`, or `"ffa"`. |
| `GHMODS.AI` | `set_target(ptr, target_ptr)` | Force a 1v1 duel against a specific living `cEm*` (auto-routes collision bucket). |
| `GHMODS.AI` | `clear_target(ptr)` | Clear forced target override. |
| `GHMODS.AI` | `set_behavior(ptr, opts)` | Set `{ passive?: bool, aggressive?: bool, no_grab?: bool }`. |
| `GHMODS.AI` | `set_action(ptr, act, sub_act?)` | Trigger an enemy action state. |
| `GHMODS.AI` | `set_all_faction(faction, opts?) -> count` | Bulk-assign faction to matching enemies. |
| `GHMODS.AI` | `set_all_behavior(behavior_opts, filter_opts?) -> count` | Bulk-assign behavior flags. |
| `GHMODS.Ally` | `convert(ptr)` | Shortcut for `AI.set_faction(ptr, "player")`. |
| `GHMODS.Ally` | `restore(ptr)` | Shortcut for `AI.set_faction(ptr, "enemy")`. |
| `GHMODS.Ally` | `restore_all() -> count` | Restore all allies back to `"enemy"` (useful to finish a room). |
| `GHMODS.Ally` | `count() -> integer` | Number of active `"player"` faction allies. |

---

## 8. Combat Modifiers (`GHMODS.Combat`)

| Function | Description |
|---|---|
| `set_attack_speed(mult)` | Scale Gene's attack animation & hitbox speed (`1.0` = vanilla). |
| `set_wall_collision(enabled)` | Toggle wall collision (`false` = Noclip via `SHM_LIVE_FLAGS` bit 0). |
| `set_god_free(on)` | Free God Hand unleash (zero tension cost). |
| `set_muteki(on)` | Invincibility flag on Gene. |
| `set_pummel_anywhere(on)` | Allow pummel finisher regardless of enemy dizzy state (`SHM_LIVE_FLAGS` bit 2). |
| `set_one_hit_dizzy(on)` | Every hit instantly fills enemy dizzy gauge. |

---

## 9. Timers, Cross-Mod Events & Status Effects

### `GHMODS.Timer`
Pause-aware timers scoped to the owning mod. Handles expose `:cancel()`, `:pause()`, `:resume()`, `:is_active()`.
- `Timer.after(seconds, fn, opts?) -> handle` (`opts`: `{ allow_in_menu?, unscaled? }`)
- `Timer.every(seconds, fn, opts?) -> handle` (`opts`: `{ count?, allow_in_menu? }`)
- `Timer.cancel_all()`

### `GHMODS.Event`
Decoupled pub/sub bus for cross-mod integration:
- `Event.on(name, fn) -> handle` (`:remove()`)
- `Event.once(name, fn) -> handle`
- `Event.emit(name, ...) -> listeners_called`

### `GHMODS.Status`
Timed buffs, debuffs, and DoTs on `"player"` or any enemy `ptr`. Auto-cleans on enemy death and room change.
- `Status.apply(target, id, def) -> state`
  - `def`: `{ duration: number, tick_interval?: number, stacks?: integer, max_stacks?: integer, refresh?: bool, data?: table, on_apply?(target, st), on_tick?(target, st, dt), on_expire?(target, st), on_remove?(target, st) }`
- `Status.has(target, id) -> bool`
- `Status.get(target, id) -> state?`
- `Status.get_all(target) -> table`
- `Status.remove(target, id)`
- `Status.clear(target)`

---

## 10. Input, Camera & World

### `GHMODS.Input`
Button names: `"SELECT"`, `"L3"`, `"R3"`, `"START"`, `"UP"`, `"RIGHT"`, `"DOWN"`, `"LEFT"`, `"L2"`, `"R2"`, `"L1"`, `"R1"`, `"TRIANGLE"`, `"CIRCLE"`, `"CROSS"`, `"SQUARE"`.
- `is_held(btn) -> bool`, `just_pressed(btn) -> bool`, `just_released(btn) -> bool`, `held_mask() -> u16`, `set_disabled(off)`

### `GHMODS.Camera`
- `get_ptr() -> u32`, `get_fov() -> deg`, `set_fov(deg)`, `get_orbit() -> yaw, pitch, dist`, `set_frozen(on)`

### `GHMODS.World`
- `room_id() -> u32`, `frame_count() -> u64`, `is_paused() -> bool`, `in_menu() -> bool`, `menu_kind() -> int`
- `set_60fps(on)`, `set_enemies_frozen(on)`, `set_god_free(on)`, `unlock_all_skills_debug(on)`
- `project(wx, wy, wz, screen_w?, screen_h?) -> sx, sy, visible`

---

## 11. Shop, Techniques, Roulettes & Powerups

- **`GHMODS.Shop`**: `get_vital_upgrades()`, `set_vital_upgrades(lvl)`, `get_tension_upgrades()`, `set_tension_upgrades(lvl)`, `get_orb_upgrades()`, `set_orb_upgrades(lvl)`, `get_combo_max(combo_idx)`, `set_combo_max(combo_idx, slots)`.
- **`GHMODS.Technique`**: `id(key) -> u16`, `unlock_all()`, `equip(combo_idx, slot_idx, key_or_id, level?)`, `set_max_slots(combo_idx, slots)`.
- **`GHMODS.Roulette`**: `id(key) -> u16`, `unlock_all()`, `equip(slot_idx, reel_id)`, `set_entry(id, price, orb_cost, shop_flag)`.
- **`GHMODS.Powerup`**: `register(opts)` (`{ id, name, desc, default? }`), `is_active(id) -> bool`, `set_active(id, on)`.

---

## 12. Native PS2 GS UI (`GHMODS.UI`)

Draws directly into PCSX2's framebuffer (`640x448` virtual canvas). Colors accept `"#RRGGBB"`, `"#RRGGBBAA"`, or packed `0xAABBGGRR` integers. See [`docs/API_UI.md`](API_UI.md) for layout tips.

- **2D Primitives**: `text(x, y, text, color?, size?, align?, opts?)`, `rect(x, y, w, h, fill, stroke?)`, `rect_outline(x, y, w, h, color, thickness?)`, `bar(x, y, w, h, ratio, fg, bg?, label?)`, `badge(x, y, tag, bg, fg?, opts?)`, `circle(x, y, r, color, filled?)`, `line(x1, y1, x2, y2, color, width?)`, `toast(msg, secs?, opts?)`, `screen_size() -> 640, 448`.
  - **`toast` `opts` (all optional)**: `x`, `y` (640x448 coords; auto-stacks from `y = 24`), `w`, `h` (override auto-fit box), `pad_x`, `pad_y`, `text_dx`, `text_dy`, `size`, `sx`, `sy`, `color` / `fg` (full native PS2 text color `#RRGGBBAA`), `bg`, `border`, `align` (`"center"` | `"left"`), `no_box` (`bool`).
- **3D World Primitives**: `world_text(wx, wy, wz, offset_y, text, color?, size?)`, `world_bar(wx, wy, wz, offset_y, w, h, ratio, fg, bg?, label?)`, `world_badge(wx, wy, wz, offset_y, tag, bg, fg?, opts?)`, `enemy_bar(ptr, ratio, color, offset_y?, scale_y?)`.

---

## 13. Memory, Symbols & MIPS RPC

See [`docs/API_MEMORY_PATCHES.md`](API_MEMORY_PATCHES.md) for `patches.toml` (`[[mips_patch]]`) and code-cave patterns.

- **`GHMODS.Mem`**:
  - Read: `read_u8(addr)`, `read_u16(addr)`, `read_u32(addr)`, `read_f32(addr)`, `read_bytes(addr, len)`, `read_string(addr, max_len?)`.
  - Write: `write_u8(addr, v)`, `write_u16(addr, v)`, `write_u32(addr, v)`, `write_f32(addr, v)`, `write_bytes(addr, bytes)`, `write_string(addr, str)`, `write_words(addr, words)`.
  - Reversible Patching & Caves: `patch_u32(addr, word)`, `unpatch(addr) -> bool`, `unpatch_all() -> count`, `alloc_cave(size_bytes) -> addr`, `flush_cache()`.
  - **PCSX2 EE Recompiler Note:** `Mem.patch_u32` is ideal for data/tables/live flags; for static MIPS instruction patches, declare `[[mips_patch]]` in `patches.toml` so they apply at boot before JIT compilation.
- **`GHMODS.Sym`** (10,553 `SLUS-21503` symbols): `addr(name) -> u32?`, `info(name_or_addr) -> table?`, `find(pattern, limit?) -> table[]`, `count() -> integer`.
- **`GHMODS.Fn`** (In-guest MIPS RPC @ `0x02018000`): `call(name_or_addr, a0?, a1?, a2?, a3?, f12?, f13?, f14?, f15?) -> v0`, `nop(name_or_addr)`, `force_return(name_or_addr, ret_val?)`, `restore(name_or_addr)`.

---

## 14. Mod Persistence, Math & Logging

- **`GHMODS.Mod`**: `current_id() -> string`, `save_config()`, `save_value(key, val)`, `load_value(key, default?) -> any`.
- **`GHMODS.Math`**: `clamp(v, lo, hi)`, `lerp(a, b, t)`, `dist(x1, y1, z1, x2, y2, z2)`, `dist2d(x1, z1, x2, z2)`, `angle_between(x1, z1, x2, z2)`, `chance(prob)`.
- **`GHMODS.Log`**: `info(msg)`, `warn(msg)`, `error(msg)`.

---

## 15. Complete Mod Recipes

### Poison-on-Hit DoT with Stacking
```lua
GHMODS.Hook.on_enemy_hit(function(enemy, dmg)
    if dmg <= 0 or enemy.faction == "player" then return end
    GHMODS.Status.apply(enemy.ptr, "venom", {
        duration = 5.0,
        tick_interval = 1.0,
        stacks = 1,
        max_stacks = 3,
        refresh = true,
        on_tick = function(ptr, st)
            GHMODS.Enemy.damage(ptr, 8 * st.stacks)
        end,
    })
end)
```

### Force a 1v1 Duel Between the Two Nearest Enemies
```lua
GHMODS.Keybind {
    key = "start_duel",
    button = "R3",
    on_press = function()
        local list = GHMODS.Enemy.get_all()
        if #list < 2 then return end
        table.sort(list, function(a, b) return a.dist < b.dist end)
        GHMODS.AI.set_target(list[1].ptr, list[2].ptr)
        GHMODS.AI.set_target(list[2].ptr, list[1].ptr)
        GHMODS.UI.toast("1v1 DUEL STARTED!", 2.0)
    end,
}
```
