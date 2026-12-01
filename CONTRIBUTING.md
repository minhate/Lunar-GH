# Contributing to Lunar-GH

Thanks for your interest in contributing to **Lunar-GH + GHMODS**! Whether you're building a wild Lua mod, improving documentation, discovering new `SLUS-21503` symbols, or fixing bugs in the Rust/MIPS runtime, contributions are warmly welcome.

## Ways to Contribute

1. **Build & Share Lua Mods** — Create standalone mods inside `mods/<your_mod_id>/` using the `GHMODS.*` API. No Rust compilation required!
2. **Improve Docs & Examples** — Add recipes, troubleshooting tips, or SDK annotations in `docs/` and `sdk/ghmods_api.lua`.
3. **Map Game Data & Symbols** — Contribute verified `SLUS-21503` struct offsets or symbol labels in `specs/`.
4. **Core Runtime & UI Fixes** — Submit focused PRs to `lunar-gh/src/` with tests.

## Hard Rules (Please Read First)

- **Zero Copyrighted Game Assets** — Never commit `.iso`, `.bin`, `.afs`, `.sfd`, `.rel`, extracted Clover `.DAT` archives, textures, audio, or unmodified game binaries.
- **No Secrets or Machine-Specific Paths** — Never commit `.env`, `lunar-gh.json`, personal tokens, or hardcoded local drive paths (personal drive or home directory paths).
- **PCSX2 EE Recompiler Safety** — Never emit mid-frame `FlushCache(2)` (`syscall 0x64`) from extended EE RAM (`0x0200xxxx`). Runtime-toggleable hooks must be installed at boot and read data flags in `SHM_LIVE_FLAGS` (`0x02010434`). Static code patches belong in `[[mips_patch]]` in `patches.toml`.

## Local Development Setup

```sh
cd lunar-gh
cargo test
cargo build --release
```

Copy `.env.example` to `.env` if you use local overrides (it is gitignored automatically).

## Creating a Lua Mod

1. Create a folder `mods/<mod_id>/` with `mod.json` and `main.lua`.
2. Add `sdk/` to VS Code's `Lua.workspace.library` setting for full `GHMODS.*` autocomplete.
3. Follow the patterns in [`mods/lunar_vanguard/main.lua`](mods/lunar_vanguard/main.lua) and [`docs/MODDING_GUIDE.md`](docs/MODDING_GUIDE.md).
4. Test hot-reload live inside PCSX2 before opening a PR.

## Submitting a Pull Request

1. Fork the repository and create a descriptive branch (`feat/my-feature` or `fix/issue-name`).
2. Keep changes focused and minimal — avoid unrelated reformatting.
3. Run `cargo test` in `lunar-gh/` and ensure all tests pass.
4. For MIPS or in-game runtime changes, describe how you verified them live on PCSX2 (`SLUS-21503`).
5. Fill out the PR template and submit!
