//! core/games.py and core/emulators.py, ported as one crate (they import
//! each other): finding every installed game and emulator, picking its
//! executable and reading its architecture and graphics API.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

pub mod emulators;
pub mod games;
pub mod hooks;
pub mod testkit;

pub use games::{Game, Name};
