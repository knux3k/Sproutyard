//! Links the NDK's shared C++ runtime on Android. The C++ parts of the engine (the sound
//! backend, compiled by the `cc` crate) call into it, but nothing else names it, and an
//! unnamed `libc++_shared.so` is never loaded: the app then stops at start with
//! "cannot locate symbol __gxx_personality_v0". The package target ships the library beside
//! this one (decision 0592).

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        println!("cargo:rustc-link-lib=c++_shared");
    }
}
