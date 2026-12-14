//! Numbers, dates and times written the way a language writes them (decision 0683, roadmap
//! L10N-2). A translated text asks for it in its placeholder: `{n,number}`, `{day,date}`,
//! `{at,time}`; the value comes from the token's argument as plain text (`1234.5`,
//! `2026-12-14`, `08:30`, or `2026-12-14T08:30`), so game state keeps plain numbers and the
//! formatting happens only at draw.
//!
//! The table covers English (United States, and `en-GB`), French, German, Spanish, Italian,
//! Portuguese (`pt` and `pt-BR`), Dutch, Polish, Czech, Russian, Ukrainian, Turkish, Swedish,
//! Japanese, Chinese, Korean, Arabic, Hebrew, Persian and Hindi, from the CLDR data for each:
//! group and decimal separators, the smallest number that is grouped, Indian grouping for
//! Hindi, Arabic-Indic digits for Arabic and Persian, the order of day, month and year, and a
//! 12-hour clock for English (United States). Dates are in the Gregorian calendar for every
//! language. A language not in the table writes like English (United States) but with
//! year-month-day dates; a value that does not parse is drawn as given.
//!
//! Ownership: plain functions over borrowed text that return a new `String`; nothing is kept.

/// How one language writes numbers, dates and times.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Style {
    group: &'static str,
    decimal: &'static str,
    /// Numbers with fewer integer digits than this are not grouped (Spanish and Polish: 5).
    min_grouped: usize,
    /// Groups of two after the first three (Hindi).
    indian: bool,
    /// The digit zero; the other nine follow it in Unicode.
    zero: char,
    date: DateOrder,
    /// Between day, month and year.
    date_sep: &'static str,
    /// Day and month with a leading zero.
    padded: bool,
    hour12: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DateOrder {
    MonthDayYear,
    DayMonthYear,
    YearMonthDay,
}

const NBSP: &str = "\u{00A0}";
const NNBSP: &str = "\u{202F}";

const US: Style = Style {
    group: ",",
    decimal: ".",
    min_grouped: 4,
    indian: false,
    zero: '0',
    date: DateOrder::MonthDayYear,
    date_sep: "/",
    padded: false,
    hour12: true,
};

/// The style of a language tag: the whole tag first (`en-GB`, `pt-BR`), then its primary
/// subtag.
fn style(language: &str) -> Style {
    let lower = language.to_ascii_lowercase().replace('_', "-");
    let primary = lower.split('-').next().unwrap_or("");
    let dmy = |group, decimal, sep| Style {
        group,
        decimal,
        min_grouped: 4,
        indian: false,
        zero: '0',
        date: DateOrder::DayMonthYear,
        date_sep: sep,
        padded: true,
        hour12: false,
    };
    match lower.as_str() {
        "en-gb" | "en-ie" | "en-au" | "en-nz" => return dmy(",", ".", "/"),
        "pt-br" => return dmy(".", ",", "/"),
        _ => {}
    }
    match primary {
        "en" => US,
        "fr" => dmy(NNBSP, ",", "/"),
        "de" | "tr" => dmy(".", ",", "."),
        "it" => dmy(".", ",", "/"),
        "pt" => dmy(NBSP, ",", "/"),
        "nl" => dmy(".", ",", "-"),
        "ru" | "uk" | "cs" => dmy(NBSP, ",", "."),
        "sv" => Style {
            date: DateOrder::YearMonthDay,
            date_sep: "-",
            ..dmy(NBSP, ",", "-")
        },
        "es" => Style {
            min_grouped: 5,
            ..dmy(".", ",", "/")
        },
        "pl" => Style {
            min_grouped: 5,
            ..dmy(NBSP, ",", ".")
        },
        "he" => Style {
            padded: false,
            ..dmy(",", ".", ".")
        },
        "ar" => Style {
            zero: '\u{0660}',
            padded: false,
            ..dmy("\u{066C}", "\u{066B}", "/")
        },
        "fa" => Style {
            zero: '\u{06F0}',
            date: DateOrder::YearMonthDay,
            ..dmy("\u{066C}", "\u{066B}", "/")
        },
        "hi" => Style {
            indian: true,
            padded: false,
            hour12: true,
            ..dmy(",", ".", "/")
        },
        "ja" | "zh" => Style {
            date: DateOrder::YearMonthDay,
            date_sep: "/",
            padded: primary == "ja",
            hour12: false,
            ..US
        },
        "ko" => Style {
            date: DateOrder::YearMonthDay,
            date_sep: ". ",
            padded: false,
            hour12: false,
            ..US
        },
        _ => Style {
            date: DateOrder::YearMonthDay,
            date_sep: "-",
            padded: true,
            hour12: false,
            ..US
        },
    }
}

