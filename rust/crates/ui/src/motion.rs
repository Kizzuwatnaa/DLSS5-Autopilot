//! Animation: one job per key, eased, measured against the clock
//! (core/ui/motion.py).
//!
//! The position comes from elapsed time, so a slow frame makes the motion
//! skip ahead rather than run long. Starting an animation under a key that
//! is already moving replaces it - hovering from one cover to the next never
//! leaves two fades fighting over the same item.
//!
//! In an immediate-mode window there is no step callback: whoever draws asks
//! `at(key)` for the eased progress every frame, and `ended()` names the keys
//! that reached 1.0 since the last frame (Python's `done`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::theme::{round_half_even, Rgb};

pub fn ease_out(k: f64) -> f64 {
    1.0 - (1.0 - k).powi(3)
}

/// The colour k of the way from a to b.
pub fn mix(a: Rgb, b: Rgb, k: f64) -> Rgb {
    let k = k.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| round_half_even(x as f64 + (y as f64 - x as f64) * k) as u8;
    Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

/// Dark or light text, whichever reads on this background.
pub fn ink_on(bg: Rgb) -> Rgb {
    let (r, g, b) = (bg.0 as f64, bg.1 as f64, bg.2 as f64);
    if (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0 > 0.5 {
        Rgb::hex(0x111111)
    } else {
        Rgb::hex(0xffffff)
    }
}

struct Job {
    start: Instant,
    ms: f64,
}

#[derive(Default)]
pub struct Motion {
    jobs: HashMap<String, Job>,
    ended: Vec<String>,
    /// The clock, replaceable so a capture can freeze every animation at its end.
    pub frozen: bool,
}

impl Motion {
    pub fn run(&mut self, key: &str, ms: u32) {
        self.ended.retain(|k| k != key);
        if self.frozen {
            self.ended.push(key.to_string());
            return;
        }
        self.jobs.insert(key.to_string(), Job { start: Instant::now(), ms: ms.max(1) as f64 });
    }

    /// The eased progress of `key`, 1.0 once it has ended (until it is
    /// started again), None when it never ran or was stopped.
    pub fn at(&self, key: &str) -> Option<f64> {
        match self.jobs.get(key) {
            Some(j) => {
                let k = (j.start.elapsed().as_secs_f64() * 1000.0 / j.ms).min(1.0);
                Some(ease_out(k))
            }
            None => self.ended.iter().any(|k| k == key).then_some(1.0),
        }
    }

    pub fn stop(&mut self, key: &str) {
        self.jobs.remove(key);
        self.ended.retain(|k| k != key);
    }

    /// Stop every animation except those whose key starts with one of `keep`.
    pub fn stop_all(&mut self, keep: &[&str]) {
        self.jobs.retain(|k, _| keep.iter().any(|p| k.starts_with(p)));
    }

    pub fn busy(&self, key: &str) -> bool {
        self.jobs.contains_key(key)
    }

    pub fn keys(&self) -> Vec<String> {
        self.jobs.keys().cloned().collect()
    }

    /// Once per frame: finished jobs move to `ended`; returns the keys that
    /// ended in this call, and whether anything still moves (the caller asks
    /// for the next frame then).
    pub fn tick(&mut self) -> (Vec<String>, bool) {
        let done: Vec<String> = self
            .jobs
            .iter()
            .filter(|(_, j)| j.start.elapsed().as_secs_f64() * 1000.0 >= j.ms)
            .map(|(k, _)| k.clone())
            .collect();
        for k in &done {
            self.jobs.remove(k);
            if !self.ended.contains(k) {
                self.ended.push(k.clone());
            }
        }
        // the ended list is only a memory of "at 1.0"; keep it short
        if self.ended.len() > 256 {
            let cut = self.ended.len() - 256;
            self.ended.drain(..cut);
        }
        (done, !self.jobs.is_empty())
    }

    /// Forget that `key` ended (so `at` answers None again).
    pub fn forget(&mut self, key: &str) {
        self.ended.retain(|k| k != key);
    }

    /// About one frame at 12 ms, as the Tk after() loop was.
    pub const FRAME: Duration = Duration::from_millis(12);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mix_and_ink_are_pythons() {
        // answers read from core/ui/motion.py
        assert_eq!(mix(Rgb::hex(0x0a0b0d), Rgb::hex(0xe6ac50), 0.10).to_hex(), "#201b14");
        assert_eq!(mix(Rgb::hex(0xe6ac50), Rgb::hex(0xffffff), 0.14).to_hex(), "#eab868");
        assert_eq!(ink_on(Rgb::hex(0xe6ac50)).to_hex(), "#111111");
        assert_eq!(ink_on(Rgb::hex(0xec6f5f)).to_hex(), "#111111");
        assert_eq!(ink_on(Rgb::hex(0x14161a)).to_hex(), "#ffffff");
    }
}
