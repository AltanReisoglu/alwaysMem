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
/// And if the source names the day and the month, but maybe not the year, then not further than this.
const MOST_DAYS_TO_A_NAMED_ONE: i32 = 366;
/// In bytes. Shorter parts of a path are found anywhere.
const SHORTEST_PART: usize = 4;

/// The months, folded: the short name, and what the longer ones begin with.
const MONTHS: [(&str, [&str; 2]); 12] = [
    ("jan", ["january", "ocak"]),
    ("feb", ["february", "subat"]),
    ("mar", ["march", "mart"]),
    ("apr", ["april", "nisan"]),
    ("may", ["may", "mayis"]),
    ("jun", ["june", "haziran"]),
    ("jul", ["july", "temmuz"]),
    ("aug", ["august", "agustos"]),
    ("sep", ["sept", "eylul"]),
    ("oct", ["october", "ekim"]),
    ("nov", ["november", "kasim"]),
    ("dec", ["december", "aralik"]),
];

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
    /// The months and days that are named, as in "25 September".
    named: HashSet<(i8, i8)>,
    /// The months that are named, with or without a day.
    months: HashSet<i8>,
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
        self.named.extend(named_days(&text));
        let words = text.split(|c: char| !c.is_alphanumeric());
        self.months.extend(words.filter_map(month));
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
            let most = match self.named.contains(&(date.month(), date.day())) {
                true => MOST_DAYS_TO_A_NAMED_ONE,
                false => MOST_DAYS,
            };
            let mut days = self.days.iter();
            return days.any(|day| (date - *day).get_days().abs() <= most);
        }
        if self.is_near(token) {
            return true;
        }
        // Nine o'clock is 09:00.
        let token = token.strip_suffix(":00").unwrap_or(token);
        // `and/or` is no path.
        let is_path = token.trim_matches('/').matches('/').count() >= 2
            || token.starts_with('/') && token.len() > 1
            || token.starts_with("~/")
            || token.contains("://");
        match is_path {
            true => self.parts(token).is_some(),
            false => numbers(token).all(|number| self.numbers.contains(&number)),
        }
    }

    /// Whether it is the year of a month that a source names, or that month as in `2027-02`. In December, February is in
    /// the next year.
    fn is_near(&self, token: &str) -> bool {
        let (year, month) = token.split_once('-').unwrap_or((token, ""));
        if year.len() != 4 || !matches!(month.len(), 0 | 2) {
            return false;
        }
        let (Ok(year), month) = (year.parse::<i16>(), month.parse::<i8>().ok()) else {
            return false;
        };
        let is_named = match month {
            Some(month) => self.months.contains(&month),
            None => token.len() == 4 && !self.months.is_empty(),
        };
        is_named && self.days.iter().any(|day| (year - day.year()).abs() <= 1)
    }

    /// Whether the sources have it as a whole, and not only as a piece of something longer.
    pub fn says(&self, part: &str) -> bool {
        self.around(part).next().is_some()
    }

    /// What comes before and after it, wherever the sources have it as a whole.
    fn around(&self, part: &str) -> impl Iterator<Item = (&str, &str)> {
        let part = fold(part);
        let places: Vec<usize> = self.text.match_indices(&part).map(|(at, _)| at).collect();
        let around = move |at| (&self.text[..at], &self.text[at + part.len()..]);
        places.into_iter().map(around).filter(|(before, after)| {
            !before.ends_with(char::is_alphanumeric) && !after.starts_with(char::is_alphanumeric)
        })
    }

    /// What a path or an address was put together from, if the sources say all of it: the folder and the file in it,
    /// or the host and the rest. Also the words of a list such as `date/factory/generator`.
    pub fn parts(&self, path: &str) -> Option<Vec<String>> {
        let is_list = !path.contains(['.', '~', ':']) && !path.starts_with('/');
        let words = path.trim_end_matches('/').split('/');
        if is_list
            && words
                .clone()
                .all(|word| !word.is_empty() && self.says(word))
        {
            return Some(words.map(str::to_owned).collect());
        }
        let path = path.split_once("://").map_or(path, |(_, rest)| rest);
        path.match_indices(['/', ':'])
            .map(|(at, _)| (&path[..at], &path[at + 1..]))
            .filter(|(one, other)| one.len().min(other.len()) >= SHORTEST_PART)
            // A file in `docs/` isn't in the folder above it, and what is in `src/` isn't what is next to it.
            .find(|(folder, file)| {
                self.around(folder)
                    .any(|(_, after)| !after.starts_with(['/', '-', '_']))
                    && self.around(file).any(|(before, _)| {
                        let before = before.strip_suffix("./").unwrap_or(before);
                        !before.ends_with(['/', '.', '-', '_'])
                    })
            })
            .map(|(one, other)| vec![one.to_owned(), other.to_owned()])
    }
}

