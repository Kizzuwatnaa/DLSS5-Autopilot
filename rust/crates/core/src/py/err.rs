//! A Python exception as a value: its class, its str(), and the attributes
//! the code reads off it (HTTPError.code and its body, OSError.errno and
//! .winerror, URLError.reason, __cause__). Errors here flow through the
//! same `except` clauses the Python has, so `isa` answers isinstance()
//! for the classes core/net.py and core/sources.py meet.

#[derive(Clone, Debug, Default)]
pub struct PyErr {
    pub cls: String,
    /// str(e)
    pub msg: String,
    /// HTTPError.code
    pub code: Option<u16>,
    pub errno: Option<i64>,
    pub winerror: Option<i64>,
    /// URLError.reason when the reason is an exception
    pub reason: Option<Box<PyErr>>,
    /// HTTPError.read()
    pub body: Vec<u8>,
    /// OSError.filename
    pub filename: Option<String>,
    /// __cause__ or __context__
    pub cause: Option<Box<PyErr>>,
}

pub type PyResult<T> = Result<T, PyErr>;

fn bases(cls: &str) -> &'static [&'static str] {
    match cls {
        "OSError" | "ValueError" | "RuntimeError" | "TypeError" | "LookupError"
        | "AttributeError" | "HTTPException" | "BadZipFile" | "EOFError" | "error"
        | "StopIteration" | "RecursionError" => &["Exception"],
        "KeyError" | "IndexError" => &["LookupError"],
        "URLError" | "SSLError" | "TimeoutError" | "ConnectionError" | "gaierror"
        | "FileNotFoundError" | "PermissionError" | "FileExistsError"
        | "IsADirectoryError" | "NotADirectoryError" => &["OSError"],
        "HTTPError" | "Unreachable" => &["URLError"],
        "SSLCertVerificationError" => &["SSLError", "ValueError"],
        "SSLEOFError" | "SSLZeroReturnError" => &["SSLError"],
        "ConnectionResetError" | "ConnectionAbortedError" | "ConnectionRefusedError"
        | "BrokenPipeError" => &["ConnectionError"],
        "IncompleteRead" | "BadStatusLine" => &["HTTPException"],
        "RemoteDisconnected" => &["ConnectionResetError", "BadStatusLine"],
        "UnicodeDecodeError" => &["UnicodeError"],
        "UnicodeError" | "JSONDecodeError" | "OutsideError" => &["ValueError"],
        "WrongContent" | "RateLimited" | "Unavailable" | "_NoSuchTag"
        | "NotImplementedError" => &["RuntimeError"],
        _ => &["Exception"],
    }
}

/// isinstance(e, base) over the class names above.
pub fn subclass(cls: &str, base: &str) -> bool {
    if cls == base || base == "Exception" || base == "BaseException" {
        return true;
    }
    if cls == "Exception" {
        return false;
    }
    bases(cls).iter().any(|b| subclass(b, base))
}

impl PyErr {
    pub fn new(cls: &str, msg: impl Into<String>) -> PyErr {
        PyErr { cls: cls.into(), msg: msg.into(), ..Default::default() }
    }
    pub fn isa(&self, base: &str) -> bool {
        subclass(&self.cls, base)
    }
    /// `raise self from cause`
    pub fn from(mut self, cause: PyErr) -> PyErr {
        self.cause = Some(Box::new(cause));
        self
    }
    /// HTTPError(url, code, msg, hdrs, fp): str is "HTTP Error 503: msg".
    pub fn http(code: u16, reason: &str, body: Vec<u8>) -> PyErr {
        PyErr {
            cls: "HTTPError".into(),
            msg: format!("HTTP Error {code}: {reason}"),
            code: Some(code),
            body,
            ..Default::default()
        }
    }
    /// URLError(reason) with an exception as the reason.
    pub fn url(reason: PyErr) -> PyErr {
        PyErr {
            cls: "URLError".into(),
            msg: format!("<urlopen error {}>", reason.msg),
            reason: Some(Box::new(reason)),
            ..Default::default()
        }
    }
    /// URLError("text")
    pub fn url_text(reason: &str) -> PyErr {
        PyErr::new("URLError", format!("<urlopen error {reason}>"))
    }
    /// OSError(errno, strerror[, filename[, winerror]]) and its subclasses.
    pub fn os(cls: &str, errno: Option<i64>, winerror: Option<i64>, strerror: &str) -> PyErr {
        let msg = match (winerror, errno) {
            (Some(w), _) => format!("[WinError {w}] {strerror}"),
            (None, Some(e)) => format!("[Errno {e}] {strerror}"),
            _ => strerror.to_string(),
        };
        let errno = errno.or_else(|| winerror.map(winerror_to_errno));
        PyErr { cls: cls.into(), msg, errno, winerror, ..Default::default() }
    }
    /// An std::io::Error the way Python would have raised it.
    pub fn io(e: &std::io::Error, filename: Option<&std::path::Path>) -> PyErr {
        let w = e.raw_os_error().map(|x| x as i64);
        let cls = match w {
            Some(2) | Some(3) => "FileNotFoundError",
            Some(5) | Some(32) | Some(33) => "PermissionError",
            Some(80) | Some(183) => "FileExistsError",
            Some(267) => "NotADirectoryError",
            _ => match e.kind() {
                std::io::ErrorKind::NotFound => "FileNotFoundError",
                std::io::ErrorKind::PermissionDenied => "PermissionError",
                std::io::ErrorKind::AlreadyExists => "FileExistsError",
                std::io::ErrorKind::TimedOut => "TimeoutError",
                _ => "OSError",
            },
        };
        let text = win_text(e);
        let mut p = PyErr::os(cls, None, w, &text);
        if w.is_none() {
            p.msg = text;
        }
        if let Some(f) = filename {
            let f = f.to_string_lossy().into_owned();
            p.msg = format!("{}: {}", p.msg, super::repr::repr_str(&f));
            p.filename = Some(f);
        }
        p
    }
    /// (attribute) .reason.winerror or .winerror
    pub fn any_winerror(&self) -> Option<i64> {
        self.winerror.filter(|w| *w != 0).or_else(|| self.reason.as_ref().and_then(|r| r.winerror))
    }
}

