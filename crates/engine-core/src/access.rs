//! A player's accessibility options and the numbers the checks use (decision 0688, roadmap
//! A11Y-2).
//!
//! The host puts an [`AccessOptions`] in the world from the player's settings. It is
//! presentation: never registered, saved or hashed, and no system reads it, so every option
//! gives the same state hash. The renderer reads the colour filter, the widget module reads
//! `high_contrast`. The same matrices drive the debug view an agent uses to see a scene as
//! such a player would ([`apply_filter`]), so the picture and the player agree.
//!
//! Everything else here is plain arithmetic on linear colours: WCAG contrast, the colour
//! filters, the flash counter and the colours of the high-contrast theme.

use crate::spatial::Color;
use bevy_ecs::prelude::*;

/// Kinds of colour filter, by the names settings and operations use.
pub const FILTER_NAMES: [&str; 5] = ["off", "protanopia", "deuteranopia", "tritanopia", "greyscale"];

/// A colour filter. For a player it corrects: the colours a person with this kind of colour
/// blindness cannot tell apart are shifted into ones they can. As a debug view it simulates:
/// the picture as such a person sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorFilter {
    #[default]
    Off,
    /// No red cones.
    Protanopia,
    /// No green cones.
    Deuteranopia,
    /// No blue cones.
    Tritanopia,
    /// Luminance only (the same for a player and for the debug view).
    Greyscale,
}

/// A 3x3 matrix on linear RGB, row by row.
pub type Matrix = [[f32; 3]; 3];

const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

// Machado, Oliveira and Fernandes (2009), full severity, for linear RGB.
const PROTAN: Matrix = [
    [0.152_286, 1.052_583, -0.204_868],
    [0.114_503, 0.786_281, 0.099_216],
    [-0.003_882, -0.048_116, 1.051_998],
];
const DEUTAN: Matrix = [
    [0.367_322, 0.860_646, -0.227_968],
    [0.280_085, 0.672_501, 0.047_413],
    [-0.011_820, 0.042_940, 0.968_881],
];
const TRITAN: Matrix = [
    [1.255_528, -0.076_749, -0.178_779],
    [-0.078_411, 0.930_809, 0.147_602],
    [0.004_733, 0.691_367, 0.303_900],
];
const GREY: Matrix = [
    [0.2126, 0.7152, 0.0722],
    [0.2126, 0.7152, 0.0722],
    [0.2126, 0.7152, 0.0722],
];
// Where the error of a simulation is sent so that it can be seen: red and green error into
// the other two channels, blue error into red and green.
const SHIFT_RG: Matrix = [[0.0, 0.0, 0.0], [0.7, 1.0, 0.0], [0.7, 0.0, 1.0]];
const SHIFT_B: Matrix = [[1.0, 0.0, 0.7], [0.0, 1.0, 0.7], [0.0, 0.0, 0.0]];

fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

impl ColorFilter {
    /// The filter a name in [`FILTER_NAMES`] stands for.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "off" | "" => Self::Off,
            "protanopia" => Self::Protanopia,
            "deuteranopia" => Self::Deuteranopia,
            "tritanopia" => Self::Tritanopia,
            "greyscale" => Self::Greyscale,
            _ => return None,
        })
    }

    /// Its name in [`FILTER_NAMES`].
    pub fn name(self) -> &'static str {
        FILTER_NAMES[self as usize]
    }

    /// The matrix on linear RGB: the simulation of this kind of colour vision, or (not
    /// `simulate`) the correction that moves what it loses into channels it keeps.
    pub fn matrix(self, simulate: bool) -> Matrix {
        let (sim, shift) = match self {
            Self::Off => return IDENTITY,
            Self::Greyscale => return GREY,
            Self::Protanopia => (&PROTAN, &SHIFT_RG),
            Self::Deuteranopia => (&DEUTAN, &SHIFT_RG),
            Self::Tritanopia => (&TRITAN, &SHIFT_B),
        };
        if simulate {
            return *sim;
        }
        // c + shift * (c - sim * c) = (I + shift * (I - sim)) * c
        let mut err = IDENTITY;
        for (i, row) in err.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v -= sim[i][j];
            }
        }
        let s = mul(shift, &err);
        let mut m = IDENTITY;
        for (i, row) in m.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += s[i][j];
            }
        }
        m
    }
}

