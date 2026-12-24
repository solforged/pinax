//! Serves the reader and its API over HTTP, to this machine or a private network.

use pinax_api::{Api, ApiResponse, Reply};
use pinax_protocol::LibraryStore;
use std::fs;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::thread;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

pub fn run_server(
    store: LibraryStore,
    bind: &str,
    web_dir: Option<PathBuf>,
    allowed_hosts: &[String],
    host: String,
) -> Result<(), String> {
    let root = store.library_root().display().to_string();
    let mut api = Api::open(store, host).map_err(|e| format!("failed to load library: {e}"))?;

    let server = Server::http(bind).map_err(|e| format!("failed to bind {bind}: {e}"))?;
    let library = api.library();
    println!("pinax serve listening on http://{bind}");
    println!(
        "  library: {root} ({} works, {} overlays, {} wiki pages)",
        library.works.len(),
        library.overlays.len(),
        library.wiki_pages.len()
    );
    if let Some(ref wd) = web_dir {
        println!("  web assets: {}", wd.display());
    }
    for problem in &library.sheet_problems {
        println!("  not shown: {}:{}: {}", problem.path, problem.line, problem.message);
    }
    for unread in &library.unread_events {
        println!("  not read: {}:{}: {}", unread.path, unread.line, unread.message);
    }
    for lost in &library.unplaced {
        println!(
            "  not shown: {} '{}' has {} match for “{}” in '{}'",
            lost.origin,
            lost.anchor_id,
            if lost.ambiguous { "no unique" } else { "no" },
            lost.quote,
            lost.doc_id
        );
    }

    for mut request in server.incoming_requests() {
        let method = request.method().clone();
        let url = request.url().to_owned();
        let mut body_bytes = Vec::new();
        if matches!(method, Method::Post | Method::Put | Method::Patch) {
            let _ = request.as_reader().read_to_end(&mut body_bytes);
        }

        let is_read = matches!(method, Method::Get | Method::Head);
        let requested_host = header_value(&request, "Host");
        let resp = if !is_allowed_host(requested_host, allowed_hosts) {
            ApiResponse::error(
                403,
                format!(
                    "host '{0}' is not allowed; to use this name, restart with --allow-host {0}",
                    requested_host.map_or("", host_name)
                ),
            )
        } else if url.starts_with("/api/v1/") {
            if !is_read && !is_same_origin(header_value(&request, "Origin"), requested_host) {
                ApiResponse::error(403, "cross-origin writes are not allowed")
            } else {
                match api.answer(method.as_str(), &url, &body_bytes) {
                    Reply::Ready(answer) => answer,
                    Reply::LookUp(question) => {
                        // The reader may go on meanwhile.
                        thread::spawn(move || respond(request, question.finish()));
                        continue;
                    }
                }
            }
        } else if is_read {
            let mut r = serve_static(web_dir.as_deref(), &url);
            if method == Method::Head {
                r.body.clear();
            }
            r
        } else {
            ApiResponse::error(405, "method not allowed")
        };

        respond(request, resp);
    }

    Ok(())
}

fn respond(request: Request, resp: ApiResponse) {
    let mut http_resp = Response::from_data(resp.body)
        .with_status_code(StatusCode(resp.status))
        .with_header(Header::from_bytes("Content-Type", resp.content_type).unwrap());
    // The page names the files it needs after what is in them, so it alone has to be fresh for the
    // reader to get a new version of the app. Fonts do not change.
    let url = request.url();
    let is_picture = url.starts_with("/api/v1/assets/") && resp.status == 200;
    let caching = if is_picture && url.contains("?v=") {
        // The reader asks for one under the hash of the file that its book came from.
        Some("private, max-age=31536000, immutable")
    } else if url.starts_with("/api/v1/") {
        Some("no-store")
    } else if url.starts_with("/assets/") || url.starts_with("/fonts/") {
        None
    } else {
        Some("no-cache")
    };
    if let Some(caching) = caching {
        http_resp = http_resp.with_header(Header::from_bytes("Cache-Control", caching).unwrap());
    }
    if is_picture {
        // An SVG opened on its own is a page, and one from a book must not run as part of this site.
        let policy = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox";
        for (name, value) in
            [("Content-Security-Policy", policy), ("X-Content-Type-Options", "nosniff")]
        {
            http_resp = http_resp.with_header(Header::from_bytes(name, value).unwrap());
        }
    }
    let _ = request.respond(http_resp);
}