/// FormatMessageW's text for an io::Error, as CPython trims it.
pub fn win_text(e: &std::io::Error) -> String {
    // "The system cannot find the file specified. (os error 2)" -> without the tail
    // CPython trims trailing blanks and dots off FormatMessageW's text
    let s = e.to_string();
    let s = match s.rfind(" (os error ") {
        Some(i) => s[..i].to_string(),
        None => s,
    };
    s.trim_end_matches(|c: char| c <= ' ' || c == '.').to_string()
}

/// What errno CPython gives an OSError built from a Windows error code.
pub fn winerror_to_errno(w: i64) -> i64 {
    match w {
        2 | 3 | 15 | 18 | 53 | 67 | 161 | 164 | 206 => 2,
        4 => 24,
        5 | 19 | 32 | 33 | 65 | 82 | 89 | 108 | 1314 => 13,
        6 | 114 | 130 => 9,
        8 | 14 => 12,
        17 => 18,
        80 | 183 => 17,
        112 | 39 => 28,
        145 => 41,
        267 => 20,
        10013 => 13,
        10035 => 11,
        10054 => 104,
        10053 => 103,
        10060 => 138,
        10061 => 107,
        _ => 22,
    }
}

impl PyErr {
    /// OSError.strerror: the words without "[Errno n]" and the file name,
    /// or None for an OSError raised with one argument.
    pub fn strerror(&self) -> Option<String> {
        let m = &self.msg;
        if !m.starts_with('[') || (self.errno.is_none() && self.winerror.is_none()) {
            return None;
        }
        let mut rest = m.split_once("] ").map(|(_, r)| r.to_string())?;
        if let Some(f) = &self.filename {
            let tail = format!(": {}", super::repr::repr_str(f));
            if let Some(i) = rest.find(&tail) {
                rest.truncate(i);
            }
        }
        Some(rest)
    }
}

/// The class name as traceback.format_exception prints it: module-qualified
/// unless builtin.
pub fn qualname(cls: &str) -> String {
    let module = match cls {
        "InstallError" => "core.installer",
        "Unavailable" | "RateLimited" => "core.sources",
        "WrongContent" | "OutsideError" | "Unreachable" => "core.net",
        "ShapeChanged" | "NoLoaderName" => "core.mfg",
        "OwnFgError" => "core.ownfg",
        "PEError" => "core.pe",
        "JSONDecodeError" => "json.decoder",
        "BadZipFile" => "zipfile",
        "HTTPError" | "URLError" => "urllib.error",
        "IncompleteRead" => "http.client",
        _ => "",
    };
    if module.is_empty() {
        cls.to_string()
    } else {
        format!("{module}.{cls}")
    }
}

/// traceback.format_exception of an exception and its __cause__ chain.
/// A Rust error carries no frames, so no "Traceback ... File" lines: what
/// is left is exactly what Python prints for an exception never raised.
pub fn exc_text(e: &PyErr) -> String {
    let line = if e.msg.is_empty() { format!("{}\n", qualname(&e.cls)) } else { format!("{}: {}\n", qualname(&e.cls), e.msg) };
    match &e.cause {
        Some(c) => format!("{}\nThe above exception was the direct cause of the following exception:\n\n{line}", exc_text(c)),
        None => line,
    }
}

impl std::fmt::Display for PyErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for PyErr {}
