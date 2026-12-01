---@meta
-- Lunar-GH / GHMODS Lua 5.4 Modding API Definitions (SLUS-21503)
-- Place or reference this `sdk/` folder in your VS Code LuaLS workspace for full autocomplete.
-- Every single one of the 10,553 SLUS-21503 functions is also typed in `sdk/ghmods_symbols.lua`.

---@class GhEnemyInfo
---@field ptr integer
---@field kind integer
---@field obj_id integer
---@field hp integer
---@field max_hp integer
---@field hp_ratio number # hp / max_hp clamped to 0..1
---@field dizzy integer # Current stun meter (triggers dizzy at 200)
---@field dizzy_max integer # Always 200
---@field dizzy_timer number # Remaining dizzy seconds when stunned
---@field is_dizzy boolean
---@field is_demon_host boolean # True when this enemy carries a deterministic Demon spawn
---@field is_ally boolean
---@field is_ffa boolean
---@field faction '"player"'|'"enemy"'|'"ffa"'
---@field ai_target integer # Explicit target override cEm* (0 = auto)
---@field ai_flags integer # Bitmask: b0=passive, b1=aggressive, b2=no_grab
---@field act integer
---@field sub_act integer
---@field pos_ptr integer
---@field x number
---@field y number
---@field z number
---@field rot_y number
---@field distance number

---@class GhEnemyFilterOpts
---@field exclude_ally? boolean
---@field only_ally? boolean
---@field only_ffa? boolean
---@field only_demon? boolean
---@field exclude_dizzy? boolean
---@field max_dist? number
---@field min_hp? integer
---@field max_hp? integer
---@field faction? '"player"'|'"enemy"'|'"ffa"'
---@field filter? fun(enemy: GhEnemyInfo): boolean

---@class GhAiBehaviorOpts
---@field passive? boolean # Enemy idles and does not attack
---@field aggressive? boolean # Bypasses attack-token cooldown timer
---@field no_grab? boolean # Prevents QTE grabs even against Gene

---@class GhPowerupOpts
---@field id string
---@field name? string
---@field description? string
---@field active? boolean
---@field regen_hp? integer
---@field attack_speed? number
---@field god_free? boolean
---@field zero_gravity? boolean
---@field no_clip? boolean

---@alias GhButton
---| '"L1"' | '"R1"' | '"L2"' | '"R2"' | '"L3"' | '"R3"'
---| '"CROSS"' | '"CIRCLE"' | '"SQUARE"' | '"TRIANGLE"'
---| '"START"' | '"SELECT"'
---| '"DPAD_UP"' | '"DPAD_DOWN"' | '"DPAD_LEFT"' | '"DPAD_RIGHT"'

---@class GhCalcContext
---@field event '"init"'|'"frame"'|'"room_change"'|'"room_clear"'|'"player_hit"'|'"player_heal"'|'"player_death"'|'"tension_full"'|'"enemy_hit"'|'"enemy_dizzy"'|'"enemy_spawn"'|'"enemy_death"'|'"attack"'|'"key_press"'|'"key_release"'|'"overlay_load"'
---@field dt number
---@field frame integer
---@field room integer
---@field old_room integer
---@field paused boolean
---@field in_menu boolean
---@field menu_kind integer
---@field pad_pressed integer
---@field pad_released integer
---@field pad_held integer
---@field enemy_count integer
---@field player { ptr: integer, hp: integer, max_hp: integer, hp_ratio: number, tension: number, max_tension: number, orbs: integer, max_orbs: integer, gold: integer, difficulty: integer, x: number, y: number, z: number, rot_y: number, anim_speed: number, act: integer, sub_act: integer }
---@field enemy? GhEnemyInfo
---@field enemy_ptr? integer
---@field damage? integer
---@field amount? integer
---@field action_id? integer
---@field sub_action? integer
---@field mod_ptr? integer
---@field overlay_count? integer

