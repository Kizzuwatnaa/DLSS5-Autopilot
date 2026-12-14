//! dlss5-autopilot-linux: the command line. See crates/linux/README.md.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use dlss5_linux::detect;
use dlss5_linux::download::{cache_dir, Dl};
use dlss5_linux::hw::Hw;
use dlss5_linux::install::{self, Route, Target};
use dlss5_linux::scan::{self, Found, Home, Store};
use dlss5_linux::{deck, deck_fg, deck_install, launch, record};

const USAGE: &str = "dlss5-autopilot-linux - DLSS 5 for Proton / Wine games (UNTESTED with this tool)

  scan                          list installed games with their API and bitness
  install <game> [--route renodx|feeder] [--exe <path>]
                                <game> is a Steam app id, a name (or part of one),
                                or a game folder; the default route is renodx
  uninstall <game>              take an install out and put the game's files back
  status                        the installs this tool made
  deck check                    Steam Deck: detection and the Vulkan int8 check
  deck install <game> [options] Steam Deck (EXPERIMENTAL): DLSS 5 NR on the Deck's GPU,
                                FSR upscale and frame generation (OptiScaler 0.9.5)
      --scale 20|256x160        NR working size as a share of the 1280x800 screen
                                (default 20 = 256x160); converted to the share of the
                                picture NR receives (the render size before FSR)
      --upscale performance     the FSR mode you pick in the game: quality, balanced,
                                performance (default) or ultra; sets that render size
      --interleave 2            the network on every Nth frame, 1-8 (default 2; 1 = every
                                frame); the frames between reuse its last edit
      --fg on|off               frame generation; default: on only with --base-fps 30 or more
      --base-fps N              the game's fps without frame generation
      --nr on|off               NR (default on); off installs upscale and FG only
      --exe <path>              the game's exe, when the detected one is wrong
  deck uninstall <game>         take the Deck install out and put the game's files back

