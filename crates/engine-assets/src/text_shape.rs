//! Shaped text (decision 0682, roadmap L10N-2): scripts whose letters join (Arabic), that run
//! right to left (Arabic, Hebrew) or that are written without spaces (Chinese, Japanese).
//!
//! The steps follow the Unicode algorithms in their usual order. Per paragraph: the
//! bidirectional algorithm (UAX #9, crate `unicode-bidi`) gives each character a level; the
//! text is cut into runs of one level, one font of the chain and one script, and each run is
//! shaped by `rustybuzz` (HarfBuzz's shaping in safe Rust, on the same `ttf-parser` as the
//! rest of this module). Lines break at the opportunities of UAX #14 (`unicode-linebreak`),
//! measured in logical order; each line is then put in visual order (UAX #9, rule L2) and its
//! glyphs placed. Glyphs are baked by id, one at a time ([`Fonts::shaped_glyph`]).
//!
//! Ownership: everything here borrows the parent's `Fonts` mutably and returns a plain
//! [`TextLayout`]; the `rustybuzz::Face` of a run borrows the font's bytes only while that run
//! is shaped, so no struct ever holds a pointer into `Fonts`. A finished layout is kept in the
//! parent's cache by value.

use super::*;
use unicode_bidi::BidiInfo;
use unicode_script::{Script, UnicodeScript};

/// What a shaped layout depends on: the text, the fonts and the parameters (floats by bits,
/// so the key can be hashed).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct LayoutKey {
    text: String,
    chain: Vec<FaceId>,
    params: [u32; 4],
    wrap: bool,
    align: u8,
}

/// Whether `text` needs this path: a character at or past U+0590 (Hebrew) outside the blocks
/// of Latin, Greek and Cyrillic extensions and of punctuation and symbols, or a bidirectional
/// control. Text that does not is laid out exactly as before this path existed.
pub(super) fn needs_shaping(text: &str) -> bool {
    text.chars().any(|c| {
        let u = c as u32;
        if u < 0x0590 {
            return false;
        }
        match u {
            // Marks of direction and the embedding, override and isolate controls.
            0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069 => true,
            // Phonetic and Latin and Greek extensions (to U+1FFF); punctuation, symbols, arrows,
            // shapes (from U+2000).
            0x1D00..=0x2BFF => false,
            // Latin extensions C, D and E, Cyrillic extensions, Latin ligatures.
            0x2C60..=0x2C7F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F | 0xA720..=0xA7FF | 0xAB30..=0xAB6F => false,
            0xFB00..=0xFB06 => false,
            // The pad prompt pictures (decision 0757).
            0xE000..=0xE0FF => false,
            _ => true,
        }
    })
}

/// Scripts whose glyphs are baked at [`DENSE_BAKE_PX`]: those with thousands of characters.
fn dense(script: Script) -> bool {
    matches!(
        script,
        Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul | Script::Bopomofo | Script::Yi
    )
}

/// Characters that take the script and font of the run they are in rather than starting one.
fn neutral(script: Script) -> bool {
    matches!(script, Script::Common | Script::Inherited | Script::Unknown)
}

/// Characters with no look of their own: joiners, marks of direction, variation selectors.
fn ignorable(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD | 0x034F | 0x061C | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F
            | 0xFE00..=0xFE0F | 0xFEFF
    )
}

/// One shaped glyph in a paragraph.
#[derive(Debug, Clone, Copy)]
struct Item {
    /// None: the box for a character no font has.
    face: Option<FaceId>,
    gid: u16,
    /// Index of the first character of its cluster, counted in chars from the text's start.
    cluster: usize,
    /// In pixels: the advance, and the offset of the glyph from the pen (y up).
    advance: f32,
    dx: f32,
    dy: f32,
    dense: bool,
}

/// A run to shape: characters `start..end` (byte offsets in the paragraph) of one level,
/// font and script.
struct Run {
    start: usize,
    end: usize,
    rtl: bool,
    face: Option<FaceId>,
    script: Script,
}