---@class GhCalcResult
---@field damage_mult? number
---@field damage_add? number
---@field dizzy_add? number
---@field stun_add? number
---@field dizzy_all? number # Applies dizzy value to all hostile enemies
---@field damage_all? number # Deals flat AoE damage to all hostile enemies
---@field heal? number
---@field heal_pct? number # Heals fraction of max_hp (e.g. 0.1 = +10%)
---@field tension_add? number
---@field orbs_add? number
---@field gold_add? number
---@field difficulty_add? integer
---@field speed_mult? number
---@field god_free? boolean
---@field muteki? boolean
---@field gravity? number
---@field message? string
---@field color? string|integer
---@field duration? number

---@class GhHookHandle
---@field remove fun()
---@field is_active fun(): boolean

---@class GhTimerHandle
---@field cancel fun()
---@field pause fun()
---@field resume fun()
---@field is_active fun(): boolean

---@class GhRuleDef
---@field key string
---@field trigger? string # Default "frame"; supports any GHMODS event name
---@field cooldown? number # Minimum seconds between triggers
---@field once_per_room? boolean
---@field allow_in_menu? boolean
---@field active? boolean
---@field when? fun(ctx: GhCalcContext): boolean
---@field action fun(ctx: GhCalcContext, rule: GhRuleDef)
---@field enable? fun(self: GhRuleDef)
---@field disable? fun(self: GhRuleDef)
---@field remove? fun(self: GhRuleDef)

---@class GhStatusDef
---@field duration? number # Seconds before expiry (nil = infinite until removed)
---@field tick? number # Seconds between on_tick calls
---@field persist_room? boolean # Keep player status across room changes
---@field stacks? integer
---@field data? table
---@field on_apply? fun(status: GhStatusObj)
---@field on_tick? fun(status: GhStatusObj, ctx: GhCalcContext)
---@field on_expire? fun(status: GhStatusObj, ctx: GhCalcContext)
---@field on_remove? fun(status: GhStatusObj, ctx?: GhCalcContext)

---@class GhStatusObj : GhStatusDef
---@field id string
---@field target '"player"'|integer
---@field mod_id string
---@field remaining? number

---@class GhModObject
---@field id string
---@field name string
---@field prefix string
---@field version string
---@field author string
---@field priority integer
---@field path string
---@field config table
---@field save_config fun(self: GhModObject)
---@field load_file fun(self: GhModObject, rel_path: string): any
---@field save_value fun(self: GhModObject, key: string, val: any)
---@field load_value fun(self: GhModObject, key: string, default?: string): string?

---@class GhPerkDef
---@field key string
---@field name? string
---@field description? string
---@field loc_txt? { name?: string, text?: string }
---@field active? boolean
---@field config? table
---@field regen_hp? integer # HP regenerated per second
---@field attack_speed? number
---@field god_free? boolean
---@field zero_gravity? boolean
---@field no_clip? boolean
---@field on_enable? fun(self: GhPerkDef)
---@field on_disable? fun(self: GhPerkDef)
---@field on_frame? fun(self: GhPerkDef, dt: number, ctx: GhCalcContext)
---@field calculate? fun(self: GhPerkDef, ctx: GhCalcContext): GhCalcResult?

---@class GhKeybindDef
---@field key? string
---@field button GhButton
---@field label? string
---@field allow_in_menu? boolean
---@field active? boolean
---@field on_press fun(self: GhKeybindDef, ctx: GhCalcContext)

---@class GhHudDef
---@field key string
---@field z? integer
---@field active? boolean
---@field visible? boolean|fun(self: GhHudDef, ctx: GhCalcContext): boolean
---@field draw fun(self: GhHudDef, ui: GhUiApi, ctx: GhCalcContext)

---@class GHMODS
---@field current_mod GhModObject
---@field Mods table<string, GhModObject>
---@field Perks table<string, GhPerkDef>
---@field Techniques table<string, table>
---@field Roulettes table<string, table>
---@field Keybinds table<string, GhKeybindDef>
---@field HUDs table<string, GhHudDef>
---@field Player GhPlayerApi
---@field Enemy GhEnemyApi
---@field Ally GhAllyApi
---@field Camera GhCameraApi
---@field Combat GhCombatApi
---@field Technique GhTechniqueApi
---@field Roulette GhRouletteApi
---@field Shop GhShopApi
---@field Powerup GhPowerupApi
---@field World GhWorldApi
---@field Input GhInputApi
---@field UI GhUiApi
---@field Hook GhHookApi
---@field Sym GhSymTable
---@field Fn GhFnTable
---@field Mem GhMemApi
---@field Mod GhModApi
---@field Log GhLogApi
GHMODS = {}

