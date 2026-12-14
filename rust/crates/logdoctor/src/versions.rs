//! Which component versions a log names, and how two of them compare.
//!
//! std only: build.rs includes this file too, to collect the newest version
//! of every component the stored reports carry (the versions the diagnosis
//! has been checked against), so a log from something newer can say so.

/// (component, version) pairs named in a log, in order, duplicates kept.
pub fn extract(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        // ReShade: Registered add-on "DLSS 5 Feed 0.15.1" v0.15.1.0 using ...
        if let Some(i) = line.find("Registered add-on \"") {
            let rest = &line[i + "Registered add-on \"".len()..];
            if let Some(q) = rest.find('"') {
                let name = rest[..q].trim();
                let after = &rest[q + 1..];
                let filever = after.trim_start().strip_prefix('v').and_then(|v| v.split_whitespace().next()).unwrap_or("");
                let (base, ver) = split_name_version(name);
                if !ver.is_empty() {
                    out.push((base, ver));
                } else if !filever.is_empty() && filever != "0.0.0.0" && starts_digit(filever) {
                    out.push((clean_name(name), filever.to_string()));
                }
            }
            continue;
        }
        // ReShade.log's first line: Initializing crosire's ReShade version '6.5.1.2075' ...
        if let Some(i) = line.find("ReShade version '") {
            let rest = &line[i + "ReShade version '".len()..];
            if let Some(q) = rest.find('\'') {
                if starts_digit(&rest[..q]) {
                    out.push(("ReShade".to_string(), rest[..q].to_string()));
                }
            }
        }
        // OptiScaler is left out: its forks number their releases each their
        // own way (v0.2.0-dlssnr, v0.8.91, v10.0.0-dev-fork), so "newer"
        // means nothing across them.
    }
    out
}

fn starts_digit(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// "DLSS 5 Feed (32-bit)" and "DLSS 5 Feed" are one component.
fn clean_name(name: &str) -> String {
    name.replace(" (32-bit)", "").replace(" (64-bit)", "").trim().to_string()
}

/// "DLSS 5 Feed 0.15.1" -> ("DLSS 5 Feed", "0.15.1"); no trailing version -> (name, "").
fn split_name_version(name: &str) -> (String, String) {
    if let Some((base, last)) = name.rsplit_once(' ') {
        let last = last.strip_prefix('v').unwrap_or(last);
        if starts_digit(last) && last.contains('.') {
            return (clean_name(base), last.to_string());
        }
    }
    (clean_name(name), String::new())
}

/// The numbers and the pre-release tag of a version: "0.14.0-beta.5" ->
/// ([0, 14, 0], Some("beta.5")).
fn parts(v: &str) -> (Vec<u64>, Option<String>) {
    let v = v.trim().trim_start_matches('v');
    let (main, pre) = match v.split_once('-') {
        Some((m, p)) => (m, Some(p.to_ascii_lowercase())),
        None => (v, None),
    };
    let nums = main.split('.').map(|x| x.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect();
    (nums, pre)
}

/// a > b, release above its own pre-releases.
pub fn newer(a: &str, b: &str) -> bool {
    let (na, pa) = parts(a);
    let (nb, pb) = parts(b);
    for i in 0..na.len().max(nb.len()) {
        let (x, y) = (na.get(i).copied().unwrap_or(0), nb.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    match (pa, pb) {
        (None, Some(_)) => true,
        (Some(_), None) | (None, None) => false,
        (Some(x), Some(y)) => {
            let key = |s: &str| -> Vec<(u64, String)> {
                s.split('.').map(|p| (p.parse::<u64>().unwrap_or(0), p.to_string())).collect()
            };
            key(&x) > key(&y)
        }
    }
}
