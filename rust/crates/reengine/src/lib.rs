//! Capcom's RE Engine: ReShade's add-on support is documented to crash it.
//! Port of core/reengine.py.
//!
//! Not an anti-cheat in the usual sense, but the effect on this tool is the
//! same: the game can go down the instant ReShade (with add-on support,
//! which every route here needs) loads. The fix is REFramework loaded first
//! (refw.py). Detection is by the engine's own marker file rather than a
//! name list, so it covers a title nobody has told us about yet.

use std::path::Path;

pub const MARKER: &str = "re_chunk_000.pak";

pub const WARNING: &str = "This looks like a Capcom RE Engine game ({marker} is in the folder) - \
the engine behind the Resident Evil 2/3/4 remakes, RE7, RE8 (Village) \
and Requiem.\n\n\
ReShade's add-on support, which every route here needs, is documented \
to crash several RE Engine titles the moment it loads - Resident Evil \
Requiem worst of all, since it also carries Denuvo. This is the \
engine's own tamper protection, not a mistake in the setup.\n\n\
This install puts REFramework in first: a separate, actively \
maintained mod that loads before the game's own checks and patches \
around them, after which ReShade survives. It is what players report \
using on Requiem itself. Not guaranteed on every title or every game \
update - REFramework's own build has to catch up first.";

pub fn detected(folder: &Path) -> bool {
    std::fs::metadata(folder.join(MARKER)).map(|m| m.is_file()).unwrap_or(false)
}

pub fn message() -> String {
    WARNING.replace("{marker}", MARKER)
}
