//! The web build in a headless browser reaches the native hashes (PLT-2 stage one, decision
//! 0588): the drift scene, the scripted example and two proof games, each from a pack fetched
//! by the page `web/check.html`.
//!
//! Needs the WebAssembly build: `SPROUTYARD_WEB_PKG` names a folder with the output of
//! `wasm-bindgen --target web` for `engine_web.wasm` (`tools/web-build.sh` makes it), and a
//! Chromium or Chrome (`SPROUTYARD_CHROME`, else the first one found on the path). Without
//! them the test says so and passes, unless `SPROUTYARD_REQUIRE_WEB=1`, which fails it (the
//! CI job sets it).

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Skips (or, with `SPROUTYARD_REQUIRE_WEB=1`, fails) when the web build or a browser is missing.
fn missing(what: &str) {
    assert!(
        std::env::var("SPROUTYARD_REQUIRE_WEB").as_deref() != Ok("1"),
        "SPROUTYARD_REQUIRE_WEB=1 and {what}"
    );
    eprintln!("skipped: {what}");
}

fn chrome() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SPROUTYARD_CHROME") {
        return Some(PathBuf::from(p));
    }
    let path = std::env::var_os("PATH")?;
    [
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
        "chrome",
    ]
    .iter()
    .flat_map(|name| std::env::split_paths(&path).map(move |d| d.join(name)))
    .find(|p| p.is_file())
}

/// A file server for one folder, enough for a page, its script, its WebAssembly and packs.
fn serve(root: PathBuf) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let root = root.clone();
            std::thread::spawn(move || answer(stream, &root));
        }
    });
    port
}

fn answer(mut stream: TcpStream, root: &Path) {
    let mut line = String::new();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    if reader.read_line(&mut line).is_err() {
        return;
    }
    // Drain the headers.
    let mut h = String::new();
    while reader.read_line(&mut h).is_ok_and(|n| n > 2) {
        h.clear();
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let path = path.split('?').next().unwrap_or("/").trim_start_matches('/');
    let file = root.join(path);
    let (status, body) = match std::fs::read(&file) {
        Ok(b) if !path.contains("..") => ("200 OK", b),
        _ => ("404 Not Found", Vec::new()),
    };
    let kind = match file.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

/// Loads the page in a headless browser and returns what it wrote into `#out`.
fn page(browser: &Path, url: &str) -> serde_json::Value {
    let profile = std::env::temp_dir().join(format!("sproutyard-web-{}", std::process::id()));
    let out = Command::new(browser)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--no-first-run",
            "--disable-background-networking",
            "--disable-component-update",
            &format!("--user-data-dir={}", profile.display()),
            // Long enough for the WebAssembly to compile and every run to finish: the page's
            // own work is synchronous once the pack is fetched.
            "--virtual-time-budget=600000",
            "--dump-dom",
            url,
        ])
        .output()
        .unwrap();
    let dom = String::from_utf8_lossy(&out.stdout);
    let start = dom.find("<pre id=\"out\">").map(|i| i + 14).unwrap_or(0);
    let end = dom[start..].find("</pre>").map_or(dom.len(), |i| start + i);
    let text = dom[start..end]
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "page wrote no result ({e}): {text}\nstderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

#[test]
fn browser_hashes_equal_native() {
    // A relative folder is taken from the repository's root, where the build script puts it.
    let Some(pkg) = std::env::var_os("SPROUTYARD_WEB_PKG").map(|p| repo().join(p)) else {
        return missing("SPROUTYARD_WEB_PKG is not set (no WebAssembly build)");
    };
    let Some(browser) = chrome() else {
        return missing("no Chromium or Chrome found (set SPROUTYARD_CHROME)");
    };
    // The page's folder: the build, the page and its import shim, and one pack per game.
    let site = std::env::temp_dir().join(format!("sproutyard-web-site-{}", std::process::id()));
    std::fs::create_dir_all(&site).unwrap();
    for f in ["engine_web.js", "engine_web_bg.wasm"] {
        std::fs::copy(pkg.join(f), site.join(f)).unwrap();
    }
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
    for f in ["check.html", "env.js"] {
        std::fs::copy(web.join(f), site.join(f)).unwrap();
    }
    // (folder, query, what a native run gives)
    let cases: [(&str, &str, Vec<engine_web::Scenario>); 3] = [
        (
            "examples",
            "scene=drift.scene.json&scene=scripted.scene.json",
            ["drift.scene.json", "scripted.scene.json"]
                .map(|s| engine_web::Scenario {
                    scene: s.into(),
                    input: None,
                    ticks: 1000,
                    seed: 1,
                })
                .to_vec(),
        ),
        ("games/cloudstep", "test=tests/play.test.json", Vec::new()),
        ("games/lantern-keeper", "test=tests/play.test.json", Vec::new()),
    ];
    let port = serve(site.clone());
    let started = std::time::Instant::now();
    for (folder, query, scenes) in cases {
        let root = repo().join(folder);
        let name = folder.replace('/', "-");
        std::fs::write(
            site.join(format!("{name}.pack")),
            engine_web::pack_folder(&root).unwrap(),
        )
        .unwrap();
        let native: Vec<String> = if scenes.is_empty() {
            let test = query.trim_start_matches("test=");
            vec![engine_web::run_test(&root, test).unwrap().state_hash]
        } else {
            scenes
                .iter()
                .map(|s| engine_web::run(&root, s).unwrap().state_hash)
                .collect()
        };
        let got = page(
            &browser,
            &format!("http://127.0.0.1:{port}/check.html?pack={name}.pack&{query}"),
        );
        assert_eq!(got["ok"], true, "{folder}: {got}");
        let hashes: Vec<String> = got["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["state_hash"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(hashes, native, "{folder}: browser and native hashes differ");
        eprintln!("{folder}: {got}");
    }
    eprintln!("all pages in {:?}", started.elapsed().max(Duration::ZERO));
    let _ = std::fs::remove_dir_all(&site);
}
