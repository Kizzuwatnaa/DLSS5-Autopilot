//! core/drivernote.py: what a driver update did to the routes already
//! installed. A new NVIDIA driver is the one change on the PC that moves
//! every installed game at once: 616.64 ran the feeder in 4 of 18 shared
//! results, against 103 of 197 across every driver, and the person who
//! updated found out from a game that stopped drawing. On the first start
//! after the version changes, each installed game's route is looked up in
//! the shared results for the new driver, and only a clear finding
//! (community::driver_bad) is said.
#![allow(clippy::result_large_err)]

use dlss5_core::py::err::PyResult;
use dlss5_core::py::json::J;
use dlss5_core::py::path as pp;
use dlss5_dlss::community::{self as c, Game as CGame};
use dlss5_dlss::pyops::{get, or_empty};
use dlss5_games::{Game, Name};
use dlss5_gpu::driver_at_least;
use dlss5_net::sources::{DRIVER_FAULT_MIN, DRIVER_FAULT_RENODX_PIN};

/// The driver seen at the last start, as gpu.driver_version() gave it.
pub const PREF_KEY: &str = "last_driver";

/// One installed game, as installed() builds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub name: String,
    pub exe: String,
    pub route: String,
    pub klass: String,
    /// the renodx-dlss5 build recorded in the install, or ""
    pub renodx: String,
    /// the routes the game is offered; None when not worked out
    pub offer: Option<Vec<String>>,
}

fn at_least(want: &str, have: &str) -> bool {
    driver_at_least(want, Some(have)) == Some(true)
}

/// The lines to show once after the driver went from `old` to `new`.
/// [] when nothing changed or nothing is known about the new driver.
pub fn driver_change_notes(old: &str, new: &str, installs: &[Record], data: &J) -> PyResult<Vec<String>> {
    if old.is_empty() || new.is_empty() || old == new {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let (pin, low) = (DRIVER_FAULT_RENODX_PIN, DRIVER_FAULT_MIN);
    if at_least(low, new) {
        // The installer pins the add-on only at install time: a folder set
        // up on an older driver still carries the build that faults here.
        let stale: Vec<&str> =
            installs.iter().filter(|r| !r.renodx.is_empty() && r.renodx != pin).map(|r| r.name.as_str()).collect();
        let head = format!(
            "Driver {new} is one of the {low}+ drivers, where renodx-dlss5 builds after {pin} fault inside the driver on every evaluate"
        );
        if !stale.is_empty() {
            out.push(format!(
                "{head}. Installed with another build: {}. With 'dlss5 add-on' on auto, install again puts {pin} in.",
                stale.join(", ")
            ));
        } else if !at_least(low, old) {
            out.push(format!("{head}: installs from now on take {pin}."));
        }
    }
    let t = c::totals(data)?;
    let every = or_empty(get(or_empty(Some(&t)), "routes")?).clone();
    let on_new = c::table(data, "by_driver", new)?;
    for r in installs {
        let route = r.route.as_str();
        if c::driver_bad(data, new, route)?.is_empty() {
            continue;
        }
        let (w, n) = c::rate(get(&on_new, route)?)?;
        let (w2, n2) = c::rate(get(&every, route)?)?;
        let mut line = format!(
            "{}: the {} route worked in {w} of {n} shared results on {new}, against {w2} of {n2} on every driver.",
            r.name,
            c::route_name(route)
        );
        if let Some(offer) = r.offer.as_ref().filter(|o| !o.is_empty()) {
            let game = CGame { exe: (!r.exe.is_empty()).then(|| r.exe.clone()), ..Default::default() };
            let ranked = c::rank_routes(data, &game, Some(offer), &r.klass, new)?;
            // Only a route with results behind it: an untried one is never
            // put forward on the tool's say-so.
            if let Some((top, why)) = ranked.first() {
                if !top.is_empty() && top != route && !why.is_empty() {
                    line.push_str(&format!(
                        " The {} route ranks first for this game on this driver ({why}): pick it in the route dropdown and install again.",
                        c::route_name(top)
                    ));
                }
            }
        }
        out.push(line);
    }
    Ok(out)
}

fn offer_of(root: &str, game: Option<&Game>, api: &str, bits: Option<i64>) -> Option<Vec<String>> {
    let folder = game.map(|g| g.folder.clone()).unwrap_or_else(|| root.to_string());
    dlss5_dlss::detect(root, &folder, Some(api), bits, None, None, None, dlss5_dlss::Exe::None).ok().map(|s| s.options)
}

fn str_of<'a>(rec: &'a J, k: &str) -> &'a str {
    get(rec, k).ok().flatten().and_then(J::as_str).unwrap_or("")
}

