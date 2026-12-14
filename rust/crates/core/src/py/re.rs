//! Python's `re` on the regex crate: search, finditer and sub the way re
//! answers them, with \d, \s, \S and \w by Python's classes, a trailing \b
//! by Python's word class, and re.I by Python's case table (ci()).
//!
//! The regex crate has no look-around, so the two constructs it cannot
//! spell are a `Tail` checked after the match.

use regex::Regex;

use super::chars::{decimal_class, isword, SPACE_CLASS, WORD_CLASS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    None,
    /// a trailing \b, checked with Python's word class
    WordEnd,
    /// an optional `(?:[^\n]*\b<lead>([^\n]+))?` at the end: the LAST
    /// `lead` on the rest of the line that starts at a word boundary and
    /// has something after it; its rest of line is one more group
    OptRestOfLine(&'static str),
}

/// A Python `re` pattern, answered the way re answers it.
pub struct Pat {
    /// the pattern as the Python spells it
    pub py: &'static str,
    re: Regex,
    tail: Tail,
}

/// A match: byte offsets into the text, and each group's span (None for
/// a group that did not take part).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct M {
    pub start: usize,
    pub end: usize,
    pub groups: Vec<Option<(usize, usize)>>,
}

impl M {
    /// m.group(i) (0 is the whole match)
    pub fn group<'a>(&self, hay: &'a str, i: usize) -> Option<&'a str> {
        if i == 0 {
            return Some(&hay[self.start..self.end]);
        }
        self.groups.get(i - 1).copied().flatten().map(|(a, b)| &hay[a..b])
    }
}

/// Python's \d, \s, \S and \w inside a Rust pattern.
pub fn py_classes(p: &str) -> String {
    let d = decimal_class();
    p.replace(r"[\d.,]", &format!("[{d}.,]"))
        .replace(r"[\d.]", &format!("[{d}.]"))
        .replace(r"[\d:.]", &format!("[{d}:.]"))
        .replace(r"\d", &format!("[{d}]"))
        .replace(r"\S", &format!("[^{SPACE_CLASS}]"))
        .replace(r"\s", &format!("[{SPACE_CLASS}]"))
        .replace(r"\w", &format!("[{WORD_CLASS}]"))
}

/// A literal under re.I, letter by letter from Python's case table: "i"
/// also takes U+0130 and U+0131, "k" U+212A, "s" U+017F. Rust's (?i)
/// would fold the \w class beside it as well, which re.I does not.
pub fn ci(lit: &str) -> String {
    lit.chars()
        .map(|c| match c {
            'i' => r"[iI\x{130}\x{131}]".to_string(),
            'k' => r"[kK\x{212A}]".to_string(),
            's' => r"[sS\x{17F}]".to_string(),
            c if c.is_ascii_lowercase() => format!("[{c}{}]", c.to_ascii_uppercase()),
            c => regex::escape(&c.to_string()),
        })
        .collect()
}

impl Pat {
    /// `py` is the Python pattern, `rust` what the regex crate runs (the
    /// same text where it can be), `tail` the part checked by hand.
    pub fn new(py: &'static str, rust: &str, tail: Tail) -> Pat {
        Pat { py, re: Regex::new(&py_classes(rust)).expect("pattern"), tail }
    }

    fn at(&self, hay: &str, mut from: usize) -> Option<M> {
        while from <= hay.len() {
            let c = self.re.captures_at(hay, from)?;
            let m0 = c.get(0).unwrap();
            let mut groups: Vec<Option<(usize, usize)>> =
                (1..c.len()).map(|i| c.get(i).map(|g| (g.start(), g.end()))).collect();
            let mut end = m0.end();
            match self.tail {
                Tail::None => {}
                Tail::WordEnd => {
                    let last = hay[..end].chars().next_back();
                    let after = hay[end..].chars().next();
                    if last.is_some_and(isword) == after.is_some_and(isword) {
                        from = m0.start() + hay[m0.start()..].chars().next().map_or(1, char::len_utf8);
                        continue;
                    }
                }
                Tail::OptRestOfLine(lead) => {
                    let line_end = hay[end..].find('\n').map_or(hay.len(), |i| end + i);
                    let line = &hay[end..line_end];
                    let mut hit = None;
                    for (i, _) in line.match_indices(lead) {
                        let p = end + i;
                        let prev = hay[..p].chars().next_back();
                        if !prev.is_some_and(isword) && p + lead.len() < line_end {
                            hit = Some(p);
                        }
                    }
                    groups.push(hit.map(|p| (p + lead.len(), line_end)));
                    if hit.is_some() {
                        end = line_end;
                    }
                }
            }
            return Some(M { start: m0.start(), end, groups });
        }
        None
    }

    /// pattern.search(hay)
    pub fn search(&self, hay: &str) -> Option<M> {
        self.at(hay, 0)
    }

    /// pattern.finditer(hay)
    pub fn finditer(&self, hay: &str) -> Vec<M> {
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(m) = self.at(hay, from) {
            from = if m.end > m.start { m.end } else { m.end + hay[m.end..].chars().next().map_or(1, char::len_utf8) };
            out.push(m);
            if from > hay.len() {
                break;
            }
        }
        out
    }

    /// pattern.sub(rep, hay) with a literal replacement
    pub fn sub(&self, rep: &str, hay: &str) -> String {
        let mut out = String::with_capacity(hay.len());
        let mut last = 0;
        for m in self.finditer(hay) {
            out.push_str(&hay[last..m.start]);
            out.push_str(rep);
            last = m.end;
        }
        out.push_str(&hay[last..]);
        out
    }
}