/// Formats `value` as placeholder format `kind` (`number`, `date`, `time`) asks; `None` for an
/// unknown kind.
pub fn format(language: &str, kind: &str, value: &str) -> Option<String> {
    let s = style(language);
    let v = value.trim();
    Some(match kind {
        "number" => number(&s, v).unwrap_or_else(|| value.to_string()),
        "date" => date(&s, v).unwrap_or_else(|| value.to_string()),
        "time" => time(&s, v).unwrap_or_else(|| value.to_string()),
        _ => return None,
    })
}

/// True for a format a placeholder may name.
pub fn known(kind: &str) -> bool {
    matches!(kind, "number" | "date" | "time")
}

/// The digits of `ascii` in the style's digits.
fn digits(s: &Style, ascii: &str) -> String {
    ascii
        .chars()
        .map(|c| match c.to_digit(10) {
            Some(d) => char::from_u32(s.zero as u32 + d).unwrap_or(c),
            None => c,
        })
        .collect()
}

/// A decimal number as written (`-1234.50`): sign, grouped integer digits, the decimal sign
/// and the fraction digits as given.
fn number(s: &Style, v: &str) -> Option<String> {
    let (sign, rest) = match v.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", v.strip_prefix('+').unwrap_or(v)),
    };
    let (int, frac) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let plain = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if !plain(int) || frac.is_some_and(|f| !plain(f)) {
        return None;
    }
    let mut out = String::with_capacity(v.len() + 8);
    out.push_str(sign);
    out.push_str(&group(s, int));
    if let Some(f) = frac {
        out.push_str(s.decimal);
        out.push_str(&digits(s, f));
    }
    Some(out)
}

/// The integer digits with the style's group sign: every three from the right, or for Indian
/// grouping three and then every two.
fn group(s: &Style, int: &str) -> String {
    if int.len() < s.min_grouped {
        return digits(s, int);
    }
    let mut groups: Vec<&str> = Vec::new();
    let mut end = int.len();
    let mut size = 3;
    while end > size {
        groups.push(&int[end - size..end]);
        end -= size;
        if s.indian {
            size = 2;
        }
    }
    groups.push(&int[..end]);
    groups.reverse();
    digits(s, &groups.join(s.group))
}

/// `YYYY-MM-DD` (anything after the day, such as a time, is ignored).
fn date(s: &Style, v: &str) -> Option<String> {
    let day_part = v.split(['T', ' ']).next()?;
    let mut parts = day_part.split('-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    let (yn, mn, dn): (u32, u32, u32) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    if y.len() != 4 || !(1..=12).contains(&mn) || !(1..=31).contains(&dn) || parts.next().is_some() {
        return None;
    }
    let two = |n: u32| {
        if s.padded {
            format!("{n:02}")
        } else {
            n.to_string()
        }
    };
    let (dd, mm, yy) = (two(dn), two(mn), yn.to_string());
    let parts = match s.date {
        DateOrder::MonthDayYear => [mm, dd, yy],
        DateOrder::DayMonthYear => [dd, mm, yy],
        DateOrder::YearMonthDay => [yy, mm, dd],
    };
    let mut out = parts.join(s.date_sep);
    if s.date_sep == ". " {
        // Korean ends a date with its separator: 2026. 12. 14.
        out.push('.');
    }
    Some(digits(s, &out))
}