/// The days next to the name of a month, on either side of it.
fn named_days(text: &str) -> Vec<(i8, i8)> {
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let day = |word: &&str| {
        let end = word.find(|c: char| !c.is_ascii_digit());
        let (number, rest) = word.split_at(end.unwrap_or(word.len()));
        let number = number.parse::<i8>().ok()?;
        ((1..=31).contains(&number) && ["", "st", "nd", "rd", "th"].contains(&rest))
            .then_some(number)
    };
    let mut found = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let Some(month) = month(word) else { continue };
        // As in "14 ve 15 Eylül" and "September 14 and 15".
        let around = &words[at.saturating_sub(3)..words.len().min(at + 4)];
        found.extend(around.iter().filter_map(day).map(|day| (month, day)));
    }
    found
}

/// The number of the month that a word names, in any of its forms.
fn month(word: &str) -> Option<i8> {
    let is_it = |(short, long): &(&str, [&str; 2])| {
        word == *short || long.iter().any(|name| word.starts_with(name))
    };
    let month = MONTHS.iter().position(is_it)?;
    i8::try_from(month + 1).ok()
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

    #[test]
    fn puts_together_what_the_sources_say() {
        let mut grounds = Grounds::new();
        grounds.add(
            "cd /home/ayse/proje; mv README.md memories.md\nssh 10.20.4.17 curl http://localhost:8090/saglik\n\
             pytest tests/test_date_time.py tests/test_factory.py: the generator is fine. Claude Code, MCP ve Python",
            1_796_104_800_000,
        );
        for fine in [
            "/home/ayse/proje/memories.md",
            "http://10.20.4.17:8090/saglik",
            "date/factory/generator tests",
            "Code/MCP/Python",
        ] {
            assert_eq!(grounds.missing(fine), None, "{fine}");
        }
        for wrong in [
            "/home/ayse/proje/memory.md",
            "/home/ali/proje/memories.md",
            "/home/ayse/memories.md",
            "/etc/memories.md",
            "/home/ayse/proje/test_factory.py",
            "http://10.20.4.17:8091/saglik",
            "http://10.20.4.18:8090/saglik",
            "date/factory/provider tests",
            "/home/ayse/proje/me",
        ] {
            assert!(grounds.missing(wrong).is_some(), "{wrong}");
        }
    }

    #[test]
    fn knows_the_names_of_months() {
        // 2026-08-03.
        let at = 1_785_751_200_000;
        for (text, fine, wrong) in [
            ("The deadline is September 25.", "2026-09-25", "2026-09-26"),
            ("on the 25th of Sept", "2026-09-25", "2026-10-25"),
            ("Teslim 25 Eylül'de", "2026-09-25", "2028-09-25"),
            ("down on December 14 and 15", "2026-12-15", "2026-12-16"),
            ("14-15 Kasımda kapalı", "2026-11-14", "2026-11-13"),
            ("Mart 3", "2027-03-03", "2027-03-04"),
            ("Section 25", "2026-08-25", "2026-09-25"),
        ] {
            let mut grounds = Grounds::new();
            grounds.add(text, at);
            assert_eq!(grounds.missing(fine), None, "{text} {fine}");
            assert!(grounds.missing(wrong).is_some(), "{text} {wrong}");
        }
    }

    #[test]
    fn knows_that_february_is_in_the_next_year() {
        let mut grounds = Grounds::new();
        // 2026-12-01
        grounds.add("Şubatta izne çıkacağım.", 1_796_104_800_000);
        for fine in ["2027 şubat ayında izinli", "2027-02 izni", "Şubat 2027'de"] {
            assert_eq!(grounds.missing(fine), None, "{fine}");
        }
        for (wrong, what) in [("2029 şubatında", "2029"), ("2027-03 izni", "2027-03")] {
            assert_eq!(grounds.missing(wrong).as_deref(), Some(what), "{wrong}");
        }
        let mut grounds = Grounds::new();
        grounds.add("Yakında izne çıkacağım.", 1_796_104_800_000);
        assert!(grounds.missing("2027 izni").is_some());
    }
}
