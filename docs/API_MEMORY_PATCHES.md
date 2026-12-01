# Memory, MIPS Patches, Code Caves & Modular Mods

## Raw EE Memory (`GHMODS.Mem`)
All addresses are PS2 Emotion Engine virtual addresses (`0x00100000..0x07FFFFFF`).
- Scalar reads/writes: `read_u8(a)`, `read_u16(a)`, `read_u32(a)`, `read_f32(a)`, `write_u8(a, v)`, `write_u16(a, v)`, `write_u32(a, v)`, `write_f32(a, v)`.
- Bulk buffers & strings:
  - `read_bytes(addr, len)` -> byte table `{b1, b2, ...}` (max 4096 bytes).
  - `write_bytes(addr, bytes_table_or_string)`
  - `read_string(addr, max_len?)` -> null-terminated string.
  - `write_string(addr, str)` -> writes bytes + `0x00`.

## Reversible MIPS Patching & Code Caves
- `GHMODS.Mem.patch_u32(addr, word)` — saves the original 32-bit instruction the first time `addr` is patched and writes `word`. Automatically reverted whenever mods reload.
- `GHMODS.Mem.unpatch(addr)` -> `boolean` — restores the saved original word at `addr`.
- `GHMODS.Mem.unpatch_all()` -> `integer` — restores every tracked patch.
- `GHMODS.Mem.alloc_cave(size_bytes)` -> `addr` — allocates 16-byte aligned scratch EE RAM from `0x02030000..0x0207FFFF` (320 KB, reset on mod reload). Returns `0` if full.
- `GHMODS.Mem.write_words(addr, { w1, w2, ... })` — writes an array of 32-bit little-endian MIPS words in one batch.

### Declarative Patches in `patches.toml`
You can also declare reversible MIPS patches in `mods/<mod_id>/patches.toml`:
```toml
[[mips_patch]]
addr = "0x001FAC00"
words = ["0x03E00008", "0x00000000"]
```
Patches declared in `patches.toml` are applied on mod load and automatically reverted on mod reload/disable.

## All 10,553 SLUS-21503 Symbols (`GHMODS.Sym` & `GHMODS.Fn`)
- `GHMODS.Sym.<name>` holds the exact EE address of all 10,553 mapped functions (`sdk/ghmods_symbols.lua` provides VS Code LuaLS autocomplete).
- `GHMODS.Fn.<name>(a0?, a1?, a2?, a3?)` dispatches a guest function call via the in-guest trampoline.

## Multi-File Modular Mods (`GHMODS.load_file` & `require`)
Split large mods across multiple `.lua` files inside `mods/<mod_id>/`:
```lua
-- mods/my_mod/main.lua
local hud = GHMODS.load_file("hud.lua")
local combat = require("combat")
```
`GHMODS.load_file(rel_path)` is sandboxed strictly inside the current mod's folder (rejects `..` and absolute paths). Saving any `.lua`, `mod.json`, or `patches.toml` inside `mods/` triggers an automatic live reload in ~0.5s without restarting PCSX2.