/// `HH:MM`, alone or after a date and `T`.
fn time(s: &Style, v: &str) -> Option<String> {
    let t = v.rsplit(['T', ' ']).next()?;
    let (h, m) = t.split_once(':')?;
    let m = m.get(..2)?;
    let (hn, mn): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    if hn > 23 || mn > 59 {
        return None;
    }
    let out = if s.hour12 {
        let (h12, half) = (
            if hn % 12 == 0 { 12 } else { hn % 12 },
            if hn < 12 { "AM" } else { "PM" },
        );
        format!("{h12}:{mn:02}\u{202F}{half}")
    } else {
        format!("{hn:02}:{mn:02}")
    };
    Some(digits(s, &out))
}

#[cfg(test)]
mod tests {
    use super::format;

    fn f(lang: &str, kind: &str, v: &str) -> String {
        format(lang, kind, v).unwrap()
    }

    #[test]
    fn numbers_follow_each_language() {
        assert_eq!(f("en", "number", "1234567.5"), "1,234,567.5");
        assert_eq!(f("en", "number", "-950"), "-950");
        assert_eq!(f("fr", "number", "1234567.25"), "1\u{202F}234\u{202F}567,25");
        assert_eq!(f("de", "number", "1234567"), "1.234.567");
        assert_eq!(f("ru-RU", "number", "22.5"), "22,5");
        assert_eq!(f("es", "number", "1234"), "1234");
        assert_eq!(f("es", "number", "12345"), "12.345");
        assert_eq!(f("hi", "number", "12345678"), "1,23,45,678");
        assert_eq!(f("ar", "number", "1234.5"), "١٬٢٣٤٫٥");
        assert_eq!(f("fa", "number", "42"), "۴۲");
        assert_eq!(f("ja", "number", "1000000"), "1,000,000");
        assert_eq!(f("xx", "number", "1000"), "1,000");
        // What is not a plain decimal number is drawn as given.
        assert_eq!(f("de", "number", "1e9"), "1e9");
        assert_eq!(f("de", "number", "lots"), "lots");
        assert_eq!(format("de", "money", "1"), None);
    }

    #[test]
    fn dates_and_times_follow_each_language() {
        let d = "2026-12-04";
        assert_eq!(f("en", "date", d), "12/4/2026");
        assert_eq!(f("en-GB", "date", d), "04/12/2026");
        assert_eq!(f("de", "date", d), "04.12.2026");
        assert_eq!(f("nl", "date", d), "04-12-2026");
        assert_eq!(f("ja", "date", d), "2026/12/04");
        assert_eq!(f("zh", "date", d), "2026/12/4");
        assert_eq!(f("ko", "date", d), "2026. 12. 4.");
        assert_eq!(f("ar", "date", d), "٤/١٢/٢٠٢٦");
        assert_eq!(f("he", "date", d), "4.12.2026");
        assert_eq!(f("sv", "date", d), "2026-12-04");
        assert_eq!(f("xx", "date", "2026-12-04T09:05"), "2026-12-04");
        assert_eq!(f("de", "date", "2026-13-01"), "2026-13-01");
        assert_eq!(f("en", "time", "2026-12-04T09:05"), "9:05\u{202F}AM");
        assert_eq!(f("en", "time", "00:30"), "12:30\u{202F}AM");
        assert_eq!(f("en", "time", "13:00"), "1:00\u{202F}PM");
        assert_eq!(f("fr", "time", "21:07"), "21:07");
        assert_eq!(f("ar", "time", "21:07"), "٢١:٠٧");
    }
}
