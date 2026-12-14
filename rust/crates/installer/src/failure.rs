//! The last install that failed, and the folder it was for (installer.py
//! 975-1022). log.last_error() is the last traceback ANYWHERE in the
//! session - the update check failing offline is one - and a rule that
//! read it as "this install crashed" told somebody with no install at all
//! that their install had crashed.

use std::sync::Mutex;

pub use dlss5_core::py::err::{exc_text, qualname};
use dlss5_core::py::err::PyErr;
use dlss5_core::py::path as pp;

use crate::FAILURE_KEEP;

struct Failure {
    root: String,
    at: f64,
    text: String,
}

static LAST: Mutex<Option<Failure>> = Mutex::new(None);
static CLOCK: Mutex<Option<f64>> = Mutex::new(None);

/// time.time(); the diff pins it.
pub fn set_clock(t: Option<f64>) {
    *CLOCK.lock().unwrap() = t;
}

fn now() -> f64 {
    if let Some(t) = *CLOCK.lock().unwrap() {
        return t;
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// LAST_FAILURE.clear()
pub fn forget_failures() {
    *LAST.lock().unwrap() = None;
}

/// Record that an install into `root` stopped with this error.
pub fn note_failure(root: &str, e: &PyErr) {
    let text = exc_text(e);
    let chars: Vec<char> = text.chars().collect();
    let text: String = chars[chars.len().saturating_sub(4000)..].iter().collect();
    *LAST.lock().unwrap() = Some(Failure { root: pp::pathlib_str(root), at: now(), text });
}

/// Forget this folder's failure - an install into it has just worked.
pub fn clear_failure(root: &str) {
    let mut l = LAST.lock().unwrap();
    let same = l.as_ref().map(|f| pp::eq(&pp::pathlib_str(&f.root), &pp::pathlib_str(root))).unwrap_or(false);
    if same {
        *l = None;
    }
}

/// The traceback of an install into this folder, or "". Scoped to the
/// folder on purpose: the diagnosis only ever asks about THIS install.
pub fn last_failure(root: &str) -> String {
    let l = LAST.lock().unwrap();
    let Some(f) = l.as_ref() else { return String::new() };
    if now() - f.at > FAILURE_KEEP {
        return String::new();
    }
    let same = match (pp::resolve(&f.root), pp::resolve(root)) {
        (Ok(a), Ok(b)) => pp::eq(&a, &b),
        _ => f.root == pp::pathlib_str(root),
    };
    if same {
        f.text.clone()
    } else {
        String::new()
    }
}
