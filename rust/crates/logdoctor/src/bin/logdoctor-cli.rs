//! The log doctor on this PC: `logdoctor-cli [--route R] [--api A] [--gpu G] FILE...`
//! prints the JSON the page gets. For checking the wasm build against the
//! native one; the folder it rebuilds is a temp folder of its own.
fn main() {
    let mut files = serde_json::Map::new();
    let mut hints = serde_json::Map::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if let Some(k) = a.strip_prefix("--") {
            hints.insert(k.to_string(), serde_json::Value::String(args.next().unwrap_or_default()));
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&a).unwrap_or_default()).into_owned();
        let name = std::path::Path::new(&a).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or(a.clone());
        files.insert(name, serde_json::Value::String(text));
    }
    let out = dlss5_logdoctor::diagnose_logs(&files, &serde_json::Value::Object(hints));
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