/// What the local player chose (settings `a11y.*`). The defaults change nothing.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct AccessOptions {
    pub filter: ColorFilter,
    /// Draw the filter as a simulation (the agent's debug view) instead of a correction.
    pub simulate: bool,
    /// Widget panels draw in the high-contrast colours ([`HIGH_CONTRAST`]).
    pub high_contrast: bool,
    /// Share of a screen shake the player wants, 0 to 1.
    pub shake: f32,
    /// Share of a flash the player wants, 0 to 1.
    pub flashes: f32,
    /// Less motion in menus and transitions.
    pub reduce_motion: bool,
}

impl Default for AccessOptions {
    fn default() -> Self {
        Self {
            filter: ColorFilter::Off,
            simulate: false,
            high_contrast: false,
            shake: 1.0,
            flashes: 1.0,
            reduce_motion: false,
        }
    }
}

impl AccessOptions {
    /// True when every option is at its default (the host then leaves the resource out).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The filter matrix to draw with, `None` when there is no filter.
    pub fn filter_matrix(&self) -> Option<Matrix> {
        (self.filter != ColorFilter::Off).then(|| self.filter.matrix(self.simulate))
    }
}

/// The colours of the high-contrast widget theme: every text on every fill is at least 7 to 1.
pub struct HighContrast {
    pub background: Color,
    pub text: Color,
    pub widget: Color,
    pub hover: Color,
    pub accent: Color,
    pub focus: Color,
    pub focus_width: f32,
}

const fn rgb(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

pub const HIGH_CONTRAST: HighContrast = HighContrast {
    background: rgb(0.0, 0.0, 0.0),
    text: rgb(1.0, 1.0, 1.0),
    widget: rgb(0.0, 0.0, 0.0),
    hover: rgb(0.08, 0.08, 0.08),
    accent: rgb(0.0, 0.04, 0.95),
    focus: rgb(1.0, 0.9, 0.0),
    focus_width: 0.2,
};

/// Relative luminance of a linear colour (WCAG 2), 0 to 1.
pub fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// WCAG 2 contrast ratio of two relative luminances, 1 to 21.
pub fn contrast_ratio(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// The least contrast text needs: 4.5 to 1, or 3 to 1 from `LARGE_TEXT_PX` (WCAG 2).
pub fn text_contrast_needed(px: f32) -> f32 {
    if px >= LARGE_TEXT_PX { 3.0 } else { 4.5 }
}

/// Text this tall (pixels of a line) counts as large for contrast: 24 CSS pixels.
pub const LARGE_TEXT_PX: f32 = 24.0;

/// Linear RGB (0 to 1) to an 8-bit sRGB value.
fn encode(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// An 8-bit sRGB value to linear (0 to 1).
fn decode(b: u8) -> f32 {
    let s = f32::from(b) / 255.0;
    if s <= 0.040_45 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// `c` through `m`, in linear light.
pub fn transform(m: &Matrix, c: [f32; 3]) -> [f32; 3] {
    let row = |r: &[f32; 3]| (r[0] * c[0] + r[1] * c[1] + r[2] * c[2]).clamp(0.0, 1.0);
    [row(&m[0]), row(&m[1]), row(&m[2])]
}

/// Applies `m` to RGBA8 pixels (sRGB, as a screenshot holds them) in place. This is the debug
/// view over a picture; the renderer does the same in its post pass.
pub fn apply_filter(rgba: &mut [u8], m: &Matrix) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let out = transform(m, [decode(px[0]), decode(px[1]), decode(px[2])]);
        px[0] = encode(out[0]);
        px[1] = encode(out[1]);
        px[2] = encode(out[2]);
    }
}

/// True when two colours differ in hue alone: they look different to most people, but are
/// nearly the same to someone with `filter` (distance in sRGB under 0.08, against over 0.2
/// without it) and have almost the same lightness (contrast under 1.5 to 1).
pub fn told_apart_by_colour_only(a: [f32; 3], b: [f32; 3], filter: ColorFilter) -> bool {
    let enc = |c: [f32; 3]| c.map(|v| f32::from(encode(v)) / 255.0);
    let dist = |x: [f32; 3], y: [f32; 3]| {
        let (x, y) = (enc(x), enc(y));
        ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2)).sqrt()
    };
    let m = filter.matrix(true);
    dist(a, b) > 0.2
        && dist(transform(&m, a), transform(&m, b)) < 0.08
        && contrast_ratio(luminance(a), luminance(b)) < 1.5
}

