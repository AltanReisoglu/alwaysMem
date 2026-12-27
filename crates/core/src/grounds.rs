//! Whether a text says anything exact that its sources don't say. A model that gets a port or a path wrong does more
//! harm than one that leaves it out, and this is easy to check.

use std::collections::HashSet;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::{Captures, Regex};

use crate::clock::day;
use crate::search::fold;

/// A date in a text may be worked out from the day of its source, as with "tomorrow", but not further than this.
const MOST_DAYS: i32 = 31;

/// Small numbers that people write as words, folded.
const WORDS: &[(&str, &[&str])] = &[
    ("0", &["zero", "sifir"]),
    ("1", &["one", "once", "bir", "tek"]),
    ("2", &["two", "twice", "both", "iki"]),
    ("3", &["three", "uc"]),
    ("4", &["four", "dort"]),
    ("5", &["five", "bes"]),
    ("6", &["six", "alti"]),
    ("7", &["seven", "yedi", "week", "hafta"]),
    ("8", &["eight", "sekiz"]),
    ("9", &["nine", "dokuz"]),
    ("10", &["ten", "on"]),
    ("12", &["twelve", "noon"]),
    ("24", &["day", "gun"]),
    ("30", &["thirty", "otuz"]),
    ("60", &["minute", "dakika", "hour", "saat"]),
];

/// A large number in groups, such as 8,412,903 or 8.412.903.
static GROUPS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|[^\d.,])(\d{1,3}(?:(?:,\d{3})+|(?:\.\d{3})+))($|[^\d.,]|[.,]\D|[.,]$)")
        .expect("it is valid")
});

/// What the sources say.
#[derive(Default)]
pub(crate) struct Grounds {
    text: String,
    numbers: HashSet<String>,
    days: Vec<Date>,
}

impl Grounds {
    pub fn new() -> Grounds {
        Grounds::default()
    }

    /// Adds a source, with the time that it is from.
    pub fn add(&mut self, text: &str, at: u64) {
        let text = fold(text);
        self.numbers.extend(numbers(&text));
        let whole = GROUPS.captures_iter(&text).map(|found| digits(&found[2]));
        self.numbers.extend(whole);
        for word in text.split(|c: char| !c.is_alphanumeric()) {
            let known = WORDS.iter().filter(|(_, words)| words.contains(&word));
            self.numbers
                .extend(known.map(|(number, _)| (*number).to_owned()));
        }
        let day = day(at);
        self.numbers.extend(numbers(&day));
        self.days.extend(day.parse::<Date>());
        self.text.push_str(&text);
        self.text.push('\n');
    }

    /// The first exact thing in the text that no source says: a number, a date, a path or an address.
    pub fn missing(&self, text: &str) -> Option<String> {
        // People write 8412903 and 8,412,903, and mean the same.
        let text = GROUPS.replace_all(text, |found: &Captures| {
            let whole = digits(&found[2]);
            match self.numbers.contains(&whole) {
                true => format!("{}{whole}{}", &found[1], &found[3]),
                false => found[0].to_owned(),
            }
        });
        let ends = |c: char| c.is_whitespace() || "\"'`()[]{}<>,;|=’“”‘*".contains(c);
        text.split(ends)
            .map(|token| token.trim_matches(|c: char| ".:!?-#".contains(c)))
            .find(|token| !self.has(&fold(token)))
            .map(str::to_owned)
    }

    fn has(&self, token: &str) -> bool {
        if self.text.contains(token) && !token.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
        // Endings such as `2026-12-28'de` were cut off before.
        if let Ok(date) = token.parse::<Date>() {
            return self
                .days
                .iter()
                .any(|day| (date - *day).get_days().abs() <= MOST_DAYS);
        }
        // Nine o'clock is 09:00.
        let token = token.strip_suffix(":00").unwrap_or(token);
        // `and/or` is no path.
        let is_path = token.trim_matches('/').matches('/').count() >= 2
            || token.starts_with('/') && token.len() > 1
            || token.starts_with("~/")
            || token.contains("://");
        !is_path && numbers(token).all(|number| self.numbers.contains(&number))
    }
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Each run of digits, without zeros in front, so that `09:00` is found in `9:00`.
fn numbers(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|digits| !digits.is_empty())
        .map(|digits| match digits.trim_start_matches('0') {
            "" => "0".to_owned(),
            rest => rest.to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_no_source_says() {
        let mut grounds = Grounds::new();
        // 2026-12-01, a Tuesday.
        grounds.add(
            "Testler artık 5433 portunda, ayar docker/compose.yml içinde. Yarın saat 9'da iki kişi bakacak: https://ornek.dev/a",
            1_796_104_800_000,
        );
        for fine in [
            "Testler 5433 portunda.",
            "Ayar `docker/compose.yml` dosyasında",
            "2026-12-02 günü 09:00'da 2 kişi bakacak (https://ornek.dev/a).",
            "Test ve/veya derleme",
            "",
        ] {
            assert_eq!(grounds.missing(fine), None, "{fine}");
        }
        for (wrong, what) in [
            ("Testler 543 portunda", "543"),
            ("Testler 5432 portunda", "5432"),
            (
                "Ayar /etc/docker/compose.yaml içinde",
                "/etc/docker/compose.yaml",
            ),
            ("2027-03-01 günü bakılacak", "2027-03-01"),
            ("Bkz. https://ornek.dev/b", "https://ornek.dev/b"),
            ("v2.4 gerekiyor", "v2.4"),
        ] {
            assert_eq!(grounds.missing(wrong).as_deref(), Some(what), "{wrong}");
        }

        grounds.add("COPY 8412903, 4.200 lira, 10.20.4.170", 1_796_104_800_000);
        for fine in [
            "8.412.903 satır",
            "8,412,903 rows, 4200 lira",
            "(8,412,903).",
        ] {
            assert_eq!(grounds.missing(fine), None, "{fine}");
        }
        for wrong in ["8.412.904 satır", "20.417 lira"] {
            assert!(grounds.missing(wrong).is_some(), "{wrong}");
        }
    }
}
