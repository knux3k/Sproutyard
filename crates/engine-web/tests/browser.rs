//! The web build in a headless browser reaches the native hashes (PLT-2 stage one, decision
//! 0588): the drift scene, the scripted example and two proof games, each from a pack fetched
//! by the page `web/check.html`. And it draws (stage two, decision 0589): `web/play.html`
//! pictures Cloudstep through WebGPU, and the picture is within the reference-image
//! tolerance of a native one (`browser_draws_like_native`, which also needs Node with
//! Playwright: `NODE_PATH` pointing at a `node_modules` that has it). And a `web` package
//! plays from its folder (stage three, decision 0590, `packaged_folder_plays`).
//!
//! Needs the WebAssembly build: `SPROUTYARD_WEB_PKG` names a folder with the output of
//! `wasm-bindgen --target web` for `engine_web.wasm` (`scripts/web-build.sh` makes it), and a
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
        Some("json") => "application/json",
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
    // The swarm runs job TypeScript in the browser's own WebAssembly (decision 0759); the
    // saves fixture saves and loads in a folder in memory (decision 0755).
    let cases: [(&str, &str, Vec<engine_web::Scenario>); 4] = [
        (
            "examples",
            "scene=drift.scene.json&scene=scripted.scene.json&scene=swarm.scene.json",
            ["drift.scene.json", "scripted.scene.json", "swarm.scene.json"]
                .map(|s| engine_web::Scenario {
                    scene: s.into(),
                    input: None,
                    ticks: 1000,
                    seed: 1,
                    saves: false,
                })
                .to_vec(),
        ),
        (
            "crates/engine-web/tests/saves",
            "scene=save-load.scene.json&saves=1",
            vec![engine_web::Scenario {
                scene: "save-load.scene.json".into(),
                input: None,
                ticks: 1000,
                seed: 1,
                saves: true,
            }],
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

/// Runs `web/run_page.cjs` (Playwright) on `url` and returns what the page wrote into `#out`,
/// or `None` when Node or Playwright is missing.
fn page_drawn(url: &str, keys: Option<&str>) -> Option<serde_json::Value> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("web/run_page.cjs");
    let has = Command::new("node")
        .args(["-e", "require('playwright')"])
        .output()
        .ok()?;
    if !has.status.success() {
        return None;
    }
    let out = Command::new("node")
        .arg(&script)
        .arg(url)
        .args(keys)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let v = serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "page wrote no result ({e}): {text}\nstderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    eprintln!("page console: {}", String::from_utf8_lossy(&out.stderr));
    Some(v)
}

/// Standard base64, as `btoa` writes it.
fn unbase64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let bytes: Vec<u8> = text.bytes().filter(|&c| c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= u32::from(value(c)) << (18 - 6 * i);
        }
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    out
}

#[test]
fn browser_draws_like_native() {
    let Some(pkg) = std::env::var_os("SPROUTYARD_WEB_PKG").map(|p| repo().join(p)) else {
        return missing("SPROUTYARD_WEB_PKG is not set (no WebAssembly build)");
    };
    let (ticks, width, height) = (60u64, 320u32, 180u32);
    let root = repo().join("games/cloudstep");
    // The native picture first: no GPU, no comparison.
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            return eprintln!("skipped: no GPU ({e})");
        }
        Err(e) => panic!("SPROUTYARD_REQUIRE_GPU=1 and no GPU: {e}"),
    };
    let mut sim = engine_web::load(&root, "scenes/main.scene.json", 1).unwrap();
    sim.run(ticks);
    let native_hash = sim.state_hash();
    let native = pollster::block_on(engine_web::picture(&gpu, &sim, width, height)).unwrap();

    let site = std::env::temp_dir().join(format!("sproutyard-web-draw-{}", std::process::id()));
    std::fs::create_dir_all(&site).unwrap();
    for f in ["engine_web.js", "engine_web_bg.wasm"] {
        std::fs::copy(pkg.join(f), site.join(f)).unwrap();
    }
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
    for f in ["play.html", "env.js"] {
        std::fs::copy(web.join(f), site.join(f)).unwrap();
    }
    std::fs::write(site.join("game.pack"), engine_web::pack_folder(&root).unwrap()).unwrap();
    let port = serve(site.clone());
    let url = format!(
        "http://127.0.0.1:{port}/play.html?pack=game.pack&scene=scenes/main.scene.json&ticks={ticks}&size={width}x{height}"
    );
    let Some(got) = page_drawn(&url, None) else {
        return missing("Node with Playwright is missing (NODE_PATH)");
    };
    // Live play: keys pressed on the page reach the game's actions through its bindings, as
    // the desktop window's do, and land in the recording (Cloudstep binds ArrowRight to
    // `move_x` and Space to `jump`); the cursor over the canvas sets the pointer actions and a
    // finger's tap the touch actions.
    let live =
        format!("http://127.0.0.1:{port}/play.html?pack=game.pack&scene=scenes/main.scene.json&record");
    let played = page_drawn(&live, Some("Space,ArrowRight")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&site);
    let recording = played["recording"].as_str().unwrap_or_default();
    // Sound starts on the first key and plays the jump (Web Audio, no speakers needed).
    eprintln!("sounds started in the page: {}", played["sounds"]);
    assert!(
        played["sounds"].as_u64().unwrap_or(0) > 0,
        "no sound started: {played}"
    );
    for action in [
        r#""action":"move_x","value":1.0"#,
        r#""action":"jump","value":1.0"#,
        r#""action":"pointer.inside","value":1.0"#,
        r#""action":"touch.tap","value":1.0"#,
    ] {
        assert!(
            recording.contains(action),
            "{action} not in the page's recording: {recording}"
        );
    }
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(got["state_hash"], native_hash.as_str());
    let web_rgba = unbase64(got["rgba"].as_str().unwrap());
    let d = engine_render::compare::diff(&web_rgba, &native, engine_render::compare::REFERENCE_THRESHOLD);
    let out = std::env::temp_dir().join("sproutyard-web-cloudstep.png");
    let file = std::fs::File::create(&out).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header().unwrap().write_image_data(&web_rgba).unwrap();
    eprintln!("browser picture {} vs native: {d:?}", out.display());
    assert!(engine_render::compare::within_reference_tolerance(&d), "{d:?}");
}

