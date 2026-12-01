# Combat, Events, AI/Factions, Statuses & Shop API

## Combat & Lifecycle Hooks (`GHMODS.Hook`)
All callbacks run in isolation and return a handle with `:remove()`.

- `GHMODS.Hook.on_init(fn)` / `on_frame(fn(ctx))`
- `GHMODS.Hook.on_room_change(fn(new_room, old_room, ctx))` / `on_room_clear(fn(room, ctx))`
- `GHMODS.Hook.on_key_press(btn, fn(ctx))` / `on_key_release(btn, fn(ctx))`
- `GHMODS.Hook.on_player_hit(fn(dmg, hp, max_hp, ctx))` / `on_player_heal(fn(amt, hp, max_hp, ctx))` / `on_player_death(fn(ctx))`
- `GHMODS.Hook.on_tension_full(fn(ctx))` / `on_attack(fn(action_id, sub_action, ctx))`
- `GHMODS.Hook.on_enemy_spawn(fn(enemy, ctx))` / `on_enemy_hit(fn(enemy, dmg, ctx))` / `on_enemy_dizzy(fn(enemy, ctx))` / `on_enemy_death(fn(enemy_ptr, enemy?, ctx))`
- `GHMODS.Hook.on_overlay_load(fn(mod_ptr, count, ctx))` / `on_calculate(fn(ctx))`

## Creative Gameplay Primitives (`Rule`, `Timer`, `Event`, `Status`)
- **`GHMODS.Rule { key, trigger?, cooldown?, once_per_room?, when, action }`** — declarative reactive trigger (e.g., dizzy all enemies whenever Gene HP < 50).
- **`GHMODS.Timer`**: `after(sec, fn, opts?)`, `every(sec, fn, opts?)`, `cancel_all()` — pause-aware timers with `:cancel()/:pause()/:resume()`.
- **`GHMODS.Event`**: `on(name, fn)`, `once(name, fn)`, `emit(name, ...)` — cross-mod pub/sub event bus.
- **`GHMODS.Status`**: `apply(target, id, { duration?, tick?, on_apply?, on_tick?, on_expire?, on_remove?, data?, persist_room? })`, `has`, `get`, `remove`, `clear` — timed buffs/debuffs/DoT on `"player"` or any enemy `ptr`.

## Player (`GHMODS.Player`) & Combat (`GHMODS.Combat`)
- Health & Tension: `get_hp`, `get_max_hp`, `get_hp_ratio`, `set_hp`, `set_max_hp`, `heal`, `damage(amt, non_lethal?)`, `get_tension`, `get_max_tension`, `set_tension`, `add_tension`.
- Roulette & Economy: `get_roulette_orbs`, `set_roulette_orbs`, `add_orbs`, `get_gold`, `set_gold`, `add_gold`, `get_difficulty`, `set_difficulty`.
- Movement & Action: `get_ptr`, `get_pos`, `set_pos`, `get_rot`, `set_rot`, `get_action`, `set_action`, `get_anim_speed`, `teleport_forward(dist)`, `set_gravity`, `set_vertical_velocity`, `set_wall_collision`, `set_attack_speed`.
- Combat Flags (`GHMODS.Combat`): `set_attack_speed`, `set_wall_collision`, `set_god_free`, `set_muteki`, `set_pummel_anywhere`, `set_one_hit_dizzy`.

## Enemy (`GHMODS.Enemy`), Generic AI (`GHMODS.AI`) & Ally Shortcut (`GHMODS.Ally`)
- **`GHMODS.Enemy`**: `count`, `get_all`, `get_by_ptr`, `get_nearest(opts?)`, `get_in_radius(x, y, z, r, opts?)`, `for_each(fn, opts?)`, `set_hp`, `set_max_hp`, `damage`, `heal`, `kill`, `damage_all(amt, opts?)`, `dizzy_all(val?, opts?)`, `kill_all(opts?)`, `set_dizzy`, `hits_to_dizzy`, `set_pos`, `set_rot`, `set_action`, `teleport_to_player(ptr, dist?, y_off?)`, `push(ptr, dx, dy, dz)`, `set_demon_host`.
- **`GHMODS.AI`** (works across **all** enemy subclasses via generic `cEm` kind range `0x200..0x27F` and live collision bucket management via `cHitUnit_setGroup`):
  - `GHMODS.AI.set_faction(ptr, "player" | "enemy" | "ffa")` / `get_faction(ptr)` — `"player"` fights enemies alongside Gene (never attacks Gene or other allies); `"ffa"` attacks any nearby enemy regardless of faction; `"enemy"` restores hostile state and bucket `1`.
  - `GHMODS.AI.set_target(ptr, target_ptr)` / `clear_target(ptr)` — forces an enemy to duel a specific living `cEm*`.
  - `GHMODS.AI.set_behavior(ptr, { passive?, aggressive?, no_grab? })` — make an enemy docile, hyper-aggressive (bypasses attack-token cooldown), or unable to grab.
  - `GHMODS.AI.set_action(ptr, act, sub_act)` / `set_all_faction(faction, opts?)` / `set_all_behavior(behavior, opts?)`.
- **`GHMODS.Ally`** (backward-compatible shortcut): `convert(ptr)`, `restore(ptr)`, `restore_all()`, `count()`.

## Shop Powerups (`GHMODS.Shop`)
Reads/writes God Hand's actual `cCoreSave` shop upgrades directly:
- `GHMODS.Shop.get_vital_upgrades()` / `set_vital_upgrades(0..13)` — Life Gauge upgrades (`+20` max HP per level).
- `GHMODS.Shop.get_tension_upgrades()` / `set_tension_upgrades(0..5)` — God Hand Tension Gauge length upgrades.
- `GHMODS.Shop.get_orb_upgrades()` / `set_orb_upgrades(0..6)` — Max Roulette Orb slots.
- `GHMODS.Shop.get_combo_max(combo_idx)` / `set_combo_max(combo_idx, 1..6)` — Combo slot capacity (`combo_idx` `0..5`).

## Example (Reactive Low-HP Shockwave + Battle Royale AI)
```lua
GHMODS.Rule {
    key = "low_hp_dizzy",
    cooldown = 5.0,
    when = function(ctx) return ctx.player.hp > 0 and ctx.player.hp < 50 end,
    action = function()
        GHMODS.Enemy.dizzy_all(200, { exclude_ally = true })
        GHMODS.UI.toast("SHOCKWAVE!", 2.0, { no_box = true, x = 16, y = 78 })
    end,
}

GHMODS.Keybind {
    key = "chaos_arena",
    button = "DPAD_RIGHT",
    on_press = function()
        GHMODS.AI.set_all_faction("ffa")
        GHMODS.UI.toast("FREE-FOR-ALL!", 2.0)
    end,
}
```