impl Fonts {
    /// Whether font `face` maps `c` to a glyph.
    fn has(&self, face: FaceId, c: char) -> bool {
        self.faces
            .get(face.0 as usize)
            .is_some_and(|f| f.raster.lookup_glyph_index(c) != 0)
    }

    pub(super) fn layout_shaped(&mut self, text: &str, chain: &[FaceId], p: &TextParams) -> TextLayout {
        let key = LayoutKey {
            text: text.to_string(),
            chain: chain.to_vec(),
            params: [p.size.to_bits(), p.width.to_bits(), p.line_height.to_bits(), 0],
            wrap: p.wrap,
            align: p.align as u8,
        };
        if let Some(hit) = self.cache.get(&key) {
            let hit = hit.clone();
            self.touch(&hit, chain);
            return hit;
        }
        let out = self.shape_text(text, chain, p);
        if out.unbaked == 0 {
            if self.cache.len() >= LAYOUT_CACHE_LIMIT {
                self.cache.clear();
            }
            self.cache.insert(key, out.clone());
        }
        out
    }

    /// Marks the glyphs of a cached layout as drawn in this frame, so a repack keeps them.
    fn touch(&mut self, layout: &TextLayout, chain: &[FaceId]) {
        let frame = self.frame;
        for gid in &layout.ids {
            for face in chain {
                if let Some(g) = self.shaped.get_mut(&(*face, *gid)) {
                    g.used = frame;
                }
            }
        }
    }

    fn shape_text(&mut self, text: &str, chain: &[FaceId], p: &TextParams) -> TextLayout {
        let mut out = TextLayout::default();
        let Some(primary) = chain.first().and_then(|id| self.faces.get(id.0 as usize)) else {
            return out;
        };
        let size = p.size.max(0.0);
        let spacing = if p.line_height > 0.0 { p.line_height } else { 1.0 };
        let line_advance = (primary.ascent - primary.descent + primary.line_gap) * size * spacing;
        let ascent = primary.ascent * size;
        let wrap_at = if p.wrap && p.width > 0.0 {
            p.width
        } else {
            f32::INFINITY
        };
        out.ascent = ascent;

        // Lines of every paragraph, each with the visual order of its glyphs.
        let mut placed: Vec<(Line, Vec<Item>, bool)> = Vec::new();
        let mut char_base = 0usize;
        for para in text.split('\n') {
            self.paragraph(para, char_base, chain, size, wrap_at, &mut out, &mut placed);
            char_base += para.chars().count() + 1;
        }

        out.width = placed.iter().fold(0.0f32, |m, (l, _, _)| m.max(l.width));
        out.height = line_advance * placed.len() as f32;
        let frame = if p.width > 0.0 { p.width } else { out.width };
        for (k, (line, items, rtl)) in placed.iter().enumerate() {
            // Left and Right are the start and the end of the paragraph's direction.
            let shift = match (p.align, rtl) {
                (Align::Left, false) | (Align::Right, true) => 0.0,
                (Align::Center, _) => (frame - line.width) * 0.5,
                (Align::Left, true) | (Align::Right, false) => frame - line.width,
            };
            let mut pen = shift.round();
            let baseline = (ascent + line_advance * k as f32).round();
            for it in items {
                let (quad, gid) = match it.face {
                    Some(face) => {
                        let g = self.shaped_glyph(face, it.gid, it.dense);
                        if g.ink && g.quad.is_none() {
                            out.unbaked += 1;
                        }
                        (g.quad, it.gid)
                    }
                    None => (self.tofu.quad, 0),
                };
                if let Some(q) = quad {
                    let (x, y) = (pen + it.dx, baseline - it.dy);
                    out.ids.push(gid);
                    out.glyphs.push(PlacedGlyph {
                        rect: [
                            x + q.rect[0] * size,
                            y - q.rect[3] * size,
                            x + q.rect[2] * size,
                            y - q.rect[1] * size,
                        ],
                        texels: [
                            q.texels[0] as f32,
                            q.texels[1] as f32,
                            (q.texels[0] + q.texels[2]) as f32,
                            (q.texels[1] + q.texels[3]) as f32,
                        ],
                    });
                }
                pen += it.advance;
            }
        }
        out.lines = placed.into_iter().map(|(l, _, _)| l).collect();
        out
    }