/// A `web` package (decision 0590) plays from its folder as a static host serves it: the page
/// finds the pack and entry scene in `game.package.json`, and Cloudstep reaches its native
/// hash. `SPROUTYARD_WEB_PACKAGE` names the folder `package_build` wrote for Cloudstep (CI job
/// `web`); without it the test skips like the others.
#[test]
fn packaged_folder_plays() {
    let Some(dir) = std::env::var_os("SPROUTYARD_WEB_PACKAGE").map(|p| repo().join(p)) else {
        return missing("SPROUTYARD_WEB_PACKAGE is not set (no packaged web folder)");
    };
    let ticks = 60u64;
    let mut sim = engine_web::load(&repo().join("games/cloudstep"), "scenes/main.scene.json", 1).unwrap();
    sim.run(ticks);
    let native_hash = sim.state_hash();
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("game.package.json")).unwrap()).unwrap();
    assert_eq!(manifest["target"], "web", "{manifest}");
    assert_eq!(manifest["binary"], "index.html");
    let port = serve(dir);
    let url = format!("http://127.0.0.1:{port}/index.html?ticks={ticks}&size=320x180");
    let Some(got) = page_drawn(&url, None) else {
        return missing("Node with Playwright is missing (NODE_PATH)");
    };
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(got["state_hash"], native_hash.as_str());
    // The numbers WEB.md records: download size and time to a game ready to play.
    eprintln!(
        "web package: module {} bytes ({} gzipped), ready {} ms after opening the page",
        manifest["module_bytes"], manifest["module_gzip_bytes"], got["started_ms"]
    );
}

/// A game's saves outlive the page (decision 0755): the saves fixture plays live in
/// `play.html`, saves at tick 10, the page stores the files in IndexedDB, and opened again the
/// page puts them back before the game starts, which lists the slot.
#[test]
fn saves_outlive_the_page() {
    let Some(pkg) = std::env::var_os("SPROUTYARD_WEB_PKG").map(|p| repo().join(p)) else {
        return missing("SPROUTYARD_WEB_PKG is not set (no WebAssembly build)");
    };
    let site = std::env::temp_dir().join(format!("sproutyard-web-saves-{}", std::process::id()));
    std::fs::create_dir_all(&site).unwrap();
    for f in ["engine_web.js", "engine_web_bg.wasm"] {
        std::fs::copy(pkg.join(f), site.join(f)).unwrap();
    }
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
    for f in ["play.html", "env.js"] {
        std::fs::copy(web.join(f), site.join(f)).unwrap();
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/saves");
    std::fs::write(site.join("game.pack"), engine_web::pack_folder(&fixture).unwrap()).unwrap();
    let port = serve(site.clone());
    let url = format!("http://127.0.0.1:{port}/play.html?pack=game.pack&scene=save-load.scene.json");
    let got = page_drawn(&url, Some("--saves"));
    let _ = std::fs::remove_dir_all(&site);
    let Some(got) = got else {
        return missing("Node with Playwright is missing (NODE_PATH)");
    };
    eprintln!("saves in the page: {got}");
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(
        got["first"],
        serde_json::json!([]),
        "a new browser profile starts empty"
    );
    assert_eq!(got["written"], serde_json::json!(["checkpoint.msave"]), "{got}");
    assert_eq!(got["restored"], serde_json::json!(["checkpoint.msave"]), "{got}");
    let slots = got["slots"]["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 1, "{got}");
    assert_eq!(slots[0]["slot"], "checkpoint");
    assert_eq!(slots[0]["label"], "Gate");
    assert_eq!(slots[0]["loads"], true);
}
