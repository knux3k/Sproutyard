//! The Android activity glue (decision 0592): the one function Android's side calls, and the
//! steps from the activity to the packaged player. Built only for Android.
//!
//! The Java side is `android.app.NativeActivity` (no Java or Kotlin code in the APK). The
//! `android-activity` crate, under winit's `android-native-activity` feature, implements the
//! C entry point `ANativeActivity_onCreate`, runs the activity's callbacks on the Java main
//! thread, and starts a thread of its own that calls `android_main` below with an
//! [`AndroidApp`]: a handle (reference counted, `Clone + Send`) to the activity's state, its
//! native window and its asset manager. Every call through that handle is a safe method; the
//! foreign calls into the NDK happen inside `android-activity` and `ndk`, which keep their own
//! `unsafe` blocks. The only `unsafe` here is the attribute that exports `android_main` under
//! its exact name.

use crate::{ERROR_FILE, MANIFEST, PACKAGE_DIR, RUNS_DIR};
use std::ffi::CString;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use winit::event_loop::EventLoop;
use winit::platform::android::EventLoopBuilderExtAndroid;
use winit::platform::android::activity::AndroidApp;

/// How long a closed game's process lives on, so that its activity is finished before it ends.
const CLOSE_TIME: Duration = Duration::from_millis(500);

/// Set once a game has closed in this process. A process-wide flag, because what it records is
/// process-wide too: winit allows one event loop for the life of the process.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// Called once by `android-activity` on its own thread when the activity starts; returning
/// ends the activity. Rust calling convention: the caller is Rust code in `android-activity`,
/// linked into this same library, which declares it as `extern "Rust" { fn android_main(app:
/// AndroidApp); }`.
//
// SAFETY: `no_mangle` is an unsafe attribute because an exported name could collide with
// another symbol of the same name in the final library, and the linker would then pick one
// silently (undefined behaviour). Safe Rust cannot export a fixed name: without the attribute
// the compiler mangles it and `android-activity` cannot find it. Invariants: no other crate in
// the library defines `android_main` (only an application crate does, and this is the only
// one in an APK), and the signature equals the one `android-activity` 0.6 declares (`fn(AndroidApp)`,
// Rust ABI), so the call is type-correct. The function itself does nothing unsafe.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    // The player reopened the game before the closed one's process ended (decision 1001): no
    // event loop can be made here, so end now and Android starts the game in a new process.
    if CLOSED.load(Ordering::SeqCst) {
        end_process();
    }
    let data = app.internal_data_path();
    if let Err(e) = start(app) {
        // An app has no console: the error goes to a file `adb shell run-as` can read, and
        // to stderr in case a log reader collects it.
        eprintln!("sproutyard: {e}");
        if let Some(d) = data {
            let _ = std::fs::write(d.join(ERROR_FILE), format!("{e}\n"));
        }
    }
    end_process_soon();
}

/// Ends the app's process shortly after the game has closed (decision 0992). Android keeps the
/// process of a closed app for its next start, but winit makes one event loop per process, so
/// that start would fail. The wait lets `android-activity` finish the activity first, which it
/// does when `android_main` returns: a process that ends with its activity open looks like a
/// crash to Android, which then may start the game again.
fn end_process_soon() {
    CLOSED.store(true, Ordering::SeqCst);
    std::thread::spawn(|| {
        std::thread::sleep(CLOSE_TIME);
        end_process();
    });
}

/// Ends the process at once, with a signal instead of `exit` (decision 1001): `exit` runs the
/// C libraries' destructors while Android's UI threads still run, which can abort on a
/// destroyed mutex and be recorded as a crash.
fn end_process() -> ! {
    // A process may always signal itself, so this does not return.
    let _ = rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL);
    std::process::exit(0)
}

/// Unpacks the package from the APK, then plays it on an event loop built from `app`.
fn start(app: AndroidApp) -> Result<(), String> {
    let data = app
        .internal_data_path()
        .ok_or("the app has no internal data folder")?;
    let _ = std::fs::remove_file(data.join(ERROR_FILE));
    engine_host::set_runs_root(data.join(RUNS_DIR));
    let dir = data.join(PACKAGE_DIR);
    let manifest = asset_text(&app, MANIFEST)?;
    crate::unpack(&dir, &manifest, |name| open_asset(&app, name))?;
    // The builder keeps a clone of the handle (a reference count) for the event loop.
    let event_loop = EventLoop::builder()
        .with_android_app(app)
        .build()
        .map_err(|e| format!("cannot start the event loop: {e}"))?;
    let engine = engine_agent::Engine::standard();
    engine_cli::phone::play(&engine, &dir, &data, event_loop)
}

/// Opens the APK asset `name` (a path under `assets/` in the APK) for streaming.
fn open_asset(app: &AndroidApp, name: &str) -> Result<impl Read + use<>, String> {
    let c = CString::new(name).map_err(|_| format!("asset name `{name}` holds a zero byte"))?;
    app.asset_manager()
        .open(&c)
        .ok_or_else(|| format!("the APK has no asset `{name}`: package the game again"))
}

/// The text of the APK asset `name`.
fn asset_text(app: &AndroidApp, name: &str) -> Result<String, String> {
    let mut text = String::new();
    open_asset(app, name)?
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read asset `{name}`: {e}"))?;
    Ok(text)
}