    /// Shapes one paragraph (no `\n` in it; its first character is number `char_base` of the
    /// text), breaks it into lines and appends each line with its glyphs in visual order.
    #[allow(clippy::too_many_arguments)]
    fn paragraph(
        &mut self,
        para: &str,
        char_base: usize,
        chain: &[FaceId],
        size: f32,
        wrap_at: f32,
        out: &mut TextLayout,
        placed: &mut Vec<(Line, Vec<Item>, bool)>,
    ) {
        if para.is_empty() {
            placed.push((
                Line {
                    start: char_base,
                    end: char_base,
                    width: 0.0,
                },
                Vec::new(),
                false,
            ));
            return;
        }
        // Byte offset of each character, and one past the end.
        let starts: Vec<usize> = para.char_indices().map(|(i, _)| i).chain([para.len()]).collect();
        let char_at = |byte: usize| starts.partition_point(|s| *s < byte);
        let count = starts.len() - 1;
        let bidi = BidiInfo::new(para, None);
        let rtl_para = bidi.paragraphs.first().is_some_and(|p| p.level.is_rtl());

        // 1. Runs of one level, font and script.
        let mut runs: Vec<Run> = Vec::new();
        for (i, c) in para.char_indices() {
            let rtl = bidi.levels[i].is_rtl();
            let script = c.script();
            let prev = runs.last();
            // A neutral character or a mark stays in the run before it when that font has it.
            let face = match prev {
                Some(r) if r.rtl == rtl && neutral(script) && r.face.is_some_and(|f| self.has(f, c)) => {
                    r.face
                }
                _ => chain.iter().copied().find(|f| self.has(*f, c)).or_else(|| {
                    // Marks, joiners and controls no font maps go with the run before (the
                    // shaper hides what it cannot draw), else the first font.
                    if script == Script::Inherited || c.is_control() || ignorable(c) {
                        prev.and_then(|r| r.face).or(chain.first().copied())
                    } else {
                        None
                    }
                }),
            };
            match runs.last_mut() {
                Some(r)
                    if r.rtl == rtl
                        && r.face == face
                        && (neutral(script) || neutral(r.script) || r.script == script) =>
                {
                    r.end = i + c.len_utf8();
                    if neutral(r.script) {
                        r.script = script;
                    }
                }
                _ => runs.push(Run {
                    start: i,
                    end: i + c.len_utf8(),
                    rtl,
                    face,
                    script,
                }),
            }
        }

        // 2. Shape each run. Glyphs stay in the order the shaper gives (visual within the run).
        let mut items: Vec<Item> = Vec::with_capacity(para.len());
        for run in &runs {
            let piece = &para[run.start..run.end];
            let dense_run = dense(run.script);
            let Some(face) = run.face else {
                for (i, c) in piece.char_indices() {
                    let control = c.is_control() || c.is_whitespace();
                    if !control {
                        out.missing += 1;
                    }
                    items.push(Item {
                        face: None,
                        gid: 0,
                        cluster: char_base + char_at(run.start + i),
                        advance: if control { 0.0 } else { self.tofu.advance * size },
                        dx: 0.0,
                        dy: 0.0,
                        dense: false,
                    });
                }
                continue;
            };
            let Some(f) = self.faces.get(face.0 as usize) else {
                continue;
            };
            let Some(rb) = rustybuzz::Face::from_slice(&f.bytes, 0) else {
                continue;
            };
            let scale = size / f.units_per_em;
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(piece);
            buf.set_direction(if run.rtl {
                rustybuzz::Direction::RightToLeft
            } else {
                rustybuzz::Direction::LeftToRight
            });
            let tag = run.script.short_name().as_bytes();
            if let [a, b, c, d] = *tag
                && let Some(s) =
                    rustybuzz::Script::from_iso15924_tag(rustybuzz::ttf_parser::Tag::from_bytes(&[
                        a, b, c, d,
                    ]))
            {
                buf.set_script(s);
            }
            buf.guess_segment_properties();
            let shaped = rustybuzz::shape(&rb, &[], buf);
            for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                let gid = u16::try_from(info.glyph_id).unwrap_or(0);
                items.push(Item {
                    face: Some(face),
                    gid,
                    cluster: char_base + char_at(run.start + info.cluster as usize),
                    advance: pos.x_advance as f32 * scale,
                    dx: pos.x_offset as f32 * scale,
                    dy: pos.y_offset as f32 * scale,
                    dense: dense_run,
                });
            }
        }

