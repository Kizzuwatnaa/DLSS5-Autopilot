//! dlss5-ui: the window's view layer in egui - the port of core/ui's theme,
//! kit, motion, art, imaging, win and shell (and core/icon_png's pictures),
//! the pages (libpage, gamepage, setpanel, dlsspage, vidpage, remixpage,
//! vrpage), tray, compareui and reportui, and the runtime that joins them to
//! the controllers (rt). See HANDOFF.md.
// PyErr is the controllers' error everywhere (as in every ported crate)
#![allow(clippy::result_large_err)]

pub mod app;
pub mod art;
pub mod compareui;
pub mod dialogs;
pub mod dlsspage;
pub mod drive;
pub mod fake;
pub mod fonts;
pub mod gamepage;
pub mod imaging;
pub mod kit;
pub mod libpage;
pub mod motion;
pub mod palette;
pub mod remixpage;
pub mod reportui;
pub mod rt;
pub mod setpanel;
pub mod shell;
pub mod theme;
pub mod tray;
pub mod vidpage;
pub mod visual;
pub mod vrpage;
pub mod deckpage;
pub mod capturespage;
pub mod win;
pub mod winapp;

pub use eframe::egui;

/// A line in the tool's log from the window layer (log.write).
pub fn rt_log(text: &str) {
    dlss5_core::log::write(text, "");
}