/// One record per folder the tool has set up, from its install record.
/// `games` gives the names people know; a folder no game points at is
/// named by its executable. The offered routes are worked out (a folder
/// walk) only for a route the shared results speak against on `driver`.
pub fn installed(games: &[Game], data: Option<&J>, driver: &str) -> PyResult<Vec<Record>> {
    let mut by_dir: Vec<(String, &Game)> = Vec::new();
    for g in games {
        let k = pp::key(&g.install_dir());
        if !by_dir.iter().any(|(d, _)| *d == k) {
            by_dir.push((k, g));
        }
    }
    let mut out = Vec::new();
    for folder in dlss5_prefs::installs().unwrap_or_default() {
        let root = pp::pathlib_str(&folder);
        let (Ok(Some(rec)), Ok(route)) =
            (dlss5_installer::previous_manifest(&root), dlss5_installer::previous_route(&root))
        else {
            continue;
        };
        if !matches!(rec, J::Dict(_)) {
            continue;
        }
        let route = match route {
            Some(J::Str(s)) if !s.is_empty() => s,
            _ => continue,
        };
        let key = pp::key(&root);
        let g = by_dir.iter().find(|(d, _)| *d == key).map(|(_, g)| *g);
        let exe = str_of(&rec, "exe").to_string();
        let name = match g.map(|g| &g.name) {
            Some(Name::J(J::Str(s))) if !s.is_empty() => s.clone(),
            _ if !exe.is_empty() => pp::stem_of(&pp::name(&pp::pathlib_str(&exe))),
            _ => pp::name(&root),
        };
        let api = str_of(&rec, "api").to_string();
        let bits = match get(&rec, "bitness").ok().flatten() {
            Some(J::Int(i)) => i.to_i64().filter(|v| v.unsigned_abs() < 1 << 31),
            _ => None,
        };
        let up = str_of(&rec, "upscaler");
        let native = get(&rec, "native_dlss").ok().flatten().is_some_and(J::truthy);
        let renodx = match get(&rec, "components").ok().flatten() {
            Some(comps @ J::Dict(_)) => str_of(comps, "renodx").to_string(),
            _ => String::new(),
        };
        let bad = match data {
            Some(d) if d.truthy() => !c::driver_bad(d, driver, &route)?.is_empty(),
            _ => false,
        };
        let offer = if bad { offer_of(&root, g, &api, bits) } else { None };
        out.push(Record {
            name,
            exe,
            klass: c::game_class(Some(&api), native, up),
            route,
            renodx,
            offer,
        });
    }
    Ok(out)
}

/// driver_change_notes for this start, and the driver remembered. The
/// first start ever only records the driver. A start that fails to read
/// the records says nothing and records nothing, so the next one tries
/// again. `data` None reads the cached shared list; `driver` None asks the
/// driver itself.
pub fn check_driver_change(games: &[Game], data: Option<J>, driver: Option<&str>) -> Vec<String> {
    let new = match driver {
        Some(d) => d.to_string(),
        None => dlss5_gpu::driver_version().unwrap_or_default(),
    };
    let old = match dlss5_prefs::get(PREF_KEY, J::Null) {
        Ok(J::Str(s)) => s,
        _ => String::new(),
    };
    if new.is_empty() || new == old {
        return Vec::new();
    }
    let data = match data {
        Some(d) => d,
        None => c::cached(&dlss5_net::net::Net::system()).unwrap_or(J::Dict(Default::default())),
    };
    if !old.is_empty() && !data.truthy() {
        // no shared results to read yet: recording the driver now would
        // lose this change's note for good; the next start tries again
        return Vec::new();
    }
    let notes = if old.is_empty() {
        Vec::new()
    } else {
        match installed(games, Some(&data), &new).and_then(|r| driver_change_notes(&old, &new, &r, &data)) {
            Ok(n) => n,
            Err(_) => return Vec::new(),
        }
    };
    let _ = dlss5_prefs::set_(PREF_KEY, J::s(&new));
    notes
}
