# GHMODS Native PS2 UI API (`GHMODS.UI`)

All `GHMODS.UI.*` calls render natively inside the PS2 Graphics Synthesizer (GS) framebuffer on a `640x448` virtual canvas (`Draw_Poly_sc` + `cMessDrawFont`), and `GHMODS.UI.enemy_bar` renders natively in 3D via `cIDBase_trans`. Everything scales automatically with PCSX2 internal resolution, aspect ratio, shaders, and screenshots.

## Coordinates & Colors
- Canvas: `GHMODS.UI.screen_size()` returns `640, 448`.
- Colors accept `#RRGGBB`, `#RRGGBBAA`, or `0xRRGGBBAA` integers (converted to PS2 GS `ABGR`, alpha `0x00..0x80`).
- Hide HUD elements during splash/loading screens with `if GHMODS.Player.get_max_hp() <= 0 then return end`.

## 2D Primitives
- `GHMODS.UI.text(x, y, text, color?, size?, align?, opts?)`
  - `align`: `"left"` / `0` (default) or `"center"` / `1`.
  - `opts`: `{ sx = number, sy = number }` for independent horizontal/vertical glyph scaling.
- `GHMODS.UI.rect(x, y, w, h, fill_col?, border_col?)`
  - Draws a filled quad with optional 1px non-overlapping outer border strips.
- `GHMODS.UI.rect_outline(x, y, w, h, color?, thickness?)`
  - Draws a hollow rectangular frame with custom border thickness (`1..16` px).
- `GHMODS.UI.bar(x, y, w, h, ratio, fg_col?, bg_col?, label?)`
  - Draws a horizontal progress bar (`ratio` clamped to `0.0..1.0`).
- `GHMODS.UI.line(x1, y1, x2, y2, color?, width?)`
  - Draws a horizontal/vertical line or thin divider bar.
- `GHMODS.UI.badge(x, y, tag, bg_col?, fg_col?, opts?)`
  - Centered pill badge. `opts`: `{ w?, h?, text_dx?, text_dy?, size?, border? }`.
- `GHMODS.UI.toast(msg, secs?, opts?)`
  - Timed notification. `opts`: `{ x?, y?, color?, bg?, border?, size?, sx?, sy?, align?, no_box? }`.

## 3D World Primitives
- `GHMODS.UI.enemy_bar(ptr, ratio, color?, offset_y?, scale_y?)`
  - Native 3D bar attached to an enemy's vanilla HP bar (`offset_y < 0` above HP, `offset_y > 0` below HP; e.g. `-8.0` status indicator, `+6.0` dizzy gauge).
- `GHMODS.UI.world_text(wx, wy, wz, oy, text, color?, size?)`
  - Projects any 3D world position `(wx, wy + oy, wz)` (Player, Enemy, Props) to 2D screen text.
- `GHMODS.UI.world_bar(wx, wy, wz, oy, w, h, ratio, fg_col?, bg_col?, label?)`
  - Projects a progress bar onto any 3D world position.
- `GHMODS.UI.world_badge(wx, wy, wz, oy, tag, bg_col?, fg_col?, opts?)`
  - Projects a customizable badge onto any 3D world position (`opts` same as `UI.badge`).

## Example (Compact Text-Only HUD & Toast)
```lua
local TOAST_OPTS = { no_box = true, x = 16, y = 78, align = "left", size = 9 }

GHMODS.Hook.on_init(function()
    GHMODS.UI.toast("MOD LOADED", 2.0, TOAST_OPTS)
end)

GHMODS.Hook.on_frame(function()
    local hp, max_hp = GHMODS.Player.get_hp(), GHMODS.Player.get_max_hp()
    if max_hp <= 0 then return end
    GHMODS.UI.text(16, 54, string.format("HP:%d/%d", hp, max_hp), "#E8C468FF", 9)
    for _, e in ipairs(GHMODS.Enemy.get_all()) do
        if e.dizzy > 0 then
            GHMODS.UI.enemy_bar(e.ptr, math.min(e.dizzy / 200, 1.0), "#FFC000FF", 6.0, 0.5)
        end
    end
end)
```
