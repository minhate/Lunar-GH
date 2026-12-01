use lunar_gh::gui::run_native_gui;
use lunar_gh::iso_mini::write_boot_iso_mini;
use lunar_gh::lua_api::{generate_sdk_symbols, LuaRuntime};
use lunar_gh::mods::{compile_mods, discover_mods, read_vanilla_or_extract, resolve_load_order};
use lunar_gh::poc_core::{build_ghmods_core_bin, patch_boot_elf_for_hostfs};
use lunar_gh::DatArchive;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn default_root() -> PathBuf {
    if let Ok(cwd) = env::current_dir() {
        if cwd.join("specs").exists() && cwd.join("mods").exists() {
            return cwd;
        }
        if let Some(p) = cwd.parent() {
            if p.join("specs").exists() && p.join("mods").exists() {
                return p.to_path_buf();
            }
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

fn flag_val(args: &[String], flag: &str) -> Option<PathBuf> {
    args.windows(2).find(|w| w[0] == flag).map(|w| PathBuf::from(&w[1]))
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let root = flag_val(&args, "--root").unwrap_or_else(default_root);
    let mods_dir = flag_val(&args, "--mods").unwrap_or_else(|| root.join("mods"));
    let vc = flag_val(&args, "--vanilla").unwrap_or_else(|| root.join("iso_work").join("vanilla_cache"));
    let specs = flag_val(&args, "--specs").unwrap_or_else(|| root.join("specs"));
    let out = flag_val(&args, "--out").unwrap_or_else(|| root.join("iso_work").join("poc_hostfs"));
    let textures = flag_val(&args, "--textures");

    match args.get(1).map(String::as_str) {
        Some("list-mods") => {
            let mods = discover_mods(&mods_dir).and_then(resolve_load_order).unwrap_or_else(|e| {
                eprintln!("ERROR: {}", e);
                std::process::exit(1);
            });
            println!("Resolved {} enabled mod(s) (in load order):", mods.len());
            for (i, m) in mods.iter().enumerate() {
                println!(
                    "  {}. {} v{} [id={}, prefix={}, prio={}] by {}",
                    i + 1, m.name, m.version, m.id, m.prefix, m.priority, m.author
                );
            }
        }
        Some("build") => {
            let iso = flag_val(&args, "--iso")
                .or_else(|| {
                    let p = root.join("iso_work").join("God Hand (USA).iso");
                    if p.exists() { Some(p) } else { None }
                });
            let rep = compile_mods(&mods_dir, &vc, &specs, &out, textures.as_deref(), iso.as_deref()).unwrap_or_else(|e| {
                eprintln!("BUILD FAILED: {}", e);
                std::process::exit(1);
            });
            println!(
                "BUILD_OK: mods={:?} files={:?} tech_patches={} roulette_patches={} custom_techs={:?}",
                rep.mods_loaded, rep.merged_files, rep.technique_patches, rep.roulette_patches, rep.custom_techniques
            );
        }
        Some("launch") => {
            let pcsx2 = flag_val(&args, "--pcsx2")
                .or_else(|| env::var_os("PCSX2_PATH").map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "pcsx2-qt.exe" } else { "pcsx2-qt" }));
            let iso = flag_val(&args, "--iso")
                .unwrap_or_else(|| root.join("iso_work").join("God Hand (USA).iso"));
            let rep = compile_mods(&mods_dir, &vc, &specs, &out, textures.as_deref(), Some(&iso)).unwrap_or_else(|e| {
                eprintln!("BUILD FAILED: {}", e);
                std::process::exit(1);
            });
            println!("Built {} mod(s), launching PCSX2 + Lua runtime...", rep.mods_loaded.len());
            let elf = out.join("SLUS_215.03");
            let mut child = Command::new(&pcsx2)
                .arg("-fastboot")
                .arg("-elf")
                .arg(&elf)
                .arg("--")
                .arg(&iso)
                .spawn()
                .unwrap_or_else(|e| {
                    eprintln!("Failed to launch {}: {}", pcsx2.display(), e);
                    std::process::exit(1);
                });
            let mut rt = LuaRuntime::new(&mods_dir, &specs, &out).ok();
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        if !status.success() {
                            std::process::exit(status.code().unwrap_or(1));
                        }
                        break;
                    }
                    Ok(None) => {
                        let connected = rt.as_mut().map(|r| r.step_frame().connected).unwrap_or(false);
                        std::thread::sleep(Duration::from_millis(if connected { 8 } else { 250 }));
                    }
                    Err(e) => {
                        eprintln!("Wait PCSX2 failed: {}", e);
                        std::process::exit(1);
                    }
                }
            }
        }
        None | Some("gui") => {
            if let Err(e) = run_native_gui(root) {
                eprintln!("GUI ERROR: {}", e);
                std::process::exit(1);
            }
        }
        Some("build-poc") => {
            let iso = flag_val(&args, "--iso")
                .or_else(|| {
                    let p = root.join("iso_work").join("God Hand (USA).iso");
                    if p.exists() { Some(p) } else { None }
                });
            let res = (|| -> Result<(usize, usize), String> {
                fs::create_dir_all(out.join("mods_merged")).map_err(|e| e.to_string())?;
                let sys_cnf = read_vanilla_or_extract(&vc, iso.as_deref(), "SYSTEM.CNF")?;
                let mut elf = read_vanilla_or_extract(&vc, iso.as_deref(), "SLUS_215.03")?;
                patch_boot_elf_for_hostfs(&mut elf)?;
                let core_bin = build_ghmods_core_bin();
                fs::write(out.join("SLUS_215.03"), &elf).map_err(|e| e.to_string())?;
                fs::write(out.join("ghmods_core.bin"), &core_bin).map_err(|e| e.to_string())?;
                let iso_sz = write_boot_iso_mini(&out.join("boot_hostfs.iso"), &sys_cnf, &elf)
                    .map_err(|e| e.to_string())?;
                Ok((core_bin.len(), iso_sz))
            })();
            match res {
                Ok((core_len, iso_sz)) => println!(
                    "POC_READY: dir={} ghmods_core={}B boot_iso={}B",
                    out.display(),
                    core_len,
                    iso_sz
                ),
                Err(e) => {
                    eprintln!("BUILD-POC FAILED: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some("verify-dat") => {
            let Some(p) = args.get(2) else {
                eprintln!("Usage: lunar-gh verify-dat <file.dat>");
                std::process::exit(2);
            };
            let orig = fs::read(Path::new(p)).unwrap_or_else(|e| {
                eprintln!("read {}: {}", p, e);
                std::process::exit(1);
            });
            let parsed = DatArchive::unpack(&orig).unwrap_or_else(|e| {
                eprintln!("unpack {}: {}", p, e);
                std::process::exit(1);
            });
            let repacked = parsed.repack();
            if orig != repacked {
                eprintln!("VERIFY FAILED: byte mismatch on {}", p);
                std::process::exit(1);
            }
            println!("OK: {} entries, align={}, {} bytes", parsed.entries.len(), parsed.align, orig.len());
        }
        Some("gen-sdk") => {
            let sdk_dir = root.join("sdk");
            let count = generate_sdk_symbols(&specs, &sdk_dir).unwrap_or_else(|e| {
                eprintln!("GEN-SDK ERROR: {}", e);
                std::process::exit(1);
            });
            println!("SDK_OK: generated {} symbol definitions in {}", count, sdk_dir.display());
        }
        Some("run-lua") => {
            let mut rt = LuaRuntime::new(&mods_dir, &specs, &out).unwrap_or_else(|e| {
                eprintln!("LUA INIT ERROR: {}", e);
                std::process::exit(1);
            });
            println!("LuaRuntime initialized. Polling PCSX2 PINE 127.0.0.1:28011 (Ctrl+C to stop)...");
            loop {
                let snap = rt.step_frame();
                if snap.connected {
                    std::thread::sleep(std::time::Duration::from_millis(16));
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
        }
        _ => {
            eprintln!("Usage: lunar-gh <gui | list-mods | build | launch | gen-sdk | run-lua | build-poc | verify-dat <path>> [flags]");
            std::process::exit(2);
        }
    }
}
