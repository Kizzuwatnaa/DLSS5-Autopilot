//! probe-sources: core/sources.py's questions, answered by the port.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use dlss5_core::probe::{arg, serve};
use dlss5_net::sources::{self, catalog_json, Entry};
use dlss5_net::testkit::{answer, fake_net, setup};
use dlss5_net::{PyErr, PyResult};
use serde_json::{json, Value};

fn entries(v: &Value) -> PyResult<Vec<Entry>> {
    let mut out = Vec::new();
    for e in v.as_array().cloned().unwrap_or_default() {
        let key = |k: &str| e.get(k).cloned().ok_or_else(|| PyErr::new("KeyError", format!("'{k}'")));
        out.push(Entry {
            tag: key("tag")?.as_str().unwrap_or("").to_string(),
            label: key("label")?.as_str().unwrap_or("").to_string(),
            url: e["url"].clone(),
            size: e["size"].clone(),
            key: e["key"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default(),
            raw: e["raw"].as_str().map(String::from),
        });
    }
    Ok(out)
}

fn opt(req: &Value, k: &str) -> Option<String> {
    req[k].as_str().map(String::from)
}

fn main() {
    serve(|op, req| {
        let dir = setup(req);
        let (n, fake) = fake_net(req, &dir);
        let r: PyResult<Value> = match op {
            "is_prerelease" => sources::is_prerelease(&req["rel"]).map(|b| json!(b)),
            "feeder_key" => Ok(json!(sources::feeder_key(opt(req, "tag").as_deref()))),
            "renodx_for_feeder" => Ok(json!(sources::renodx_for_feeder(opt(req, "tag").as_deref()))),
            "ver_key" => Ok(json!(sources::ver_key(arg(req, "tag"), arg(req, "prefix")))),
            "uplift_sum" => Ok(json!(sources::uplift_sum(opt(req, "text").as_deref(), arg(req, "name")))),
            "pick" => entries(&req["entries"])
                .and_then(|es| sources::pick(&es, opt(req, "want").as_deref()).map(|e| e.to_json())),
            "release_tags_html" => Ok(json!(n.release_tags_html(arg(req, "repo"), req["pages"].as_i64().unwrap_or(1)))),
            "release_assets_html" => Ok(json!(n.release_assets_html(arg(req, "repo"), arg(req, "tag")))),
            "release_json_html" => n.release_json_html(arg(req, "url")).map(|v| json!(v)),
            "latest_tag" => Ok(json!(n.latest_tag(arg(req, "repo")))),
            "url_exists" => Ok(json!(n.url_exists(arg(req, "url")))),
            "page" => Ok(json!(n.page(arg(req, "url")))),
            "get" => n
                .get(arg(req, "url"), req["timeout"].as_f64().unwrap_or(60.0), req["attempts"].as_i64().unwrap_or(3))
                .map(|b| json!(String::from_utf8_lossy(&b))),
            "cache_path" => Ok(json!(dlss5_core::py::name(&n.cache_path(arg(req, "url"))))),
            "cached_json" => n.cached_json(arg(req, "url")).map(|v| json!(v)),
            "json" => n.json(arg(req, "url")),
            "json_or_html" => n.json_or_html(arg(req, "url")),
            "resolve_reshade" => n.resolve_reshade().map(|x| json!(x)),
            "feeder_releases" => n.feeder_releases().map(|x| json!(x)),
            "resolve_feeder" => n
                .resolve_feeder(req["prerelease"].as_bool().unwrap_or(false), arg(req, "tag"))
                .map(|(t, a)| json!([t, a.to_json()])),
            "feeder_html" => {
                let (w, a) = n.feeder_html(req["prerelease"].as_bool().unwrap_or(false), arg(req, "tag"));
                Ok(json!([w, a]))
            }
            "resolve_bridge" => n.resolve_bridge().map(|x| json!(x)),
            "resolve_upstream" => n.resolve_upstream().map(|x| json!(x)),
            "resolve_uplift" => n.resolve_uplift().map(|x| json!(x)),
            "resolve_foveated" => n.resolve_foveated().map(|x| json!(x)),
            "resolve_standalone" => n.resolve_standalone().map(|(t, a)| json!([t, a.to_json()])),
            "resolve_remix_runtime" => n.resolve_remix_runtime().map(|(t, a)| json!([t, a.to_json()])),
            "rhi_html_catalog" => Ok(catalog_json(&n.rhi_html_catalog())),
            "rhi_catalog" => n.rhi_catalog(req["force"].as_bool().unwrap_or(false)).map(|c| catalog_json(&c)),
            "rhi_catalog_twice" => n.rhi_catalog(false).and_then(|a| {
                let b = n.rhi_catalog(req["force"].as_bool().unwrap_or(false))?;
                Ok(json!([catalog_json(&a), catalog_json(&b)]))
            }),
            "nvidia_dlss" => {
                let a = n.nvidia_dlss();
                let b = n.nvidia_dlss();
                Ok(json!([catalog_json(&a), catalog_json(&b)]))
            }
            _ => return None,
        };
        Some(answer(&n, &fake, &dir, r))
    });
}
