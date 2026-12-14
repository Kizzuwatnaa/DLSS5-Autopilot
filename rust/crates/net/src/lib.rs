//! core/net.py and core/sources.py, ported as one crate (they import each
//! other). `net::Net` holds what the two modules keep in globals - the
//! cache folders, the fetcher, last_fallback and the catalog caches - and
//! every function of both modules is a method on it or a free function.
//!
//! The Python behaviours the port leans on (exceptions as values,
//! json.loads with CPython's error text, Python semantics on decoded JSON,
//! pathlib/ntpath, zipfile) are dlss5_core::py's.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

pub mod fetch;
pub mod net;
pub mod sources;
pub mod testkit;

pub use net::Net;
pub use dlss5_core::py::err::{PyErr, PyResult};
