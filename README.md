<div align="center">

# Lunar-GH

### The Non-Destructive Mod Loader, Runtime Orchestrator & Lua 5.4 SDK for *God Hand* (PS2)

![Platform](https://img.shields.io/badge/Game-God%20Hand%20(PS2%20SLUS--21503)-orange?style=for-the-badge)
![Emulator](https://img.shields.io/badge/PCSX2-128MB%20EE%20%2B%20PINE-blue?style=for-the-badge)
![Rust](https://img.shields.io/badge/Core-Rust%20%2B%20MIPS%20R5900-dea584?style=for-the-badge)
![Lua](https://img.shields.io/badge/Scripting-Lua%205.4%20SDK-2c2d72?style=for-the-badge)
![License](https://img.shields.io/badge/License-MIT-2ea44f?style=for-the-badge)
[![CI](https://github.com/minhate/Lunar-GH/actions/workflows/ci.yml/badge.svg)](https://github.com/minhate/Lunar-GH/actions/workflows/ci.yml)

**Zero ISO repacking. Instant boot. Live Lua hot-reload. Native PS2 GS HUD & 3D world gauges.**

[Quick Start (Players)](#-quick-start-players) ·
[Create a Mod in 15 Lines](#-create-a-mod-in-15-lines-of-lua) ·
[Documentation](#-documentation) ·
[Contributing](CONTRIBUTING.md)

</div>

---

## Why Lunar-GH?

Modding PS2 games usually means unpacking multi-gigabyte ISOs, hex-editing binaries, rebuilding images for every tweak, and breaking compatibility between mods.

**Lunar-GH + GHMODS** turns *God Hand* (`SLUS-21503`) on PCSX2 into a modern, stackable modding platform:

- **Your Original ISO Is Never Touched** — Automatically extracts only the files needed into a local cache and boots PCSX2 via `-fastboot -elf` + a DJB2 HostFS manifest fast-filter (`0x02012000`) so unmodified vanilla files load in **0 ms**.
- **Stackable, Creative Lua 5.4 Mods (`GHMODS.*`)** — Every mod runs in an isolated sandbox with persistent `config.json`, reactive `Rule`s, `Timer`s, cross-mod `Event` bus, timed `Status` effects, custom `AI` factions & duels, composable `calculate(self, ctx)` perks, custom techniques/roulettes, and **10,553 mapped `SLUS-21503` symbols**.
- **True In-Game PS2 GS UI & 3D Bars** — Draw native 2D HUD overlays (`Draw_Poly_sc` & `cMessDrawFont`) and 3D world-attached enemy/ally health & faction bars (`cIDBase_trans`) directly inside PCSX2's framebuffer.
- **Custom Enemy AI Factions & Free-For-All** — Turn any enemy into a player-allied fighter (`"player"`), pit everyone against everyone (`"ffa"` via Clover's native Group 3 collision bucket), force 1v1 enemy duels (`set_target`), or tune per-enemy behaviors (`passive`, `aggressive`, `no_grab`).
- **Live Hot-Reload** — Edit `main.lua` or toggle Powerups in the desktop launcher without restarting PCSX2.
- **Byte-Identical `.DAT/.BIN` Codec** — Built-in Clover archive unpacker/repacker verified round-trip (`lunar-gh verify-dat`).

---

## Create a Mod in 15 Lines of Lua

Drop a `mod.json` and `main.lua` into `mods/my_mod/` — no Rust, no C++, no ISO tools required:

```lua
-- mods/clutch_dizzy/main.lua
-- Whenever Gene drops below 50 HP, stun every hostile enemy in the room!

GHMODS.Rule {
    key = "clutch_dizzy_trigger",
    cooldown = 10.0,
    when = function(ctx)
        return ctx.player.hp > 0 and ctx.player.hp < 50
    end,
    action = function()
        local stunned = GHMODS.Enemy.dizzy_all(100, { exclude_faction = "player" })
        if stunned > 0 then
            GHMODS.Log.info("Clutch Dizzy triggered on " .. stunned .. " enemies!")
        end
    end,
}
```

Want custom DoTs, timed buffs, enemy civil wars, custom HUD counters, or calling native PS2 functions by symbol name? Check [`docs/MODDING_GUIDE.md`](docs/MODDING_GUIDE.md) and load [`sdk/ghmods_api.lua`](sdk/ghmods_api.lua) into VS Code (`Lua.workspace.library`) for full autocomplete across the entire API.

---

## Quick Start (Players)

### Prerequisites
- **PCSX2 Nightly** (Windows x64 or Linux / Steam Deck)
- Your own legally obtained **God Hand (USA / NTSC-U `SLUS-21503`)** ISO

### PCSX2 One-Time Settings
Enable these three options in PCSX2 (`Settings > Advanced` or `PCSX2.ini`):
- **PINE IPC** (`PINE = true`, `PINESlot = 28011`)
- **HostFS** (`HostFs = true`)
- **Extended EE RAM — 128 MB** (`ExtraMemory = true`)

### Launch
1. Download `lunar-gh.exe` from [Releases](../../releases) (or build from source below).
2. Open **Lunar-GH**, set your **PCSX2** and **God Hand ISO** paths in the **Paths** tab.
3. Enable mods in **Mods** (includes the showcase mod **`lunar_vanguard`** — press `D-Pad Left` to recruit an Ally, `D-Pad Right` for Free-For-All!).
4. Click **LAUNCH GAME**.

---

## Architecture Overview

```text
┌──────────────────────────────┐        PINE IPC (127.0.0.1:28011)        ┌───────────────────────────────┐
│   Lunar-GH Desktop + CLI     │ ◄──────────────────────────────────────► │    PCSX2 (128 MB EE RAM)      │
│  • Mod Manager & Hot-Reload  │   Batched RAM R/W · Snapshots · GS UI    │  • Patched SLUS_215.03 Boot   │
│  • Sandboxed Lua 5.4 Runtime │                                          │  • ghmods_core.bin @ 0x0200.. │
│  • Clover .DAT/.BIN Codec    │   HostFS (host0:mods_merged/)            │  • DJB2 Manifest @ 0x02012000 │
│  • 10,553 SLUS-21503 Symbols │ ───────────────────────────────────────► │  • MIPS RPC Mailbox @ 0x02018 │
└──────────────────────────────┘                                          └───────────────────────────────┘
```

---

## Documentation

| Guide | What's Inside |
|---|---|
| [`docs/API_REFERENCE.md`](docs/API_REFERENCE.md) | **Complete API Reference** — all 24 `GHMODS.*` namespaces, 206 functions, schemas & recipes |
| [`docs/MODDING_GUIDE.md`](docs/MODDING_GUIDE.md) | Modder walkthrough: `mod.json`, `patches.toml`, Rules, Perks, Hot-Reload |
| [`docs/API_COMBAT_ALLY.md`](docs/API_COMBAT_ALLY.md) | Combat modifiers, `GHMODS.AI` factions/duels/behaviors, `Enemy`, `Player`, `Camera` |
| [`docs/API_UI.md`](docs/API_UI.md) | Native PS2 GS 2D HUD primitives & 3D world-attached enemy bars |
| [`docs/API_MEMORY_PATCHES.md`](docs/API_MEMORY_PATCHES.md) | `patches.toml` (`[[mips_patch]]`), `GHMODS.Mem`, `Sym`, and MIPS RPC (`GHMODS.Fn`) |
| [`docs/TROUBLESHOOTING.md`](docs/TROUBLESHOOTING.md) | Common PCSX2, PINE, HostFS, and renderer fixes |
| [`sdk/ghmods_api.lua`](sdk/ghmods_api.lua) | LuaLS type annotations for VS Code autocomplete |

---

## Build from Source

Requires Rust (`stable` toolchain):

```sh
git clone https://github.com/minhate/Lunar-GH.git
cd Lunar-GH/lunar-gh
cargo test
cargo build --release
```

The release binary is output to `lunar-gh/target/release/lunar-gh.exe` (or `lunar-gh` on Linux).

---

## Contributing

Modders, reverse engineers, Rust developers, and *God Hand* enthusiasts are all welcome!
See [`CONTRIBUTING.md`](CONTRIBUTING.md) for guidelines on submitting mods, core PRs, documentation improvements, and symbol discoveries.

If Lunar-GH helped you build or play a cool *God Hand* mod, consider giving the repo a **Star** so other *God Hand* fans can find it!

---

## Legal Disclaimer

This repository contains **no copyrighted game binaries, ISOs, textures, audio, models, or Clover Studio / Capcom assets**. You must supply your own legally owned copy of *God Hand* (`SLUS-21503`).

Released under the [MIT License](LICENSE).