        // 3. Lines, in logical order: each character's width is the advance of the glyphs of
        // the cluster it starts; breaks only where UAX #14 allows one, or inside a word wider
        // than the line, at a cluster's start.
        let mut width_of = vec![0.0f32; count];
        let mut cluster_start = vec![false; count];
        for it in &items {
            let k = it.cluster - char_base;
            if let Some(w) = width_of.get_mut(k) {
                *w += it.advance;
                cluster_start[k] = true;
            }
        }
        let mut may_break = vec![false; count + 1];
        for (byte, _) in unicode_linebreak::linebreaks(para) {
            may_break[char_at(byte)] = true;
        }
        let chars: Vec<char> = para.chars().collect();
        let mut lines: Vec<(usize, usize)> = Vec::new();
        let mut start = 0usize;
        let mut width = 0.0f32;
        let mut i = 0usize;
        while i < count {
            let space = chars[i].is_whitespace();
            if !space && i > start && width + width_of[i] > wrap_at {
                let at = (start + 1..=i).rev().find(|b| may_break[*b]);
                let next = at
                    .or_else(|| (start + 1..=i).rev().find(|b| cluster_start[*b]))
                    .unwrap_or(i);
                lines.push((start, next));
                start = next;
                i = next;
                width = 0.0;
                continue;
            }
            width += width_of[i];
            i += 1;
        }
        lines.push((start, count));

        // 4. Each line in visual order (trailing spaces left out), then its glyphs.
        for (s, mut e) in lines {
            while e > s && chars[e - 1].is_whitespace() {
                e -= 1;
            }
            let line = Line {
                start: char_base + s,
                end: char_base + e,
                width: width_of[s..e].iter().sum(),
            };
            let mut visual: Vec<Item> = Vec::new();
            if let Some(info) = bidi.paragraphs.first()
                && e > s
            {
                let (levels, runs) = bidi.visual_runs(info, starts[s]..starts[e]);
                for range in runs {
                    let rtl = levels.get(range.start).is_some_and(|l| l.is_rtl());
                    let (c0, c1) = (char_base + char_at(range.start), char_base + char_at(range.end));
                    let mut picked: Vec<Item> = items
                        .iter()
                        .filter(|it| (c0..c1).contains(&it.cluster))
                        .copied()
                        .collect();
                    // Stable: glyphs of one cluster keep the shaper's order.
                    if rtl {
                        picked.sort_by_key(|it| std::cmp::Reverse(it.cluster));
                    } else {
                        picked.sort_by_key(|it| it.cluster);
                    }
                    visual.extend(picked);
                }
            }
            placed.push((line, visual, rtl_para));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/l10n-scripts/scenes/fonts/library")
            .join(name)
    }

    fn params(size: f32, width: f32, wrap: bool, align: Align) -> TextParams {
        TextParams {
            size,
            width,
            wrap,
            align,
            line_height: 1.0,
        }
    }

    fn names(fonts: &Fonts, face: FaceId, l: &TextLayout) -> Vec<String> {
        l.ids
            .iter()
            .map(|g| fonts.glyph_name(face, *g).unwrap_or_else(|| format!("gid{g}")))
            .collect()
    }

