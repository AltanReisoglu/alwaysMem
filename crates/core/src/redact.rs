//! Takes passwords, keys and tokens out of a text before it reaches the disk.
//!
//! This knows the usual shapes. It can't know every secret, so it is a net and not a promise.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

pub const MARK: &str = "[secret removed]";

/// Where a pattern has a group, only that group is the secret.
static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        r"\bgh[pousr]_[A-Za-z0-9]{20,}",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"\bglpat-[A-Za-z0-9_-]{16,}",
        r"\b(?:sk|pk|rk)[-_](?:[a-z]+[-_])*[A-Za-z0-9_-]{16,}",
        r"\bxox[abeoprs]-[A-Za-z0-9-]{10,}",
        r"\bAIza[0-9A-Za-z_-]{30,}",
        r"\bnpm_[A-Za-z0-9]{30,}",
        r"\bhf_[A-Za-z0-9]{30,}",
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*",
        r"(?i)\b(?:bearer|basic)\s+([A-Za-z0-9._~+/=-]{16,})",
        r"[a-z][a-z0-9+.-]*://[^\s:/@]*:([^\s/@]+)@",
        r#"(?i)(?:password|passwd|parola|şifre|sifre|secret|token|api[_-]?key|access[_-]?key|private[_-]?key)["']?\s*(?:=|:)\s*["']?([^\s"',;&)}\]]{4,})"#,
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("the patterns are tested"))
    .collect()
});

/// The text without its secrets, or `None` if it has none that we know.
pub fn text(text: &str) -> Option<String> {
    let mut clean: Option<String> = None;
    for pattern in PATTERNS.iter() {
        let current = clean.as_deref().unwrap_or(text);
        let mut result = String::new();
        let mut done = 0;
        for found in pattern.captures_iter(current) {
            let Some(secret) = found.get(1).or_else(|| found.get(0)) else {
                continue;
            };
            if is_harmless(secret.as_str()) {
                continue;
            }
            result.push_str(&current[done..secret.start()]);
            result.push_str(MARK);
            done = secret.end();
        }
        if done > 0 {
            result.push_str(&current[done..]);
            clean = Some(result);
        }
    }
    clean
}

/// `password=$DB_PASSWORD` and `token: string` give nothing away.
fn is_harmless(secret: &str) -> bool {
    const WORDS: &[&str] = &[
        "string",
        "none",
        "null",
        "true",
        "false",
        "undefined",
        "self",
        "str",
    ];
    secret.starts_with(['$', '<', '{', '[', '*', '&'])
        || WORDS.contains(&secret.to_ascii_lowercase().as_str())
}

/// Cleans every text in it, and drops the values of fields that are named like a secret.
/// Tells whether there was anything to take out.
pub fn value(value: &mut Value) -> bool {
    match value {
        Value::String(string) => match text(string) {
            Some(clean) => {
                *string = clean;
                true
            }
            None => false,
        },
        Value::Array(values) => values
            .iter_mut()
            .fold(false, |found, inner| self::value(inner) | found),
        Value::Object(fields) => {
            let mut found = false;
            for (name, inner) in fields.iter_mut() {
                match inner {
                    Value::String(string)
                        if is_secret_name(name)
                            && !string.is_empty()
                            && string != MARK
                            && !is_harmless(string) =>
                    {
                        *string = MARK.to_owned();
                        found = true;
                    }
                    _ => found |= self::value(inner),
                }
            }
            found
        }
        _ => false,
    }
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace('-', "_");
    [
        "password",
        "passwd",
        "parola",
        "secret",
        "token",
        "api_key",
        "apikey",
        "access_key",
        "private_key",
        "authorization",
    ]
    .iter()
    .any(|end| name.ends_with(end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn takes_secrets_out() {
        // They are put together here, so that nobody's scanner takes this file for a leak.
        let long = "a1B2".repeat(10);
        for (before, secret, after) in [
            ("key ", format!("AKIA{}", "Q7".repeat(8)), " end"),
            ("export X=", format!("ghp_{long}"), "\n"),
            ("", format!("sk-ant-api03-{long}"), ""),
            ("Authorization: Bearer ", long.clone(), ""),
            ("postgres://ali:", "gizli1".to_owned(), "@localhost/db"),
            ("DB_PASSWORD=", "hunter22".to_owned(), " cargo test"),
            ("{\"api_key\": \"", "zzzz9999".to_owned(), "\"}"),
            ("parola: ", "çokgizli".to_owned(), ", port 5433"),
            (
                "",
                format!("-----BEGIN RSA PRIVATE KEY-----\n{long}\n-----END RSA PRIVATE KEY-----"),
                "\nson",
            ),
        ] {
            let clean = text(&format!("{before}{secret}{after}")).unwrap();
            assert_eq!(clean, format!("{before}{MARK}{after}"));
            assert_eq!(text(&clean), None, "cleaning again changes nothing");
        }
    }

    #[test]
    fn leaves_the_rest_alone() {
        for harmless in [
            "Test veritabanı 5433 portunda",
            "password=$DB_PASSWORD",
            "fn login(token: string)",
            "https://example.com:8080/a@b",
            "commit 6ffb4f3a1b2c3d4e5f60718293a4b5c6d7e8f901",
            "the token count is 1200",
            "risk-assessment-for-the-new-parser",
        ] {
            assert_eq!(text(harmless), None, "{harmless}");
        }
    }

    #[test]
    fn looks_into_fields() {
        let mut data = json!({"env": {"DB_PASSWORD": "x1", "PORT": "5433"}, "max_tokens": 5,
            "lines": ["ok", "token=abcd1234"]});
        assert!(value(&mut data));
        assert_eq!(
            data,
            json!({"env": {"DB_PASSWORD": MARK, "PORT": "5433"}, "max_tokens": 5,
                "lines": ["ok", format!("token={MARK}")]})
        );
        assert!(!value(&mut data));
    }
}