---@type GhModObject
MOD = {}

---Register a declarative toggleable Perk with config, lifecycle callbacks, and composable `calculate(self, ctx)`.
---@param def GhPerkDef
---@return GhPerkDef
function GHMODS.Perk(def) return def end

---Register a declarative button Keybind (automatically ignored in menus unless `allow_in_menu = true`).
---@param def GhKeybindDef
---@return { key: string, def: GhKeybindDef, remove: fun() }
function GHMODS.Keybind(def) return { key = "", def = def, remove = function() end } end

---Register a z-sorted declarative HUD widget rendered inside the native PS2 GS framebuffer.
---@param def GhHudDef
---@return { key: string, def: GhHudDef, remove: fun() }
function GHMODS.HUD(def) return { key = "", def = def, remove = function() end } end

---Register localized strings (`{ ["en-us"] = { key = "Hello {name}" } }`).
---@param tbl table
function GHMODS.Localization(tbl) end

---Look up a localized string with optional `{placeholder}` table or fallback string.
---@param key string
---@param vars_or_fallback? table|string
---@return string
function GHMODS.loc(key, vars_or_fallback) return key end

---Override or extend an existing vanilla or mod-registered object (`"perk"|"technique"|"roulette"|"hud"`).
---@param kind '"perk"'|'"technique"'|'"roulette"'|'"hud"'
---@param key string
---@param patch table
---@return table
function GHMODS.take_ownership(kind, key, patch) return patch end

---@class GhPlayerApi
GHMODS.Player = {}
function GHMODS.Player.get_ptr() return 0 end
function GHMODS.Player.get_hp() return 0 end
function GHMODS.Player.get_max_hp() return 0 end
function GHMODS.Player.get_hp_ratio() return 1.0 end
function GHMODS.Player.set_hp(hp) end
function GHMODS.Player.set_max_hp(hp) end
function GHMODS.Player.heal(amount) end
---@param non_lethal? boolean
function GHMODS.Player.damage(amount, non_lethal) end
function GHMODS.Player.get_tension() return 0.0 end
function GHMODS.Player.get_max_tension() return 120.0 end
function GHMODS.Player.set_tension(val) end
function GHMODS.Player.add_tension(delta) end
---@return integer orbs_filled, integer max_orbs
function GHMODS.Player.get_roulette_orbs() return 0, 3 end
function GHMODS.Player.set_roulette_orbs(count) end
function GHMODS.Player.add_orbs(delta) end
---@return number x, number y, number z
function GHMODS.Player.get_pos() return 0.0, 0.0, 0.0 end
function GHMODS.Player.set_pos(x, y, z) end
function GHMODS.Player.get_rot() return 0.0 end
function GHMODS.Player.set_rot(rot_y) end
---@return integer act, integer sub_act
function GHMODS.Player.get_action() return 0, 0 end
function GHMODS.Player.set_action(act, sub_act) end
function GHMODS.Player.get_anim_speed() return 1.0 end
function GHMODS.Player.teleport_forward(dist) end
function GHMODS.Player.get_gold() return 0 end
function GHMODS.Player.set_gold(gold) end
function GHMODS.Player.add_gold(delta) end
function GHMODS.Player.get_difficulty() return 0 end
function GHMODS.Player.set_difficulty(diff) end
function GHMODS.Player.set_gravity(accel) end
function GHMODS.Player.set_vertical_velocity(vy) end
function GHMODS.Player.set_wall_collision(enabled) end
function GHMODS.Player.set_attack_speed(mult) end
function GHMODS.Player.give_skill(id_or_key) end
function GHMODS.Player.set_combo_slot(combo_idx, slot_idx, skill_id, level) end
function GHMODS.Player.set_roulette_slot(slot_idx, reel_id) end
function GHMODS.Player.unlock_god_reel(reel_id) end
function GHMODS.Player.set_keys(count) end