    /// rustybuzz's test `item_context_001` (from HarfBuzz's own suite): the joined forms, the
    /// marks and the right-to-left order of "kitabuna" in a Noto Kufi Arabic subset.
    #[test]
    fn arabic_joins_and_runs_right_to_left_as_the_library_tests_pin() {
        let mut fonts = Fonts::new();
        let face = fonts
            .face(&fixture("kufi-subset.ttf").to_string_lossy(), Path::new("."))
            .unwrap();
        let text = "\u{0643}\u{0650}\u{062A}\u{064E}\u{0627}\u{0628}\u{064F}\u{0646}\u{064E}\u{0627}";
        let l = fonts.layout(text, &[face], &params(100.0, 0.0, false, Align::Left));
        assert_eq!(
            names(&fonts, face, &l),
            [
                "uniFE8E", "uni064E", "uniFEE8", "uni064F", "uniFE91", "uniFE8E", "uni064E", "uniFE98",
                "uni0650", "uniFEDB"
            ]
        );
        assert_eq!(l.missing, 0);
        // The advances the test pins (316 + 341 + 301 + 316 + 391 + 576 units) make the width.
        let upem = f32::from(
            ttf_parser::Face::parse(&std::fs::read(fixture("kufi-subset.ttf")).unwrap(), 0)
                .unwrap()
                .units_per_em(),
        );
        let want = 2241.0 * 100.0 / upem;
        assert!((l.width - want).abs() < 0.01, "{} vs {want}", l.width);
        // Glyphs go left to right on screen: the first is the final alef, the last the kaf.
        let xs: Vec<f32> = l.glyphs.iter().map(|g| g.rect[0]).collect();
        assert!(xs[0] < xs[9], "{xs:?}");
        // A paragraph that runs right to left aligns its start, the right edge, by default.
        let wide = fonts.layout(text, &[face], &params(100.0, 2000.0, false, Align::Left));
        let shift = wide.glyphs[0].rect[0] - l.glyphs[0].rect[0];
        assert!((shift - (2000.0 - l.width)).abs() <= 1.0, "{shift}");
    }

    /// rustybuzz's test `bugs_001`: three CJK glyphs, shaped right to left there; left to
    /// right here, the same glyphs in the opposite order.
    #[test]
    fn cjk_glyphs_match_the_library_test() {
        let mut fonts = Fonts::new();
        let face = fonts
            .face(&fixture("cjk-subset.otf").to_string_lossy(), Path::new("."))
            .unwrap();
        let l = fonts.layout(
            "\u{4F60}\u{597D}\u{FF0C}",
            &[face],
            &params(32.0, 0.0, false, Align::Left),
        );
        let gids: Vec<u16> = l.ids.clone();
        assert_eq!(gids, [1, 3, 6]);
        assert_eq!(l.missing, 0);
        // Each advance is 1000 units of a 1000-unit em.
        assert!((l.width - 96.0).abs() < 0.01, "{}", l.width);
    }

    #[test]
    fn mixed_directions_reorder_by_paragraph() {
        let mut fonts = Fonts::new();
        let chain = fonts.chain(&fixture("kufi-subset.ttf").to_string_lossy(), "", Path::new("."));
        // Arabic first in the chain, then the sans for Latin.
        assert_eq!(chain.len(), 2);
        let p = params(40.0, 0.0, false, Align::Left);
        let ltr = fonts.layout("AB \u{0643}\u{062A}\u{0628} CD", &chain, &p);
        let rtl = fonts.layout("\u{0643}\u{062A}\u{0628} AB", &chain, &p);
        let first_is_latin = |l: &TextLayout| fonts.glyph_name(chain[1], l.ids[0]).is_some_and(|n| n == "A");
        // Left to right paragraph: Latin, then the Arabic word (its last letter leftmost), then Latin.
        assert!(first_is_latin(&ltr), "{:?}", ltr.ids);
        assert_eq!(ltr.glyphs.len(), 7);
        // Right to left paragraph: the Latin word sits at the left end, in its own order.
        assert!(first_is_latin(&rtl), "{:?}", rtl.ids);
        let n = |l: &TextLayout, i: usize, face: FaceId| fonts.glyph_name(face, l.ids[i]).unwrap_or_default();
        assert_eq!(n(&rtl, 1, chain[1]), "B");
        assert_eq!(n(&rtl, 2, chain[0]), "uniFE90");
        assert_eq!(n(&rtl, 4, chain[0]), "uniFEDB");
    }

