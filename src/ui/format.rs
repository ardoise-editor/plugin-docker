//! Numbers and durations as the language of the interface says them.

use rust_i18n::t;

/// Whether the interface speaks French.
pub fn french() -> bool {
    rust_i18n::locale().starts_with("fr")
}

/// A number with a decimal comma in French.
fn number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    if french() {
        text.replace('.', ",")
    } else {
        text
    }
}

/// `0.0` as `0,0 %` (French) or `0.0%`.
pub fn percent(value: f64) -> String {
    let n = number(value, 1);
    if french() {
        format!("{n} %")
    } else {
        format!("{n}%")
    }
}

/// `24.91MiB`, `613MB`, `1.2GB` as the size a person reads: `25 Mo` in
/// French, `25 MB` otherwise. What is not a size is left as it is.
pub fn size(text: &str) -> String {
    let text = text.trim();
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let Ok(value) = digits.parse::<f64>() else {
        return text.to_string();
    };
    let (unit, french_unit) = match unit.trim() {
        "B" => ("B", "o"),
        "kB" | "KB" | "KiB" => ("kB", "ko"),
        "MB" | "MiB" => ("MB", "Mo"),
        "GB" | "GiB" => ("GB", "Go"),
        "TB" | "TiB" => ("TB", "To"),
        _ => return text.to_string(),
    };
    let decimals = if value >= 10.0 || value.fract() == 0.0 {
        0
    } else {
        1
    };
    format!(
        "{} {}",
        number(value, decimals),
        if french() { french_unit } else { unit }
    )
}

/// What `docker` says of a date (`19 hours ago`, `About an hour ago`) in the
/// short form of the language: `il y a 19 h`.
pub fn ago(text: &str) -> String {
    if !french() {
        return text.to_string();
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .trim_end_matches(" ago")
        .split_whitespace()
        .filter(|w| !matches!(*w, "about" | "over" | "almost"))
        .collect();
    let (count, unit) = match words.as_slice() {
        [n, unit] => {
            let n = match *n {
                "a" | "an" | "one" => Some(1),
                other => other.parse::<u64>().ok(),
            };
            (n, *unit)
        }
        ["less", "than", "a", unit] => (Some(1), *unit),
        _ => (None, ""),
    };
    let short = match unit.trim_end_matches('s') {
        "second" => "s",
        "minute" => "min",
        "hour" => "h",
        "day" => "j",
        "week" => "sem.",
        "month" => "mois",
        "year" => "an",
        _ => return text.to_string(),
    };
    let Some(count) = count else {
        return text.to_string();
    };
    t!("docker.ago", count = count, unit = short).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_language<R>(locale: &str, f: impl FnOnce() -> R) -> R {
        let before = rust_i18n::locale().to_string();
        rust_i18n::set_locale(locale);
        let result = f();
        rust_i18n::set_locale(&before);
        result
    }

    fn sizes() {
        in_language("fr", || {
            assert_eq!(size("24.91MiB"), "25 Mo");
            assert_eq!(size("613MB"), "613 Mo");
            assert_eq!(size("1.2GB"), "1,2 Go");
            assert_eq!(size("0B"), "0 o");
            assert_eq!(size("n/a"), "n/a");
        });
        in_language("en", || assert_eq!(size("24.91MiB"), "25 MB"));
    }

    fn percentages() {
        in_language("fr", || assert_eq!(percent(2.14), "2,1 %"));
        in_language("en", || assert_eq!(percent(2.14), "2.1%"));
    }

    fn dates() {
        in_language("fr", || {
            assert_eq!(ago("19 hours ago"), "il y a 19 h");
            assert_eq!(ago("About an hour ago"), "il y a 1 h");
            assert_eq!(ago("3 weeks ago"), "il y a 3 sem.");
            assert_eq!(ago("Less than a second ago"), "il y a 1 s");
            assert_eq!(ago("yesterday-ish"), "yesterday-ish");
        });
        in_language("en", || assert_eq!(ago("19 hours ago"), "19 hours ago"));
    }

    /// One test: the language is global, tests in parallel would fight.
    #[test]
    fn numbers_and_dates_are_said_in_the_language() {
        sizes();
        percentages();
        dates();
    }
}