---@class GhEnemyApi
GHMODS.Enemy = {}
function GHMODS.Enemy.count() return 0 end
---@return GhEnemyInfo[]
function GHMODS.Enemy.get_all() return {} end
---@return GhEnemyInfo?
function GHMODS.Enemy.get_by_ptr(ptr) return nil end
---@param opts? GhEnemyFilterOpts
---@return GhEnemyInfo?
function GHMODS.Enemy.get_nearest(opts) return nil end
---@param opts? GhEnemyFilterOpts
---@return GhEnemyInfo[]
function GHMODS.Enemy.get_in_radius(x, y, z, radius, opts) return {} end
---@param fn fun(enemy: GhEnemyInfo)
---@param opts? GhEnemyFilterOpts
---@return integer matched_count
function GHMODS.Enemy.for_each(fn, opts) return 0 end
function GHMODS.Enemy.set_hp(ptr, hp) end
function GHMODS.Enemy.set_max_hp(ptr, hp) end
function GHMODS.Enemy.damage(ptr, amount) end
function GHMODS.Enemy.heal(ptr, amount) end
function GHMODS.Enemy.kill(ptr) end
---@param opts? GhEnemyFilterOpts
---@return integer affected
function GHMODS.Enemy.damage_all(amount, opts) return 0 end
---@param val? integer # Default 200
---@param opts? GhEnemyFilterOpts
---@return integer affected
function GHMODS.Enemy.dizzy_all(val, opts) return 0 end
---@param opts? GhEnemyFilterOpts
---@return integer affected
function GHMODS.Enemy.kill_all(opts) return 0 end
function GHMODS.Enemy.set_dizzy(ptr, val) end
function GHMODS.Enemy.hits_to_dizzy(ptr, stun_per_hit) return 0 end
function GHMODS.Enemy.set_pos(ptr, x, y, z) end
function GHMODS.Enemy.set_rot(ptr, rot_y) end
function GHMODS.Enemy.set_action(ptr, act, sub_act) end
function GHMODS.Enemy.teleport_to_player(ptr, dist, y_offset) end
function GHMODS.Enemy.push(ptr, dx, dy, dz) end
function GHMODS.Enemy.set_demon_host(ptr, enabled) end
function GHMODS.Enemy.set_ally_tag(ptr, ally) end

---@class GhAiApi
GHMODS.AI = {}
---@param faction '"player"'|'"enemy"'|'"ffa"'
function GHMODS.AI.set_faction(ptr, faction) end
---@return '"player"'|'"enemy"'|'"ffa"'
function GHMODS.AI.get_faction(ptr) return "enemy" end
---@param target_ptr? integer
function GHMODS.AI.set_target(ptr, target_ptr) end
function GHMODS.AI.clear_target(ptr) end
---@param opts GhAiBehaviorOpts
function GHMODS.AI.set_behavior(ptr, opts) end
function GHMODS.AI.set_action(ptr, act, sub_act) end
---@param faction '"player"'|'"enemy"'|'"ffa"'
---@param opts? GhEnemyFilterOpts
---@return integer affected
function GHMODS.AI.set_all_faction(faction, opts) return 0 end
---@param behavior_opts GhAiBehaviorOpts
---@param filter_opts? GhEnemyFilterOpts
---@return integer affected
function GHMODS.AI.set_all_behavior(behavior_opts, filter_opts) return 0 end

---@class GhAllyApi
GHMODS.Ally = {}
function GHMODS.Ally.convert(ptr) end
function GHMODS.Ally.restore(ptr) end
---@return integer restored_count
function GHMODS.Ally.restore_all() return 0 end
function GHMODS.Ally.count() return 0 end

---@class GhCameraApi
GHMODS.Camera = {}
function GHMODS.Camera.get_ptr() return 0 end
function GHMODS.Camera.get_fov() return 31.0 end
function GHMODS.Camera.set_fov(deg) end
---@return number pitch, number yaw, number distance
function GHMODS.Camera.get_orbit() return 0.0, 0.0, 4.0 end
function GHMODS.Camera.set_frozen(on) end

---@class GhCombatApi
GHMODS.Combat = {}
function GHMODS.Combat.set_attack_speed(mult) end
function GHMODS.Combat.set_wall_collision(enabled) end
function GHMODS.Combat.set_god_free(on) end
function GHMODS.Combat.set_muteki(on) end
function GHMODS.Combat.set_pummel_anywhere(on) end
function GHMODS.Combat.set_one_hit_dizzy(on) end

