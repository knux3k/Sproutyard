//! The game's own face (SHP-3, decision 0614): icon, version and splash.
//!
//! Three optional keys under `package` in `marionette.json` name a square icon PNG, a splash PNG
//! and a version text. This module checks them when the game is read ([`check`]) and dresses the
//! package: on Windows the executable gets the icon and a version resource ([`windows`], written
//! by the pure-Rust `editpe` crate, no C tool and no `unsafe`), on Linux the package gets
//! `<game>.png` and `<game>.desktop` ([`desktop_entry`]). The manifest records the three keys
//! so the game binary reads them without this crate.
//!
//! Ownership: functions take the binary's bytes by value and give the changed bytes back; the
//! caller (`fill`) owns the buffer and writes it once.

use crate::{Game, codes};
use editpe::types::{VersionU16, VersionU32};
use editpe::{Image, VersionInfo, VersionStringTable};
use engine_core::{Diagnostic, Errors};

/// Smallest and largest side of an icon, in pixels. 256 is the largest size an `.ico` entry can
/// hold.
pub const ICON_MIN: u32 = 64;
pub const ICON_MAX: u32 = 256;

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Width and height from a PNG's header, or `None` when the bytes are not a PNG.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != PNG_MAGIC || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((w, h))
}

fn problem(what: String, fix: &str) -> Errors {
    Diagnostic::error(codes::GAME, what).fix(fix).into()
}

/// Checks the three settings against the game's files: the PNGs are among them and look right,
/// the version text is dotted numbers.
pub fn check(dir: &std::path::Path, game: &Game) -> Result<(), Errors> {
    let s = &game.settings;
    if let Some(icon) = &s.icon {
        let bytes = read(dir, game, icon, "icon")?;
        match png_size(&bytes) {
            Some((w, h)) if w == h && (ICON_MIN..=ICON_MAX).contains(&w) => {}
            Some((w, h)) => {
                return Err(problem(
                    format!(
                        "package.icon `{icon}` is {w}x{h}: it must be square, {ICON_MIN} to {ICON_MAX} pixels a side"
                    ),
                    "export the icon as a square PNG, 256x256 is best",
                ));
            }
            None => {
                return Err(problem(
                    format!("package.icon `{icon}` is not a PNG"),
                    "give a PNG file",
                ));
            }
        }
    }
    if let Some(splash) = &s.splash {
        let bytes = read(dir, game, splash, "splash")?;
        if png_size(&bytes).is_none() {
            return Err(problem(
                format!("package.splash `{splash}` is not a PNG"),
                "give a PNG file",
            ));
        }
    }
    if let Some(v) = &s.version_name
        && version_numbers(v).is_none()
    {
        return Err(problem(
            format!("package.version_name `{v}` is not dotted numbers"),
            "use one to four numbers with dots, such as `1.2.0`",
        ));
    }
    Ok(())
}

fn read(dir: &std::path::Path, game: &Game, name: &str, key: &str) -> Result<Vec<u8>, Errors> {
    if !game.files.iter().any(|f| f == name) {
        return Err(problem(
            format!("package.{key} `{name}` is not among the game's files"),
            "name a file in the game folder, relative to it, that `package.exclude` does not leave out",
        ));
    }
    std::fs::read(dir.join(name)).map_err(|e| crate::io(&dir.join(name), e))
}

/// One to four numbers split at dots, each up to 65535, padded with zeros.
pub fn version_numbers(text: &str) -> Option<[u16; 4]> {
    let mut out = [0u16; 4];
    let mut count = 0;
    for part in text.split('.') {
        *out.get_mut(count)? = part.parse().ok()?;
        count += 1;
    }
    (count > 0).then_some(out)
}

/// The version text a package shows: the setting, else the game's number as `N.0.0`, else `0.0.0`.
pub fn version_text(game: &Game) -> String {
    game.settings
        .version_name
        .clone()
        .unwrap_or_else(|| format!("{}.0.0", game.version.unwrap_or(0)))
}

/// An `.ico` file holding one PNG image of `size` pixels (Windows reads PNG entries since Vista;
/// the system scales it for the smaller places).
fn ico_of_png(png: &[u8], size: u32) -> Vec<u8> {
    let side = if size >= 256 { 0u8 } else { size as u8 };
    let mut out = Vec::with_capacity(22 + png.len());
    out.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    out.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0]);
    out.extend_from_slice(&(png.len() as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(png);
    out
}

/// The Windows executable with the game's icon and a version resource. `icon_png` is the icon
/// file's bytes, already checked by [`check`].
pub fn windows(binary: Vec<u8>, game: &Game, icon_png: Option<&[u8]>) -> Result<Vec<u8>, Errors> {
    let fail = |e: &dyn std::fmt::Display| {
        Errors::from(Diagnostic::error(
            codes::BUILD,
            format!("cannot write the icon and version into the executable: {e}"),
        ))
    };
    let mut image = Image::parse(binary).map_err(|e| fail(&e))?;
    let mut resources = image.resource_directory().cloned().unwrap_or_default();
    if let Some(png) = icon_png {
        let size = png_size(png).map_or(ICON_MAX, |s| s.0);
        resources.remove_main_icon().map_err(|e| fail(&e))?;
        resources
            .set_main_icon(ico_of_png(png, size))
            .map_err(|e| fail(&e))?;
    }
    let v = version_numbers(&version_text(game)).unwrap_or_default();
    let title = game.settings.title.clone().unwrap_or_else(|| game.name.clone());
    let packed = VersionU32 {
        major: (u32::from(v[0]) << 16) | u32::from(v[1]),
        minor: (u32::from(v[2]) << 16) | u32::from(v[3]),
    };
    let mut info = VersionInfo::default();
    info.info.file_version = packed;
    info.info.product_version = packed;
    let mut table = VersionStringTable {
        key: "040904B0".into(),
        ..Default::default()
    };
    for (k, val) in [
        ("ProductName", title.clone()),
        ("FileDescription", title),
        ("FileVersion", version_text(game)),
        ("ProductVersion", version_text(game)),
        ("OriginalFilename", format!("{}.exe", game.name)),
    ] {
        table.strings.insert(k.into(), val);
    }
    info.strings.push(table);
    // Language 0x0409 (English), code page 0x04B0 (Unicode): the pair `040904B0` above names.
    info.vars.push(VersionU16 {
        major: 0x0409,
        minor: 0x04B0,
    });
    resources.set_version_info(&info).map_err(|e| fail(&e))?;
    image.set_resource_directory(resources).map_err(|e| fail(&e))?;
    Ok(image.data().to_vec())
}

/// A desktop entry for the Linux package. The icon is named without a path: the player copies
/// both files into the usual places (README.txt says how), or a launcher reads them in place.
pub fn desktop_entry(game: &Game, bin: &str) -> String {
    let title = game.settings.title.as_deref().unwrap_or(&game.name);
    format!(
        "[Desktop Entry]\nType=Application\nName={title}\nComment={title} {}\nExec={bin}\nIcon={}\nTerminal=false\nCategories=Game;\n",
        version_text(game),
        game.name,
    )
}