    #[test]
    fn text_without_spaces_breaks_between_characters_but_not_before_a_comma() {
        let mut fonts = Fonts::new();
        let face = fonts
            .face(&fixture("cjk-subset.otf").to_string_lossy(), Path::new("."))
            .unwrap();
        // Three ideographs of 32 px, wrapped at 70 px: the comma may not start a line, so the
        // break comes before the second character.
        let t = "\u{4F60}\u{597D}\u{FF0C}\u{4F60}";
        let l = fonts.layout(t, &[face], &params(32.0, 70.0, true, Align::Left));
        let spans: Vec<(usize, usize)> = l.lines.iter().map(|x| (x.start, x.end)).collect();
        assert_eq!(spans, [(0, 1), (1, 3), (3, 4)]);
    }

    /// Done-when line of L10N-2: a 3,000-character text, read a page a frame, draws every
    /// character and keeps the atlas inside its bound; the whole text in one frame stays inside
    /// it too (what does not fit is counted, not grown into), and the next pages draw again.
    #[test]
    fn atlas_memory_stays_bounded_for_three_thousand_characters() {
        let font = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/l10n-scripts/scenes/fonts/chinese.ttf");
        let mut fonts = Fonts::new();
        let face = fonts.face(&font.to_string_lossy(), Path::new(".")).unwrap();
        let text: String = (0x4E00u32..0xA000)
            .filter_map(char::from_u32)
            .filter(|c| fonts.has(face, *c))
            .take(3000)
            .collect();
        assert_eq!(text.chars().count(), 3000);
        let bound = (ATLAS_WIDTH * ATLAS_MAX_HEIGHT) as usize;
        let p = params(24.0, 960.0, true, Align::Left);
        let page = |k: usize| text.chars().skip(k * 300).take(300).collect::<String>();
        for k in 0..10 {
            fonts.frame();
            let l = fonts.layout(&page(k), &[face], &p);
            assert_eq!((l.missing, l.unbaked), (0, 0), "page {k}");
            assert_eq!(l.glyphs.len(), 300);
            assert!(fonts.atlas.pixels.len() <= bound);
        }
        assert!(fonts.repacks > 0, "a repack made room");
        fonts.frame();
        let all = fonts.layout(&text, &[face], &p);
        assert!(fonts.atlas.pixels.len() <= bound);
        assert_eq!(all.missing, 0);
        assert!(all.unbaked > 0 && all.glyphs.len() + all.unbaked as usize == 3000);
        // Within two frames a page draws in full again.
        fonts.frame();
        fonts.layout(&page(3), &[face], &p);
        fonts.frame();
        let again = fonts.layout(&page(3), &[face], &p);
        assert_eq!(again.unbaked, 0);
        assert!(fonts.shaped_glyphs() < 3000);
    }

    #[test]
    fn a_shaped_layout_is_shaped_once_while_it_stays_the_same() {
        let mut fonts = Fonts::new();
        let face = fonts
            .face(&fixture("cjk-subset.otf").to_string_lossy(), Path::new("."))
            .unwrap();
        let p = params(32.0, 0.0, false, Align::Left);
        let a = fonts.layout("\u{4F60}\u{597D}", &[face], &p);
        assert_eq!(fonts.cache.len(), 1);
        fonts.frame();
        let b = fonts.layout("\u{4F60}\u{597D}", &[face], &p);
        assert_eq!(a, b);
        assert_eq!(fonts.cache.len(), 1);
    }

    #[test]
    fn only_text_with_such_scripts_takes_this_path() {
        assert!(!shape::needs_shaping("Hello, wörld — Жизнь αβγ → 42° ½"));
        assert!(shape::needs_shaping("كتاب"));
        assert!(shape::needs_shaping("שלום"));
        assert!(shape::needs_shaping("你好"));
        assert!(shape::needs_shaping("a\u{200F}b"));
    }
}