fn header_value<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

/// Strips the port, and the brackets around an IPv6 address, from a `Host` header.
fn host_name(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split_once(']').map_or(rest, |(ip, _)| ip);
    }
    host.split_once(':').map_or(host, |(name, _)| name)
}

/// Stops DNS rebinding, where a site points its own domain at this machine and so becomes
/// same-origin with it. That needs a domain name, so addresses and `localhost` are always safe.
fn is_allowed_host(host: Option<&str>, allowed_hosts: &[String]) -> bool {
    let Some(name) = host.map(host_name) else {
        return false;
    };
    name.parse::<IpAddr>().is_ok()
        || name.eq_ignore_ascii_case("localhost")
        || allowed_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(name))
}

/// Browsers send `Origin` with every write, so one that differs from `Host` came from another
/// site's page. Requests without it come from non-browser clients such as curl.
fn is_same_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    match (origin.split_once("://"), host) {
        (Some((_, authority)), Some(host)) => authority.eq_ignore_ascii_case(host),
        _ => false,
    }
}

fn serve_static(web_dir: Option<&Path>, url: &str) -> ApiResponse {
    let Some(root) = web_dir else {
        return ApiResponse::bytes(
            200,
            "text/plain; charset=utf-8",
            b"pinax API server running (pass --web-dir <dist> to serve the reader UI)\n".to_vec(),
        );
    };
    let clean_path = url.split('?').next().unwrap_or("/");
    let rel = clean_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };

    // Reject directory traversal components.
    let candidate = Path::new(rel);
    if candidate.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return ApiResponse::error(403, "forbidden path");
    }

    let full = root.join(candidate);
    let target = if full.is_file() {
        full
    } else if !rel.contains('.') {
        // SPA history fallback for extensionless client routes.
        root.join("index.html")
    } else {
        return ApiResponse::error(404, "asset not found");
    };

    match fs::read(&target) {
        Ok(bytes) => ApiResponse::bytes(200, mime_for(&target), bytes),
        Err(_) => ApiResponse::error(404, "asset not found"),
    }
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "woff2" => "font/woff2",
        "png" => "image/png",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_localhost_and_allowed_names_are_served() {
        let allowed = ["desk.tailnet.ts.net".to_owned()];
        for host in [
            "127.0.0.1:4324",
            "100.101.102.103:4324",
            "[::1]:4324",
            "[::1]",
            "localhost:4325",
            "desk.tailnet.ts.net",
            "Desk.Tailnet.ts.net:4324",
        ] {
            assert!(is_allowed_host(Some(host), &allowed), "{host}");
        }
        for host in [
            "evil.example:4324",
            "desk.tailnet.ts.net.evil.example",
            "127.0.0.1.evil.example:4324",
            "localhost.evil.example",
            "other.tailnet.ts.net",
            "",
        ] {
            assert!(!is_allowed_host(Some(host), &allowed), "{host}");
        }
        assert!(!is_allowed_host(None, &allowed));
    }

    #[test]
    fn writes_are_accepted_only_from_the_same_origin() {
        let host = Some("127.0.0.1:4324");
        assert!(is_same_origin(None, host));
        assert!(is_same_origin(Some("http://127.0.0.1:4324"), host));
        // Behind a TLS proxy such as `tailscale serve`, the scheme differs but the host matches.
        assert!(is_same_origin(
            Some("https://desk.tailnet.ts.net"),
            Some("desk.tailnet.ts.net")
        ));

        assert!(!is_same_origin(Some("https://example.com"), host));
        assert!(!is_same_origin(Some("http://127.0.0.1:9999"), host));
        assert!(!is_same_origin(Some("null"), host));
        assert!(!is_same_origin(Some("http://127.0.0.1:4324"), None));
    }
}