---@class GhTechniqueApi
GHMODS.Technique = {}
---@return integer?
function GHMODS.Technique.id(key) return 0 end
function GHMODS.Technique.unlock_all() end
function GHMODS.Technique.equip(combo_idx, slot_idx, key_or_id, level) end
function GHMODS.Technique.set_max_slots(combo_idx, slots) end

---@class GhRouletteApi
GHMODS.Roulette = {}
---@return integer?
function GHMODS.Roulette.id(key) return 0 end
function GHMODS.Roulette.unlock_all() end
function GHMODS.Roulette.equip(slot_idx, reel_id) end
function GHMODS.Roulette.set_entry(id, price, orb_cost, shop_flag) end

---@class GhPowerupApi
GHMODS.Powerup = {}
---@param opts GhPowerupOpts
function GHMODS.Powerup.register(opts) end
function GHMODS.Powerup.is_active(id) return false end
function GHMODS.Powerup.set_active(id, on) end

---@class GhWorldApi
GHMODS.World = {}
function GHMODS.World.room_id() return 0 end
function GHMODS.World.frame_count() return 0 end
function GHMODS.World.is_paused() return false end
function GHMODS.World.in_menu() return false end
function GHMODS.World.menu_kind() return -1 end
function GHMODS.World.set_60fps(on) end
function GHMODS.World.set_enemies_frozen(on) end
function GHMODS.World.set_god_free(on) end
function GHMODS.World.unlock_all_skills_debug(on) end
---@return number sx, number sy, boolean visible
function GHMODS.World.project(wx, wy, wz, screen_w, screen_h) return 0, 0, false end

---@class GhInputApi
GHMODS.Input = {}
---@param btn GhButton
function GHMODS.Input.is_held(btn) return false end
---@param btn GhButton
function GHMODS.Input.just_pressed(btn) return false end
---@param btn GhButton
function GHMODS.Input.just_released(btn) return false end
function GHMODS.Input.held_mask() return 0 end
function GHMODS.Input.set_disabled(off) end

---@class GhUiApi
GHMODS.UI = {}
---Native PS2 GS UI rendered inside the game framebuffer (virtual 640x448 canvas, scales with PCSX2 resolution & shaders).
---@param align? '"left"'|'"center"'|integer
---@param opts? { sx?: number, sy?: number }
function GHMODS.UI.text(x, y, text, color, size, align, opts) end
function GHMODS.UI.rect(x, y, w, h, fill, stroke) end
function GHMODS.UI.rect_outline(x, y, w, h, color, thickness) end
function GHMODS.UI.bar(x, y, w, h, ratio, fg, bg, label) end
---@param opts? { w?: number, h?: number, text_dx?: number, text_dy?: number, size?: number, border?: string|integer }
function GHMODS.UI.badge(x, y, tag, bg, fg, opts) end
function GHMODS.UI.circle(x, y, r, color, filled) end
function GHMODS.UI.line(x1, y1, x2, y2, color, width) end
function GHMODS.UI.world_text(wx, wy, wz, offset_y, text, color, size) end
function GHMODS.UI.world_bar(wx, wy, wz, offset_y, w, h, ratio, fg, bg, label) end
---@param opts? { w?: number, h?: number, text_dx?: number, text_dy?: number, size?: number, border?: string|integer }
function GHMODS.UI.world_badge(wx, wy, wz, offset_y, tag, bg, fg, opts) end
---@param opts? { x?: number, y?: number, color?: string|integer, bg?: string|integer, border?: string|integer, size?: number, sx?: number, sy?: number, align?: '"left"'|'"center"'|integer, no_box?: boolean }
--- Shows a temporary auto-sized notification banner (or text-only toast when `no_box = true`).
--- `opts` fields (all optional):
---   `x`, `y` (640x448 screen coords), `w`, `h` (override auto-fit box size),
---   `pad_x`, `pad_y` (box padding), `text_dx`, `text_dy` (fine text offset),
---   `size`, `sx`, `sy` (font scale), `color`/`fg` (text `#RRGGBBAA`),
---   `bg` (box fill), `border` (box outline), `align` (`"center"` | `"left"`), `no_box` (bool).
---@param msg string
---@param secs? number
---@param opts? table
function GHMODS.UI.toast(msg, secs, opts) end
---Draw a native 3D cIDBase_trans gauge attached to an enemy's 3D HP bar (offset_y > 0 = below, < 0 = above).
function GHMODS.UI.enemy_bar(ptr, ratio, color, offset_y, scale_y) end
---@return number w, number h
function GHMODS.UI.screen_size() return 640, 448 end