Deck NR is TheAutomatic's DLSSNR-AMD, branch dlssnr_rdna2_port_evaluation
(https://github.com/TheAutomatic/DLSSNR-AMD, PolyForm Noncommercial).
Upscale and frame generation: OptiScaler (GPL-3.0). Deck results and fps:
https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/1099
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("scan") => cmd_scan(),
        Some("install") => cmd_install(&args[1..]),
        Some("uninstall") => cmd_uninstall(&args[1..]),
        Some("status") => cmd_status(),
        Some("deck") => cmd_deck(&args[1..]),
        _ => {
            print!("{USAGE}");
            return if args.is_empty() || args[0] == "--help" || args[0] == "-h" { ExitCode::SUCCESS } else { ExitCode::from(2) };
        }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_scan() -> Result<(), String> {
    let games = scan::all_games(&Home::from_env());
    if games.is_empty() {
        println!("No Steam, Heroic or Lutris games found.");
        return Ok(());
    }
    for g in &games {
        let d = detect::detect(&g.folder, None);
        let bits = d.bits.map(|b| format!("{b}-bit")).unwrap_or_else(|| "?".into());
        let pfx = if g.prefix.is_some() { "prefix" } else { "no prefix yet" };
        println!("{:<40} {:<7} {:<8} {:<6} {:<13} {}", g.name, g.store.label(), d.api, bits, pfx, g.id);
    }
    Ok(())
}

/// A game by id / name, or a folder given directly.
fn find(what: &str) -> Result<Found, String> {
    let p = Path::new(what);
    if p.is_dir() {
        let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        return Ok(Found { name, id: String::new(), folder: p.to_path_buf(), store: Store::Manual, prefix: None, flatpak: false });
    }
    let games = scan::all_games(&Home::from_env());
    let hits = scan::pick(&games, what);
    match hits.len() {
        0 => Err(format!("No installed game matches '{what}'. Run 'scan' to see the list.")),
        1 => Ok(hits[0].clone()),
        _ => Err(format!(
            "'{what}' matches {} games; use the id:\n{}",
            hits.len(),
            hits.iter().map(|g| format!("  {}  {}", g.id, g.name)).collect::<Vec<_>>().join("\n")
        )),
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn cmd_install(args: &[String]) -> Result<(), String> {
    let what = args.first().filter(|a| !a.starts_with("--")).ok_or("install needs a game")?;
    let route = match flag(args, "--route") {
        Some(r) => Route::parse(&r).ok_or_else(|| format!("unknown route '{r}': renodx or feeder"))?,
        None => Route::Renodx,
    };
    let game = find(what)?;
    let exe = flag(args, "--exe").map(PathBuf::from);
    let det = detect::detect(&game.folder, exe.as_deref());
    let hw = Hw::read(Path::new("/"));
    let t = Target { game, det };
    println!("{}  ({}, {}-bit, {})", t.game.name, t.det.api, t.det.bits.unwrap_or(0), route.name());
    println!("{}", install::UNTESTED);
    if let Some(r) = install::refusal(&t, route, &hw) {
        return Err(r);
    }
    let home = Home::from_env();
    let dl = Dl::new(cache_dir(&home.home))?;
    let done = install::install(&t, route, &hw, &dl, &mut |l| println!("{l}"))?;
    let _ = record::index_set(
        &home.data,
        &done.root,
        Some(record::Entry { name: t.game.name.clone(), id: t.game.id.clone(), store: t.game.store.label().into(), root: done.root.clone() }),
    );
    println!();
    for l in &done.lines {
        println!("{l}");
    }
    println!();
    println!("Two steps left, both yours:");
    match t.game.prefix.as_deref().and_then(launch::native_d3dcompiler) {
        Some(true) => println!("1. d3dcompiler_47: the prefix already has the native one."),
        _ => println!("1. Put the native d3dcompiler_47 into the game's prefix (ReShade needs it):\n     {}", launch::d3dcompiler_step(&t.game)),
    }
    if t.game.store == Store::Steam && t.game.prefix.is_none() {
        println!("   (no Proton prefix yet: start the game once with Proton first)");
    }
    println!("2. {}", launch::instructions(&t.game).join("\n"));
    Ok(())
}

fn cmd_uninstall(args: &[String]) -> Result<(), String> {
    uninstall_at(args, "Remove the launch options / environment variables you added for it, too.")
}

fn uninstall_at(args: &[String], after: &str) -> Result<(), String> {
    let what = args.first().ok_or("uninstall needs a game")?;
    let data = Home::from_env().data;
    let idx = record::index_read(&data);
    let root = if Path::new(what).join(record::MANIFEST).is_file() {
        PathBuf::from(what)
    } else if let Some(e) = idx.iter().find(|e| e.id == *what || e.name.eq_ignore_ascii_case(what)) {
        e.root.clone()
    } else {
        let g = find(what)?;
        let d = detect::detect(&g.folder, None);
        d.exe.and_then(|e| e.parent().map(Path::to_path_buf)).ok_or("no exe found for that game")?
    };
    for l in record::uninstall(&root)? {
        println!("{l}");
    }
    let _ = record::index_set(&data, &root, None);
    println!("{after}");
    Ok(())
}

fn cmd_status() -> Result<(), String> {
    let idx = record::index_read(&Home::from_env().data);
    if idx.is_empty() {
        println!("No installs made by this tool.");
    }
    for e in idx {
        match record::load(&e.root) {
            Some((_, v)) => {
                let g = |k: &str| v.get(k).map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default();
                println!("{}  [{}]  route {}  complete {}  ({})", e.name, e.store, g("path"), g("complete"), e.root.display());
                if let Some(c) = v.get("components").and_then(|c| c.as_object()) {
                    let parts: Vec<String> = c.iter().map(|(k, x)| format!("{k} {}", x.as_str().unwrap_or(&x.to_string()))).collect();
                    println!("    {}", parts.join(", "));
                }
                println!("    untested with this tool");
            }
            None => println!("{}  ({}): the record is gone - removed by hand?", e.name, e.root.display()),
        }
    }
    let hw = Hw::read(Path::new("/"));
    let (card, _) = hw.card();
    println!("card: {}  driver: {}", card.unwrap_or_else(|| "no NVIDIA card".into()), hw.driver.unwrap_or_else(|| "?".into()));
    Ok(())
}

fn cmd_deck(args: &[String]) -> Result<(), String> {
    let hw = Hw::read(Path::new("/"));
    match args.first().map(String::as_str) {
        Some("check") | None => {
            for l in deck::report(&deck::check(&hw, deck::run_vulkaninfo())) {
                println!("{l}");
            }
            Ok(())
        }
        Some("install") => cmd_deck_install(&hw, &args[1..]),
        Some("uninstall") => uninstall_at(&args[1..], deck_install::UNINSTALL_AFTER),
        Some(o) => Err(format!("unknown deck command '{o}': check, install or uninstall")),
    }
}

fn cmd_deck_install(hw: &Hw, args: &[String]) -> Result<(), String> {
    let o = deck_install::parse_opts(args)?;
    println!("{}", deck_install::EXPERIMENTAL);
    println!();
    let game = find(&o.game)?;
    let det = detect::detect(&game.folder, o.exe.as_deref());
    let vk = deck::run_vulkaninfo().ok();
    let is_deck = hw.is_deck() || deck::vulkan_is_deck(vk.as_deref().and_then(deck::device_name).as_deref());
    let home = Home::from_env();
    let libs: Vec<PathBuf> = scan::steam_roots(&home).iter().flat_map(|(r, _)| scan::steam_libraries(r)).collect();
    let lsfg = deck_fg::detect_lsfg(&home, Path::new("/"), &libs);
    let fgmod = deck_fg::fgmod(&home);
    let cache = cache_dir(&home.home);
    let env = deck_install::Env {
        deck: is_deck,
        unpacker: deck_install::find_unpacker(),
        nr_packaged: deck_install::NR_RUNTIME.is_some(),
        model_ready: deck_install::model_cached(&cache)
            || (deck_install::on_path("python3").is_some() && deck_install::on_path("bash").is_some()),
    };
    let t = Target { game, det };
    println!("{}  ({}, {}-bit, route deck)", t.game.name, t.det.api, t.det.bits.unwrap_or(0));
    let p = deck_install::plan(&t, &env, &o, &lsfg, fgmod.as_deref())?;
    for l in &p.lines {
        println!("{l}");
    }
    let unpacker = env.unpacker.clone().ok_or("no unpacker")?;
    let dl = Dl::new(cache)?;
    let done = deck_install::install(
        &p,
        &t.game,
        &lsfg,
        &mut |log| deck_install::fetch_all(&dl, &unpacker, p.opts.nr, log),
        &mut |l| println!("{l}"),
    )?;
    let _ = record::index_set(
        &home.data,
        &done.root,
        Some(record::Entry { name: t.game.name.clone(), id: t.game.id.clone(), store: t.game.store.label().into(), root: done.root.clone() }),
    );
    println!();
    for l in &done.lines {
        println!("{l}");
    }
    println!("OptiScaler works in games that offer DLSS, FSR 2/3 or XeSS: pick that upscaler in the game's menu. Insert opens its overlay.");
    println!("{}", deck_install::d3dcompiler_hint(&t.game));
    println!();
    println!("{}", deck_install::CREDIT);
    println!("{}", deck_install::EXPERIMENTAL);
    Ok(())
}
