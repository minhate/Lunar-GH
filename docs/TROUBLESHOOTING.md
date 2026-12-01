# Troubleshooting Lunar-GH & GHMODS

## 1. PCSX2 Does Not Connect (PINE IPC)
- Enable PINE in PCSX2 (`Settings > Advanced > Enable PINE`, default slot `28011`).
- Ensure `HostFs = true` and `ExtraMemory = true` (128 MB EE RAM) are enabled.
- Verify no other program is bound to `127.0.0.1:28011`.

## 2. PCSX2 Hangs at `Opening GS...` / Before Game Boots
- If `emulog.txt` stops at `D3D: Found adapter ...` and never boots the game, the GPU renderer or shader cache is stalled (most common on **Direct3D 12** after a driver crash or sudden power loss).
- Switch PCSX2 **Settings > Graphics > Renderer** to **Direct3D 11** or **Vulkan**, or clear PCSX2's `cache/d3d12_*.bin` and `.idx` files, then launch again.

## 3. Black Screen During Startup
- Check that your ISO is **God Hand NTSC-U (`SLUS-21503`)**.
- Ensure `ExtraMemory = true` (128 MB EE RAM) is active — `ghmods_core.bin` loads at `0x02000000`.
- Inspect PCSX2's `emulog.txt` for any `host0:` open errors.

## 4. Mod Syntax or Runtime Errors
- Mod errors are isolated per mod and printed in the Lunar-GH console/logs without crashing PCSX2.
- Fix the Lua file and click **Reload Mods** to hot-reload live.

## 5. Converted Ally Blocks Stage Progression
- A room only clears when all enemies are defeated. If only `"player"`-faction allies remain, call `GHMODS.Ally.restore_all()` (in `lunar_vanguard`, press **D-Pad Left** when only allies remain) to turn them back to `"enemy"` and finish the room.

## 6. Runtime `Mem.patch_u32` on Code Doesn't Take Effect
- PCSX2's EE Recompiler caches translated MIPS blocks, and calling `FlushCache(2)` mid-frame from extended EE RAM (`0x0200xxxx`) crashes PCSX2.
- Use `GHMODS.Mem.patch_u32` for **data/tables/flags**, and put static MIPS instruction patches in `[[mips_patch]]` inside `patches.toml` (applied at boot before JIT compilation).

## 7. Leftover Memory Patches After Editing a Mod
- Reloading a mod automatically calls `unpatch_all()` for patches registered via `GHMODS.Mem.patch_u32`. For boot-time `[[mips_patch]]` edits in `patches.toml`, relaunch the game so `SLUS_215.03` is re-patched cleanly from the untouched cache.
