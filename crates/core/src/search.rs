//! BM25 over folded words. Words also match their inflected forms, because Turkish puts most
//! grammar in suffixes: `kitap` finds `kitabı` and `kitaplarım`.

use std::collections::{BTreeMap, HashMap, HashSet};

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

#[derive(Default)]
pub struct Index {
    /// Word to memory to count. It is ordered, so that words with the same start are neighbours.
    postings: BTreeMap<String, HashMap<u64, u32>>,
    lengths: HashMap<u64, usize>,
    total_length: usize,
}

impl Index {
    pub fn insert(&mut self, id: u64, text: &str) {
        let words = words(text);
        self.lengths.insert(id, words.len());
        self.total_length += words.len();
        for word in words {
            *self
                .postings
                .entry(word)
                .or_default()
                .entry(id)
                .or_default() += 1;
        }
    }

    /// `text` has to be what `insert` was given for `id`.
    pub fn remove(&mut self, id: u64, text: &str) {
        self.total_length -= self.lengths.remove(&id).unwrap_or(0);
        for word in words(text) {
            if let Some(found) = self.postings.get_mut(&word) {
                found.remove(&id);
                if found.is_empty() {
                    self.postings.remove(&word);
                }
            }
        }
    }

    /// The memories that match any word of `query`, with their scores, in no order.
    pub fn search(&self, query: &str) -> HashMap<u64, f64> {
        let all: HashSet<String> = words(query).into_iter().collect();
        let mut wanted: Vec<&String> = all
            .iter()
            .filter(|word| !STOP_WORDS.contains(&word.as_str()))
            .collect();
        if wanted.is_empty() {
            wanted = all.iter().collect();
        }

        let count = self.lengths.len() as f64;
        let average = self.total_length as f64 / count.max(1.0);
        let mut scores = HashMap::new();
        for word in wanted {
            let matches = self.matches(word);
            let found_in = matches.len() as f64;
            let rarity = (1.0 + (count - found_in + 0.5) / (found_in + 0.5)).ln();
            for (id, frequency) in matches {
                let length = self.lengths[&id] as f64;
                let dampened =
                    frequency * (K1 + 1.0) / (frequency + K1 * (1.0 - B + B * length / average));
                *scores.entry(id).or_insert(0.0) += rarity * dampened;
            }
        }
        scores
    }

    /// How often each memory has `word`, where an inflected form counts as less than one.
    fn matches(&self, word: &str) -> HashMap<u64, f64> {
        let mut found = HashMap::new();
        // Forms of a word share their first three letters. A shorter word only matches itself.
        let start: String = word.chars().take(3).collect();
        for (other, postings) in self
            .postings
            .range(start.clone()..)
            .take_while(|(other, _)| other.starts_with(&start))
        {
            let affinity = affinity(word, other);
            if affinity > 0.0 {
                for (&id, &times) in postings {
                    *found.entry(id).or_insert(0.0) += affinity * f64::from(times);
                }
            }
        }
        found
    }
}

/// How likely two folded words are forms of the same one, from 0 to 1.
fn affinity(a: &str, b: &str) -> f64 {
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
fn words(text: &str) -> Vec<String> {
    let folded: String = text
        .chars()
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
        .collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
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
    fn removing_leaves_nothing() {
        let mut index = Index::default();
        index.insert(1, "bir iki iki");
        index.remove(1, "bir iki iki");
        assert!(index.postings.is_empty() && index.lengths.is_empty() && index.total_length == 0);
    }

    #[test]
    fn stop_words_do_not_match_alone() {
        let mut index = Index::default();
        index.insert(1, "bu bir deneme");
        index.insert(2, "postgres portu 5433");
        assert_eq!(
            index
                .search("postgres için bu port ne")
                .into_keys()
                .collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(index.search("bu").into_keys().collect::<Vec<_>>(), [1]);
    }
}
