//! Valve's text KeyValues (libraryfolders.vdf, appmanifest_*.acf,
//! toolmanifest.vdf). Quoted or bare tokens, nested braces, `//` comments,
//! and the escapes Steam writes (\\ \" \n \t). Duplicate keys are kept in
//! file order; `get` answers the first, case-insensitive like Steam.

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Str(String),
    Obj(Vec<(String, Node)>),
}

impl Node {
    pub fn get(&self, key: &str) -> Option<&Node> {
        match self {
            Node::Obj(v) => v.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, n)| n),
            Node::Str(_) => None,
        }
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Node::Str(s) => Some(s),
            Node::Obj(_) => None,
        }
    }

    pub fn entries(&self) -> &[(String, Node)] {
        match self {
            Node::Obj(v) => v,
            Node::Str(_) => &[],
        }
    }
}

fn tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut it = text.chars().peekable();
    while let Some(&c) = it.peek() {
        if c.is_whitespace() {
            it.next();
        } else if c == '/' {
            it.next();
            if it.peek() == Some(&'/') {
                for c in it.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            } else {
                out.push(Tok::S("/".into()));
            }
        } else if c == '{' {
            it.next();
            out.push(Tok::Open);
        } else if c == '}' {
            it.next();
            out.push(Tok::Close);
        } else if c == '"' {
            it.next();
            let mut s = String::new();
            while let Some(c) = it.next() {
                match c {
                    '"' => break,
                    '\\' => match it.next() {
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some(o) => s.push(o),
                        None => break,
                    },
                    o => s.push(o),
                }
            }
            out.push(Tok::S(s));
        } else {
            let mut s = String::new();
            while let Some(&c) = it.peek() {
                if c.is_whitespace() || c == '{' || c == '}' || c == '"' {
                    break;
                }
                s.push(c);
                it.next();
            }
            // [$WIN32] style conditionals: dropped, they only qualify the line
            if !(s.starts_with('[') && s.ends_with(']')) {
                out.push(Tok::S(s));
            }
        }
    }
    out
}

#[derive(Debug)]
enum Tok {
    S(String),
    Open,
    Close,
}

/// The whole file as one object. A truncated file keeps what was read;
/// a stray `}` ends the current object. Never fails: Steam's own files are
/// written by Steam, but a half-written one must not end the scan.
pub fn parse(text: &str) -> Node {
    let toks = tokens(text.trim_start_matches('\u{feff}'));
    let mut i = 0;
    Node::Obj(object(&toks, &mut i))
}

fn object(toks: &[Tok], i: &mut usize) -> Vec<(String, Node)> {
    let mut out = Vec::new();
    while *i < toks.len() {
        match &toks[*i] {
            Tok::Close => {
                *i += 1;
                return out;
            }
            Tok::Open => {
                // a value with no key: read and drop it
                *i += 1;
                object(toks, i);
            }
            Tok::S(k) => {
                *i += 1;
                match toks.get(*i) {
                    Some(Tok::S(v)) => {
                        out.push((k.clone(), Node::Str(v.clone())));
                        *i += 1;
                    }
                    Some(Tok::Open) => {
                        *i += 1;
                        let o = object(toks, i);
                        out.push((k.clone(), Node::Obj(o)));
                    }
                    Some(Tok::Close) | None => {}
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_folders_new_format() {
        let t = r#""libraryfolders"
{
	"0"
	{
		"path"		"/home/deck/.local/share/Steam"
		"label"		""
		"apps" { "620" "1234" }
	}
	"1"
	{
		"path"		"/run/media/mmcblk0p1"
	}
}"#;
        let n = parse(t);
        let lf = n.get("LibraryFolders").unwrap();
        let paths: Vec<&str> = lf.entries().iter().filter_map(|(_, v)| v.str("path")).collect();
        assert_eq!(paths, ["/home/deck/.local/share/Steam", "/run/media/mmcblk0p1"]);
    }

    #[test]
    fn escapes_comments_and_truncation() {
        let t = "// c\n\"a\" \"x\\\\y \\\"q\\\"\"\n\"b\" { \"c\" \"d\"";
        let n = parse(t);
        assert_eq!(n.str("a"), Some("x\\y \"q\""));
        assert_eq!(n.get("b").unwrap().str("c"), Some("d"));
        assert_eq!(parse(""), Node::Obj(vec![]));
        assert_eq!(parse("}}{{\"k\""), Node::Obj(vec![]));
    }

    #[test]
    fn old_format_and_bare_tokens() {
        let n = parse("LibraryFolders { TimeNextStatsReport 1 \"1\" \"/mnt/games\" }");
        let lf = n.get("libraryfolders").unwrap();
        assert_eq!(lf.str("1"), Some("/mnt/games"));
        assert_eq!(lf.str("TimeNextStatsReport"), Some("1"));
    }
}
