//! Serving the web app: precompressed files, validators and cache headers.
//! Hashed files (a hex hash in the name) never change, so they are cached
//! forever; index.html and the service worker revalidate, so a new deploy
//! is picked up at once.

use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use tiny_http::{Header, Method, Response};

fn header_out(name: &'static str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

/// The file's time as an HTTP date, for Last-Modified and If-Modified-Since.
fn http_date(secs: u64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    let weekday = DAYS[((days % 7 + 7 + 4) % 7) as usize];
    format!(
        "{weekday}, {day:02} {mon} {year} {hh:02}:{mm:02}:{ss:02} GMT",
        mon = MONTHS[(month - 1) as usize],
        hh = tod / 3600,
        mm = tod % 3600 / 60,
        ss = tod % 60,
    )
}

/// Modified seconds of a file, for Last-Modified.
fn modified_secs(path: &Path) -> Option<u64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Whether a file name carries a content hash, like `app_bg.1a2b3c4d.wasm`.
fn hashed(name: &str) -> bool {
    let Some(stem) = name.rsplit_once('.').map(|(stem, _)| stem) else {
        return false;
    };
    match stem.rsplit_once('.') {
        Some((_, hash)) => {
            hash.len() >= 8 && hash.len() <= 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
        }
        None => false,
    }
}

fn cache_control(path: &Path) -> &'static str {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name == "index.html" || name == "sw.js" {
        "no-cache"
    } else if hashed(name) {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=3600"
    }
}

/// Whether the client accepts `encoding`. An exact entry beats a `*`
/// wildcard, and q=0 refuses.
fn accepts(headers: &[(String, String)], encoding: &str) -> bool {
    let mut exact: Option<f64> = None;
    let mut star: Option<f64> = None;
    for value in headers
        .iter()
        .filter(|(k, _)| k == "accept-encoding")
        .map(|(_, v)| v.as_str())
    {
        for part in value.split(',') {
            let mut fields = part.split(';');
            let token = fields.next().unwrap_or("").trim().to_ascii_lowercase();
            if token != encoding && token != "*" {
                continue;
            }
            let q: f64 = fields
                .filter_map(|f| f.trim().strip_prefix("q="))
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1.0);
            if token == "*" {
                star = Some(q);
            } else {
                exact = Some(q);
            }
        }
    }
    exact.or(star).is_some_and(|q| q > 0.0)
}

fn accepts_brotli(headers: &[(String, String)]) -> bool {
    accepts(headers, "br")
}

fn accepts_gzip(headers: &[(String, String)]) -> bool {
    accepts(headers, "gzip")
}

/// A text answer for the web side, with no body on HEAD.
fn static_text(method: &Method, status: u16, body: &str) -> Response<Cursor<Vec<u8>>> {
    let body = if *method == Method::Head { "" } else { body };
    Response::from_data(body.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(header_out("Content-Type", "text/plain; charset=utf-8"))
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

fn etag_of(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// Whether an If-None-Match header matches this ETag (weak comparison).
fn etag_matches(headers: &[(String, String)], etag: &str) -> bool {
    let Some(value) = header_any(headers, "if-none-match") else {
        return false;
    };
    value.split(',').any(|part| {
        let part = part.trim();
        part == "*" || part.strip_prefix("W/").unwrap_or(part) == etag
    })
}

fn header_any<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Serves one file from the web folder, precompressed when the client
/// accepts it and a `.br`/`.gz` sits beside it.
pub fn handle_static(
    web: &Path,
    method: &Method,
    path_raw: &str,
    headers: &[(String, String)],
) -> Response<Cursor<Vec<u8>>> {
    if *method != Method::Get && *method != Method::Head {
        return static_text(method, 405, "method not allowed\n");
    }
    let decoded = match crate::percent_decode(path_raw, false) {
        Ok(d) => d,
        Err(()) => return static_text(method, 400, "bad request\n"),
    };
    if decoded.contains('\\') || decoded.contains('\0') {
        return static_text(method, 400, "bad request\n");
    }
    let rel = decoded.trim_start_matches('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return static_text(method, 400, "bad request\n");
        }
        parts.push(part);
    }
    if !web.is_dir() {
        let note = format!("Whorl sync server running. No web app in {} yet.\n", web.display());
        return if parts.is_empty() {
            static_text(method, 200, &note)
        } else {
            static_text(method, 404, &note)
        };
    }
    let mut dest = web.to_path_buf();
    for part in &parts {
        dest.push(part);
    }
    if dest.is_dir() {
        dest.push("index.html");
    }
    if !dest.is_file() {
        return static_text(method, 404, "not found\n");
    }

    // The best precompressed copy the client takes, if there is one beside it.
    let mut chosen: Option<(PathBuf, &'static str)> = None;
    for (suffix, encoding, ok) in [
        (".br", "br", accepts_brotli(headers)),
        (".gz", "gzip", accepts_gzip(headers)),
    ] {
        if !ok {
            continue;
        }
        let mut candidate = dest.clone().into_os_string();
        candidate.push(suffix);
        let candidate = PathBuf::from(candidate);
        if candidate.is_file() {
            chosen = Some((candidate, encoding));
            break;
        }
    }
    let (serve_path, encoding) = chosen.unwrap_or_else(|| (dest.clone(), ""));
    let bytes = match std::fs::read(&serve_path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return static_text(method, 404, "not found\n");
        }
        Err(_) => return static_text(method, 500, "server error\n"),
    };
    let etag = etag_of(&bytes);
    let cache = cache_control(&dest);
    let modified = modified_secs(&dest);

    if *method == Method::Get && etag_matches(headers, &etag) {
        return not_modified(&etag, cache, modified, encoding);
    }
    let len = bytes.len().to_string();
    let body = if *method == Method::Head { Vec::new() } else { bytes };
    let mut response = Response::from_data(body)
        .with_header(header_out("Content-Type", content_type(&dest)))
        .with_header(header_out("Content-Length", &len))
        .with_header(header_out("ETag", &etag))
        .with_header(header_out("Cache-Control", cache))
        .with_header(header_out("Vary", "Accept-Encoding"));
    if let Some(mtime) = modified {
        response = response.with_header(header_out("Last-Modified", &http_date(mtime)));
    }
    if !encoding.is_empty() {
        response = response.with_header(header_out("Content-Encoding", encoding));
    }
    response
}

fn not_modified(
    etag: &str,
    cache: &str,
    modified: Option<u64>,
    encoding: &str,
) -> Response<Cursor<Vec<u8>>> {
    let mut response = Response::from_data(Vec::new())
        .with_status_code(304)
        .with_header(header_out("ETag", etag))
        .with_header(header_out("Cache-Control", cache))
        .with_header(header_out("Vary", "Accept-Encoding"));
    if let Some(mtime) = modified {
        response = response.with_header(header_out("Last-Modified", &http_date(mtime)));
    }
    if !encoding.is_empty() {
        response = response.with_header(header_out("Content-Encoding", encoding));
    }
    response
}
