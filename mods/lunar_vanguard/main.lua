-- Lunar Vanguard: Official Declarative Showcase Mod for GHMODS (SLUS-21503)
-- Demonstrates declarative Perks, Keybinds, z-sorted HUD widgets, Localization,
-- 3D enemy gauges, Ally conversion, and composable `calculate(self, ctx)` hooks.

local announced_room = -1
local TOAST_OPTS = { no_box = true, x = 16, y = 78, align = "left", size = 9, color = "#F5F7FCFF" }

local function toast(msg, sec)
    GHMODS.UI.toast(msg, sec or 2.2, TOAST_OPTS)
end

-- 1. Localization
GHMODS.Localization {
    ["en-us"] = {
        lv_ready = "LUNAR VANGUARD READY",
        lv_ally_ok = "ALLY RECRUITED (0x{id}, {hp} HP)",
        lv_no_enemy = "NO ENEMY NEARBY",
        lv_meter_full = "TENSION 100% + 6 ORBS",
        lv_demon_room = "ROOM {room} : {count} DEMON HOST",
    },
}

-- 2. Declarative Toggleable Perks (also controllable from the Lunar-GH GUI Overview)
local dizzy_perk = GHMODS.Perk {
    key = "one_hit_dizzy",
    name = "One-Hit Dizzy",
    description = "Primes every nearby enemy stun meter to 199/200.",
    active = false,
    on_frame = function(self, _dt, _ctx)
        for _, e in ipairs(GHMODS.Enemy.get_all()) do
            if not e.is_ally and e.dizzy < 199 and e.dizzy_timer <= 0 then
                GHMODS.Enemy.set_dizzy(e.ptr, 199)
            end
        end
    end,
}

local noclip_perk = GHMODS.Perk {
    key = "moonwalk",
    name = "Noclip & Float",
    description = "Disables wall collision and gravity for free traversal.",
    active = false,
    zero_gravity = true,
    no_clip = true,
    on_enable = function() toast("NOCLIP + FLOAT: ON", 2.0) end,
    on_disable = function() toast("NOCLIP + FLOAT: OFF", 2.0) end,
}

-- 3. Declarative Keybinds (automatically suppressed in pause/shop menus)
GHMODS.Keybind {
    key = "recruit_ally",
    button = "DPAD_LEFT",
    label = "Recruit Nearest Enemy as Ally",
    on_press = function()
        local best = GHMODS.Enemy.get_nearest({ exclude_ally = true })
        if best then
            GHMODS.Ally.convert(best.ptr)
            GHMODS.Enemy.set_hp(best.ptr, best.max_hp)
            toast(GHMODS.loc("lv_ally_ok", { id = string.format("%X", best.obj_id), hp = best.max_hp }), 2.5)
        elseif GHMODS.Ally.count() > 0 then
            local n = GHMODS.Ally.restore_all()
            toast(string.format("ALLIES RESTORED (%d)", n), 2.2)
        else
            toast(GHMODS.loc("lv_no_enemy"), 1.8)
        end
    end,
}

GHMODS.Keybind {
    key = "toggle_ffa",
    button = "DPAD_RIGHT",
    label = "Toggle Free-For-All Chaos",
    on_press = function()
        local any_ffa = GHMODS.Enemy.get_nearest({ only_ffa = true }) ~= nil
        if any_ffa then
            local n = GHMODS.AI.set_all_faction("enemy", { only_ffa = true })
            toast(string.format("FFA OFF (%d RESTORED)", n), 2.0)
        else
            local n = GHMODS.AI.set_all_faction("ffa", { exclude_ally = true })
            toast(string.format("FREE-FOR-ALL (%d ENEMIES)", n), 2.2)
        end
    end,
}

GHMODS.Keybind {
    key = "refill_meters",
    button = "L3",
    label = "Fill Tension & Orbs",
    on_press = function()
        GHMODS.Player.set_tension(120.0)
        GHMODS.Player.set_roulette_orbs(6)
        toast(GHMODS.loc("lv_meter_full"), 2.0)
    end,
}

GHMODS.Keybind {
    key = "toggle_dizzy",
    button = "R3",
    label = "Toggle One-Hit Dizzy",
    on_press = function()
        dizzy_perk.active = not dizzy_perk.active
        GHMODS.Powerup.set_active(dizzy_perk.id, dizzy_perk.active)
        toast("ONE-HIT DIZZY: " .. (dizzy_perk.active and "ON" or "OFF"), 2.0)
    end,
}

GHMODS.Keybind {
    key = "toggle_noclip",
    button = "SELECT",
    label = "Toggle Noclip + Float",
    on_press = function()
        noclip_perk.active = not noclip_perk.active
        GHMODS.Powerup.set_active(noclip_perk.id, noclip_perk.active)
        toast("NOCLIP + FLOAT: " .. (noclip_perk.active and "ON" or "OFF"), 2.0)
    end,
}

-- 4. Declarative Native PS2 GS HUD + 3D Enemy Gauges
GHMODS.HUD {
    key = "vanguard_hud",
    z = 10,
    visible = function(_self, ctx)
        return ctx.player.max_hp > 0 and not ctx.in_menu
    end,
    draw = function(_self, ui, ctx)
        local enemies = GHMODS.Enemy.get_all()
        local demon_hosts = 0
        for _, e in ipairs(enemies) do
            if e.is_demon_host then
                demon_hosts = demon_hosts + 1
                ui.enemy_bar(e.ptr, 1.0, "#FF2848FF", -8.0, 0.42)
            elseif e.is_ally then
                ui.enemy_bar(e.ptr, 1.0, "#60FF50FF", -8.0, 0.42)
            elseif e.is_ffa then
                ui.enemy_bar(e.ptr, 1.0, "#FF9020FF", -8.0, 0.42)
            elseif e.is_dizzy then
                ui.enemy_bar(e.ptr, 1.0, "#40E0FFFF", -8.0, 0.42)
            end
            local stun = e.dizzy_timer > 0 and (e.dizzy_timer / 150.0) or (e.dizzy / (e.dizzy_max > 0 and e.dizzy_max or 200))
            if stun > 0.01 then
                ui.enemy_bar(e.ptr, math.min(stun, 1.0), "#FFC000FF", 6.0, 0.50)
            end
        end

        if ctx.room ~= announced_room and #enemies > 0 then
            announced_room = ctx.room
            if demon_hosts > 0 then
                toast(GHMODS.loc("lv_demon_room", { room = string.format("%03X", ctx.room), count = demon_hosts }), 3.0)
            end
        end

        local p = ctx.player
        ui.text(
            16, 54,
            string.format("RM:%03X HP:%d/%d TP:%d ORB:%d/%d EN:%d AL:%d", ctx.room, p.hp, p.max_hp, math.floor(p.tension), p.orbs, p.max_orbs, #enemies, GHMODS.Ally.count()),
            "#E8C468FF", 9
        )
        if demon_hosts > 0 then
            ui.text(16, 66, string.format("DEMON:%d", demon_hosts), "#FF3858FF", 9)
        end
    end,
}

GHMODS.Hook.on_init(function()
    toast(GHMODS.loc("lv_ready"), 2.5)
end)

GHMODS.Log.info(MOD.name .. " v" .. MOD.version .. " active (" .. GHMODS.Sym.count() .. " SLUS-21503 functions mapped).")
