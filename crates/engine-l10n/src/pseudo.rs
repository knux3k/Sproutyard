//! The pseudo language (decision 0681): every base text with its letters swapped for accented
//! ones, made 40% longer and put in brackets, so a look at the game shows at once which text
//! was typed in directly (no accents) and which would be cut off (a bracket missing).
//! Tokens and placeholders (`{n}`, `{bind:jump}`) are kept as they are.

use crate::table::{Entry, Table};

/// The tag of the pseudo language (the private-use tag CLDR sets aside for it).
pub const LANGUAGE: &str = "qps";
/// How much longer a pseudo text is than its source, in percent.
pub const GROWTH_PERCENT: usize = 40;

/// An accented letter for each ASCII letter that has one in Latin-1, the range every built-in
/// font holds, so the pseudo language never shows a box for a missing glyph.
fn accent(c: char) -> char {
    match c {
        'a' => 'å',
        'c' => 'ç',
        'e' => 'é',
        'i' => 'î',
        'n' => 'ñ',
        'o' => 'ö',
        'u' => 'ü',
        'y' => 'ý',
        'A' => 'Å',
        'C' => 'Ç',
        'E' => 'É',
        'I' => 'Î',
        'N' => 'Ñ',
        'O' => 'Ö',
        'U' => 'Ü',
        'Y' => 'Ý',
        other => other,
    }
}

/// One text in the pseudo language.
pub fn pseudo_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2 + 8);
    out.push('[');
    let mut shown = 0usize;
    let mut rest = text;
    while !rest.is_empty() {
        // A token or placeholder is kept whole; its own length is not grown.
        if rest.starts_with('{')
            && let Some(end) = engine_core::strings::closing(&rest[1..])
        {
            out.push_str(&rest[..end + 2]);
            rest = &rest[end + 2..];
            continue;
        }
        let Some(c) = rest.chars().next() else { break };
        out.push(accent(c));
        shown += 1;
        rest = &rest[c.len_utf8()..];
    }
    // Rounded up, so even a one-letter text grows.
    let extra = (shown * GROWTH_PERCENT).div_ceil(100);
    for i in 0..extra {
        out.push(if i % 2 == 0 { '~' } else { '·' });
    }
    out.push(']');
    out
}

/// The pseudo table of `base`: every entry, every form, made pseudo.
pub fn pseudo_table(base: &Table) -> Table {
    let mut t = Table::new(LANGUAGE);
    for (key, e) in &base.entries {
        let entry = Entry {
            text: pseudo_text(&e.text),
            count: e.count.clone(),
            forms: e.forms.iter().map(|(p, f)| (*p, pseudo_text(f))).collect(),
            note: String::new(),
            max_chars: 0,
            draft: true,
        };
        t.entries.insert(key.clone(), entry);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pseudo_text_keeps_tokens_and_grows_by_forty_percent() {
        assert_eq!(pseudo_text("Start"), "[Stårt~·]");
        assert_eq!(pseudo_text("{n} coins"), "[{n} çöîñs~·~]");
        assert_eq!(pseudo_text("Press {bind:jump}"), "[Préss {bind:jump}~·~]");
        let grown = pseudo_text("Continue the game");
        assert!(grown.chars().count() as f32 >= 17.0 * 1.4, "{grown}");
    }
}
