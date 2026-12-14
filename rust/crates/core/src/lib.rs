//! DLSS 5 Autopilot, the Rust port. Modules arrive one at a time from the
//! bottom of core/'s import graph up; each one answers exactly what its
//! Python twin answers, which _tools/rust_diff.py checks on real folders.

#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

pub mod fixes;
pub mod log;
pub mod pe;
pub mod probe;
pub mod py;
pub mod testkit;
pub mod winreg;
