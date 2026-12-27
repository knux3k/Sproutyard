//! Links the NDK's shared C++ runtime on Android. The C++ parts of the engine (the sound
//! backend, compiled by the `cc` crate) call into it, but nothing else names it, and an
//! unnamed `libc++_shared.so` is never loaded: the app then stops at start with
//! "cannot locate symbol __gxx_personality_v0". The package target ships the library beside
//! this one (decision 0592).
//!
//! Also lines the library's segments up for 16 KB memory pages, which newer devices use and
//! Google Play requires (decision 0991). NDK r28 does that by itself, r27 and older do not.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        println!("cargo:rustc-link-lib=c++_shared");
        println!("cargo:rustc-cdylib-link-arg=-Wl,-z,max-page-size=16384");
        println!("cargo:rustc-cdylib-link-arg=-Wl,-z,common-page-size=16384");
    }
}
