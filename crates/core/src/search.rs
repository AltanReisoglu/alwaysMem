//! BM25 over folded words. Words also match their inflected forms, because Turkish puts most
//! grammar in suffixes: `kitap` finds `kitabı` and `kitaplarım`.

use std::collections::{BTreeSet, HashMap};

use crate::error::Result;

const K1: f64 = 1.2;
const B: f64 = 0.75;

/// Words too common to say anything about what a query wants, already folded.
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "did", "do", "does", "for", "from", "how",
    "in", "is", "it", "of", "on", "or", "that", "the", "this", "to", "was", "what", "when",
    "where", "which", "who", "why", "with", "acaba", "ama", "bir", "bu", "da", "daha", "de",
    "diye", "gibi", "hangi", "icin", "ile", "ki", "mi", "mu", "nasil", "ne", "neden", "nedir", "o",
    "su", "ve", "veya", "ya",
];

/// Where the counts come from.
pub(crate) trait Postings {
    /// How many texts there are, and how many words they have together.
    fn totals(&self) -> Result<(u64, u64)>;
    /// The words that begin with `start`, with a text that has them, its length, and how often it has them.
    fn starting_with(&self, start: &str) -> Result<Vec<Posting>>;
}

pub(crate) struct Posting {
    pub word: String,
    pub id: u64,
    pub length: u64,
    pub times: u32,
}

/// The texts that match any word of `query`, with their scores, in no order.
pub(crate) fn search(postings: &impl Postings, query: &str) -> Result<HashMap<u64, f64>> {
    let (count, total_length) = postings.totals()?;
    let (count, average) = (count as f64, total_length as f64 / count.max(1) as f64);
    let mut scores = HashMap::new();
    for word in wanted(query) {
        // Forms of a word share their first three letters. A shorter word only matches itself.
        let start: String = word.chars().take(3).collect();
        // How often each text has the word, where an inflected form counts as less than one.
        let mut found: HashMap<u64, (f64, f64)> = HashMap::new();
        for posting in postings.starting_with(&start)? {
            let affinity = affinity(&word, &posting.word);
            if affinity > 0.0 {
                found
                    .entry(posting.id)
                    .or_insert((0.0, posting.length as f64))
                    .0 += affinity * f64::from(posting.times);
            }
        }
        let found_in = found.len() as f64;
        let rarity = (1.0 + (count - found_in + 0.5) / (found_in + 0.5)).ln();
        for (id, (frequency, length)) in found {
            let dampened =
                frequency * (K1 + 1.0) / (frequency + K1 * (1.0 - B + B * length / average));
            *scores.entry(id).or_insert(0.0) += rarity * dampened;
        }
    }
    Ok(scores)
}

/// The words of a query that say something, each once. If none does, all of them.
pub(crate) fn wanted(query: &str) -> BTreeSet<String> {
    let all: BTreeSet<String> = words(query).into_iter().collect();
    let telling: BTreeSet<String> = all
        .iter()
        .filter(|word| !STOP_WORDS.contains(&word.as_str()))
        .cloned()
        .collect();
    if telling.is_empty() { all } else { telling }
}

/// How likely two folded words are forms of the same one, from 0 to 1.
pub(crate) fn affinity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    // 2018 is no form of 201.
    if [a, b]
        .iter()
        .any(|word| word.contains(|c: char| c.is_numeric()))
    {
        return 0.0;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let shared = short.iter().zip(&long).take_while(|(x, y)| x == y).count();
    let suffix = long.len() - short.len();

    // A last p, t or k softens before a vowel: kitap, kitabı.
    let softens = shared + 1 == short.len()
        && short.len() >= 4
        && suffix > 0
        && matches!(
            (short[shared], long[shared]),
            ('p', 'b') | ('t', 'd') | ('k', 'g')
        );
    if (shared == short.len() || softens) && short.len() >= 3 && suffix <= 2 * short.len() {
        0.6
    } else if shared >= 5 {
        0.4
    } else {
        0.0
    }
}

/// The words of a text, lowercase and without Turkish accents, so `IŞIK`, `ışık` and `isik` are the same.
pub fn words(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|&c| c != '\u{307}') // İ in lowercase is an i and this dot.
        .map(|c| match c {
            'ç' => 'c',
            'ğ' => 'g',
            'ı' | 'î' => 'i',
            'ö' => 'o',
            'ş' => 's',
            'ü' | 'û' => 'u',
            'â' => 'a',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_turkish_letters() {
        assert_eq!(
            words("IŞIK, İstanbul'da ağaç_kökü"),
            ["isik", "istanbul", "da", "agac", "koku"]
        );
        assert_eq!(words("ışık"), words("isik"));
    }

    #[test]
    fn matches_forms_of_a_word() {
        for (a, b) in [
            ("kitap", "kitabi"),
            ("kitap", "kitaplarimizdan"),
            ("renk", "rengi"),
            ("tercihlerim", "tercihi"),
            ("kod", "kodda"),
            ("agac", "agaci"),
        ] {
            assert!(affinity(a, b) > 0.0, "{a} {b}");
            assert_eq!(affinity(a, b), affinity(b, a), "{a} {b}");
        }
        for (a, b) in [
            ("201", "2018"),
            ("kar", "kol"),
            ("at", "atlas"),
            ("masa", "mavi"),
        ] {
            assert_eq!(affinity(a, b), 0.0, "{a} {b}");
        }
    }

    #[test]
    fn stop_words_only_count_alone() {
        let wanted = |query| wanted(query).into_iter().collect::<Vec<_>>();
        assert_eq!(wanted("postgres için bu port ne"), ["port", "postgres"]);
        assert_eq!(wanted("bu"), ["bu"]);
    }
}