---@class GhHookApi
GHMODS.Hook = {}
---@return GhHookHandle
function GHMODS.Hook.on_init(fn) return {} end
---@return GhHookHandle
function GHMODS.Hook.on_frame(fn) return {} end
---@param fn fun(new_room: integer, old_room: integer, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_room_change(fn) return {} end
---@param fn fun(room: integer, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_room_clear(fn) return {} end
---@param btn GhButton
---@param fn fun(ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_key_press(btn, fn) return {} end
---@param btn GhButton
---@param fn fun(ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_key_release(btn, fn) return {} end
---@param fn fun(mod_ptr: integer, count: integer, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_overlay_load(fn) return {} end
---@param fn fun(enemy: GhEnemyInfo, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_enemy_spawn(fn) return {} end
---@param fn fun(enemy_ptr: integer, enemy?: GhEnemyInfo, ctx?: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_enemy_death(fn) return {} end
---@param fn fun(enemy: GhEnemyInfo, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_enemy_dizzy(fn) return {} end
---@param fn fun(damage: integer, hp: integer, max_hp: integer, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_player_hit(fn) return {} end
---@param fn fun(amount: integer, hp: integer, max_hp: integer, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_player_heal(fn) return {} end
---@param fn fun(ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_player_death(fn) return {} end
---@param fn fun(ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_tension_full(fn) return {} end
---@param fn fun(enemy: GhEnemyInfo, damage: integer, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_enemy_hit(fn) return {} end
---@param fn fun(action_id: integer, sub_action: integer, ctx: GhCalcContext)
---@return GhHookHandle
function GHMODS.Hook.on_attack(fn) return {} end
---@param fn fun(ctx: GhCalcContext): GhCalcResult?
---@return GhHookHandle
function GHMODS.Hook.on_calculate(fn) return {} end

---Register a declarative reactive Rule (e.g. "when Gene HP < 50 -> dizzy all enemies").
---@param def GhRuleDef
---@return GhRuleDef
function GHMODS.Rule(def) return def end

---@class GhTimerApi
GHMODS.Timer = {}
---@param seconds number
---@param fn fun(ctx: GhCalcContext)
---@param opts? { ignore_pause?: boolean }
---@return GhTimerHandle
function GHMODS.Timer.after(seconds, fn, opts) return {} end
---@param seconds number
---@param fn fun(ctx: GhCalcContext)
---@param opts? { ignore_pause?: boolean }
---@return GhTimerHandle
function GHMODS.Timer.every(seconds, fn, opts) return {} end
function GHMODS.Timer.cancel_all() end

---@class GhEventApi
GHMODS.Event = {}
---@param name string
---@param fn fun(...: any)
---@return GhHookHandle
function GHMODS.Event.on(name, fn) return {} end
---@param name string
---@param fn fun(...: any)
---@return GhHookHandle
function GHMODS.Event.once(name, fn) return {} end
---@param name string
---@return integer listener_count
function GHMODS.Event.emit(name, ...) return 0 end

---@class GhStatusApi
GHMODS.Status = {}
---@param target '"player"'|integer
---@param id string
---@param def? GhStatusDef
---@return GhStatusObj
function GHMODS.Status.apply(target, id, def) return {} end
---@param target '"player"'|integer
---@param id string
---@return boolean
function GHMODS.Status.has(target, id) return false end
---@param target '"player"'|integer
---@param id string
---@return GhStatusObj?
function GHMODS.Status.get(target, id) return nil end
---@param target '"player"'|integer
---@return table<string, GhStatusObj>
function GHMODS.Status.get_all(target) return {} end
---@param target '"player"'|integer
---@param id string
function GHMODS.Status.remove(target, id) end
---@param target '"player"'|integer
function GHMODS.Status.clear(target) end

---@class GhMathApi
GHMODS.Math = {}
function GHMODS.Math.clamp(v, lo, hi) return v end
function GHMODS.Math.lerp(a, b, t) return a end
function GHMODS.Math.dist(x1, y1, z1, x2, y2, z2) return 0.0 end
function GHMODS.Math.dist2d(x1, z1, x2, z2) return 0.0 end
function GHMODS.Math.angle_between(x1, z1, x2, z2) return 0.0 end
function GHMODS.Math.chance(prob) return false end

---@class GhShopApi
GHMODS.Shop = {}
function GHMODS.Shop.get_vital_upgrades() return 0 end
function GHMODS.Shop.set_vital_upgrades(level) end
function GHMODS.Shop.get_tension_upgrades() return 0 end
function GHMODS.Shop.set_tension_upgrades(level) end
function GHMODS.Shop.get_orb_upgrades() return 0 end
function GHMODS.Shop.set_orb_upgrades(level) end
function GHMODS.Shop.get_combo_max(combo_idx) return 0 end
function GHMODS.Shop.set_combo_max(combo_idx, slots) end

---@class GhMemApi
GHMODS.Mem = {}
function GHMODS.Mem.read_u8(addr) return 0 end
function GHMODS.Mem.read_u16(addr) return 0 end
function GHMODS.Mem.read_u32(addr) return 0 end
function GHMODS.Mem.read_f32(addr) return 0.0 end
function GHMODS.Mem.write_u8(addr, val) end
function GHMODS.Mem.write_u16(addr, val) end
function GHMODS.Mem.write_u32(addr, val) end
function GHMODS.Mem.write_f32(addr, val) end
--- Writes a 32-bit word to EE RAM (ideal for data/tables/live flags).
--- Note: PCSX2's EE recompiler caches translated code blocks; for static MIPS code patches,
--- prefer `[[mips_patch]]` in `patches.toml` (applied at boot before instruction cache init).
---@param addr integer
---@param word integer
function GHMODS.Mem.patch_u32(addr, word) end
function GHMODS.Mem.unpatch(addr) return false end
function GHMODS.Mem.unpatch_all() return 0 end
function GHMODS.Mem.flush_cache() end
function GHMODS.Mem.alloc_cave(size_bytes) return 0 end
function GHMODS.Mem.write_words(addr, words) end
---@return integer[]
function GHMODS.Mem.read_bytes(addr, len) return {} end
function GHMODS.Mem.write_bytes(addr, data) end
function GHMODS.Mem.read_string(addr, max_len) return "" end
function GHMODS.Mem.write_string(addr, str) end

---Load and execute a Lua file relative to the current mod's directory inside the mod's sandbox.
---@param rel_path string
---@return any
function GHMODS.load_file(rel_path) return nil end

---@class GhSymTable
GHMODS.Sym = {}
function GHMODS.Sym.count() return 10553 end
function GHMODS.Sym.addr(name) return 0 end
---@return { name: string, start: integer, ["end"]: integer, size: integer }?
function GHMODS.Sym.info(name) return nil end
---@return { name: string, addr: integer, size: integer }[]
function GHMODS.Sym.find(substr, limit) return {} end

---@class GhFnTable
GHMODS.Fn = {}
---@return integer v0, integer v1, number f0
function GHMODS.Fn.call(target, a0, a1, a2, a3, f12, f13, f14, f15) return 0, 0, 0.0 end
function GHMODS.Fn.nop(target) end
function GHMODS.Fn.force_return(target, val) end
function GHMODS.Fn.restore(target) end

---@class GhModApi
---@field config table
GHMODS.Mod = {}
function GHMODS.Mod.current_id() return "" end
function GHMODS.Mod.save_config() end
function GHMODS.Mod.save_value(key, val) end
function GHMODS.Mod.load_value(key, default) return default end

---@class GhLogApi
GHMODS.Log = {}
function GHMODS.Log.info(msg) end
function GHMODS.Log.warn(msg) end
function GHMODS.Log.error(msg) end