/// The most flashes in any one second of a run, from the mean relative luminance of each
/// frame (`fps` frames a second). A flash is a change of at least `delta` (0.1 by the
/// guidelines) in one direction and one of at least `delta` back, with the darker
/// side under 0.8. More than three in a second fails the guideline (WCAG 2.3.1).
pub fn max_flashes_per_second(lum: &[f32], fps: f32, delta: f32) -> u32 {
    let Some(&first) = lum.first() else { return 0 };
    let mut ends: Vec<usize> = Vec::new();
    let (mut dir, mut anchor) = (0i8, first);
    for (i, &l) in lum.iter().enumerate().skip(1) {
        let d = l - anchor;
        if d.abs() >= delta {
            let now = if d > 0.0 { 1 } else { -1 };
            if anchor.min(l) < 0.8 {
                ends.push(i);
            }
            dir = now;
            anchor = l;
        } else if (dir > 0 && l > anchor) || (dir < 0 && l < anchor) {
            // The same swing carries on: its far end moves with it.
            anchor = l;
        }
    }
    // Each change after the first has the opposite sign of the one before, and two make a flash.
    let span = fps.max(1.0) as usize;
    (0..ends.len())
        .map(|j| ends[j..].iter().take_while(|&&e| e < ends[j] + span).count() as u32 / 2)
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_changes_nothing_and_off_is_the_identity() {
        assert!(AccessOptions::default().is_default());
        assert_eq!(AccessOptions::default().filter_matrix(), None);
        assert_eq!(ColorFilter::Off.matrix(false), IDENTITY);
    }

    #[test]
    fn names_round_trip() {
        for n in FILTER_NAMES {
            assert_eq!(ColorFilter::from_name(n).map(ColorFilter::name), Some(n));
        }
        assert_eq!(ColorFilter::from_name("sepia"), None);
    }

    #[test]
    fn simulations_keep_white_and_grey() {
        for f in [
            ColorFilter::Protanopia,
            ColorFilter::Deuteranopia,
            ColorFilter::Tritanopia,
        ] {
            let m = f.matrix(true);
            for v in [1.0, 0.5, 0.18] {
                let out = transform(&m, [v; 3]);
                assert!(
                    out.iter().all(|c| (c - v).abs() < 0.01),
                    "{f:?} moved a grey {v}: {out:?}"
                );
            }
        }
    }

    #[test]
    fn a_red_and_a_green_of_one_lightness_meet_under_deuteranopia_and_not_as_corrected() {
        let (red, green) = ([0.5, 0.1, 0.1], [0.12, 0.26, 0.1]);
        let l = |c: [f32; 3]| luminance(c);
        assert!(contrast_ratio(l(red), l(green)) < 1.5);
        assert!(told_apart_by_colour_only(red, green, ColorFilter::Deuteranopia));
        assert!(!told_apart_by_colour_only(red, green, ColorFilter::Tritanopia));
        assert!(!told_apart_by_colour_only(
            red,
            [0.0, 0.0, 1.0],
            ColorFilter::Deuteranopia
        ));
        // Corrected, the two are further apart than simulated.
        let m = ColorFilter::Deuteranopia.matrix(false);
        let d = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>();
        let sim = ColorFilter::Deuteranopia.matrix(true);
        assert!(
            d(transform(&m, red), transform(&m, green)) > d(transform(&sim, red), transform(&sim, green))
        );
    }

    #[test]
    fn a_picture_is_filtered_as_a_colour_is() {
        let mut px = [255, 0, 0, 255, 90, 90, 90, 255];
        apply_filter(&mut px, &ColorFilter::Greyscale.matrix(false));
        assert_eq!(px[0], px[1]);
        assert_eq!(px[1], px[2]);
        assert_eq!(&px[4..7], &[90, 90, 90], "a grey stays");
        assert_eq!(px[3], 255);
    }

    #[test]
    fn contrast_follows_wcag() {
        assert!((contrast_ratio(1.0, 0.0) - 21.0).abs() < 1e-4);
        assert_eq!(text_contrast_needed(16.0), 4.5);
        assert_eq!(text_contrast_needed(24.0), 3.0);
    }

    #[test]
    fn the_high_contrast_theme_reads_at_seven_to_one() {
        let h = &HIGH_CONTRAST;
        let l = |c: &Color| luminance([c.r, c.g, c.b]);
        for fill in [&h.background, &h.widget, &h.hover, &h.accent] {
            assert!(contrast_ratio(l(&h.text), l(fill)) >= 7.0);
        }
        assert!(contrast_ratio(l(&h.focus), l(&h.background)) >= 7.0);
    }

    fn square_wave(frames: usize, half: usize, lo: f32, hi: f32) -> Vec<f32> {
        (0..frames)
            .map(|i| if (i / half).is_multiple_of(2) { lo } else { hi })
            .collect()
    }

    #[test]
    fn four_flashes_a_second_fail_and_two_do_not() {
        // 60 frames a second: a change every 7 frames is about 8.6 changes, 4.3 flashes.
        let fast = square_wave(120, 7, 0.1, 0.6);
        assert!(max_flashes_per_second(&fast, 60.0, 0.1) > 3);
        let slow = square_wave(120, 15, 0.1, 0.6);
        assert!(max_flashes_per_second(&slow, 60.0, 0.1) <= 2);
    }

    #[test]
    fn small_changes_and_bright_frames_are_not_flashes() {
        let faint = square_wave(120, 3, 0.40, 0.45);
        assert_eq!(max_flashes_per_second(&faint, 60.0, 0.1), 0);
        let bright = square_wave(120, 3, 0.85, 0.99);
        assert_eq!(max_flashes_per_second(&bright, 60.0, 0.1), 0);
        assert_eq!(max_flashes_per_second(&[], 60.0, 0.1), 0);
    }

    #[test]
    fn a_correction_leaves_greys_and_luminance_counts_every_channel() {
        for f in [
            ColorFilter::Protanopia,
            ColorFilter::Deuteranopia,
            ColorFilter::Tritanopia,
        ] {
            let out = transform(&f.matrix(false), [0.5; 3]);
            assert!(out.iter().all(|c| (c - 0.5).abs() < 0.02), "{f:?}: {out:?}");
        }
        assert!((luminance([1.0; 3]) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_swing_in_steps_is_measured_from_its_far_end() {
        // Up 0.15, on up a little, then back 0.11: one flash, although the way back ends
        // less than 0.1 from where the first step did. The same mirrored.
        assert_eq!(max_flashes_per_second(&[0.1, 0.25, 0.30, 0.19], 60.0, 0.1), 1);
        assert_eq!(max_flashes_per_second(&[0.6, 0.45, 0.40, 0.51], 60.0, 0.1), 1);
    }

    #[test]
    fn a_correction_adds_the_shifted_error() {
        let c = [0.6, 0.2, 0.4];
        let filter = ColorFilter::Deuteranopia;
        let seen = transform(&filter.matrix(true), c);
        let lost = [c[0] - seen[0], c[1] - seen[1], c[2] - seen[2]];
        let moved = transform(&SHIFT_RG, lost);
        let out = transform(&filter.matrix(false), c);
        for i in 0..3 {
            assert!((out[i] - (c[i] + moved[i])).abs() < 1e-5, "{out:?}");
        }
    }

    #[test]
    fn a_swing_back_ends_where_it_turned() {
        // Part of the way back is not the swing carrying on: the far end stays.
        assert_eq!(max_flashes_per_second(&[0.1, 0.25, 0.20, 0.14], 60.0, 0.1), 1);
        assert_eq!(max_flashes_per_second(&[0.6, 0.45, 0.50, 0.56], 60.0, 0.1), 1);
    }

    #[test]
    fn a_darker_side_of_exactly_0_8_and_changes_a_second_apart_do_not_count() {
        assert_eq!(max_flashes_per_second(&[0.8, 0.95, 0.8], 60.0, 0.1), 0);
        // Changes at frame 1 and frame 61 are not within one second of 60 frames.
        let mut lum = vec![0.6; 62];
        lum[0] = 0.1;
        lum[61] = 0.1;
        assert_eq!(max_flashes_per_second(&lum, 60.0, 0.1), 0);
        lum[60] = 0.1;
        assert_eq!(max_flashes_per_second(&lum, 60.0, 0.1), 1);
    }
}
