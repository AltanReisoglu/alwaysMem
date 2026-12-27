//! Reads what a step is about to run. This goes by the first word of each part of a command, so it is a good guess
//! and no shell.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::trace::brief;

/// Commands that look at a file, move it about or change it, but don't run it. `alwaysmem once` does run it, and
/// keeps the key itself.
const LOOKING: &[&str] = &[
    "alwaysmem",
    "awk",
    "bat",
    "cat",
    "cd",
    "chmod",
    "cmp",
    "cp",
    "diff",
    "echo",
    "file",
    "find",
    "git",
    "grep",
    "head",
    "less",
    "ln",
    "ls",
    "man",
    "mkdir",
    "more",
    "mv",
    "nano",
    "nvim",
    "printf",
    "rg",
    "rm",
    "sed",
    "shellcheck",
    "stat",
    "tail",
    "test",
    "touch",
    "type",
    "vi",
    "vim",
    "wc",
    "which",
];

/// Whether this input does what the pattern says, and doesn't just name it as `cat send.sh` does.
pub(crate) fn does(input: &Value, pattern: &str) -> bool {
    let pattern = squeeze(pattern);
    let Some(command) = text(input) else {
        return brief(input, usize::MAX).contains(&pattern);
    };
    if !squeeze(command).contains(&pattern) {
        return false;
    }
    let mut parts = command
        .split(['\n', ';', '&', '|', '(', ')'])
        .map(squeeze)
        .filter(|part| part.contains(&pattern))
        .peekable();
    parts.peek().is_none() // The pattern itself has several parts.
        || parts.any(|part| {
            let words = words(&part);
            words.join(" ").starts_with(&pattern)
                || !program(&words).is_some_and(|first| LOOKING.contains(&first))
        })
}

/// The input of a step without the `alwaysmem once <key> --` around its command.
pub(crate) fn without_once(input: &Value) -> Value {
    static ONCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\balwaysmem\b[^\n;&|]*?\bonce\b[^\n;&|]*?\s--\s")
            .expect("the pattern is tested")
    });
    match text(input) {
        Some(command) => ONCE.replace_all(command, "").into(),
        None => input.clone(),
    }
}

pub(crate) fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The command in the input of a step. Next to it there may be words about it, which run nothing.
pub(crate) fn text(input: &Value) -> Option<&str> {
    ["command", "cmd"]
        .iter()
        .find_map(|field| input[field].as_str())
        .or(input.as_str())
}

/// Without what stands before the program.
fn words(part: &str) -> Vec<&str> {
    let before = [
        "sudo", "time", "then", "do", "else", "if", "elif", "while", "until", "!", "{",
    ];
    part.split_whitespace()
        .skip_while(|word| before.contains(word) || word.contains('='))
        .collect()
}

fn program<'a>(words: &[&'a str]) -> Option<&'a str> {
    words.first().and_then(|word| word.rsplit('/').next())
}

/// The command without the texts that it only passes on, as in `cat > a <<END`.
fn without_texts(command: &str) -> String {
    let mut end: Option<String> = None;
    let mut kept = Vec::new();
    for line in command.lines() {
        if let Some(word) = &end {
            if line.trim() == word {
                end = None;
            }
            continue;
        }
        kept.push(line);
        let word = line.split_once("<<").map(|(_, rest)| {
            rest.trim_start_matches('-')
                .trim_start()
                .trim_matches(['\'', '"', '\\'])
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect::<String>()
        });
        end = word.filter(|word| !word.is_empty());
    }
    kept.join("\n")
}

/// The command with everything that has no meaning to the shell taken out of its quotes.
fn bare(command: &str) -> String {
    let command = without_texts(command);
    let mut quote = None;
    let mut escaped = false;
    let bare = command
        .chars()
        .map(|c| {
            let is_free = std::mem::take(&mut escaped);
            match (c, quote) {
                _ if is_free => '_',
                ('\\', None | Some('"')) => {
                    escaped = true;
                    '_'
                }
                ('\'' | '"', None) => {
                    quote = Some(c);
                    c
                }
                (_, Some(open)) if c == open => {
                    quote = None;
                    c
                }
                // A shell runs these even in double quotes.
                ('$' | '(' | ')' | '`', Some('"')) => c,
                (_, Some(_)) if "\n;&|()<>".contains(c) => '_',
                _ => c,
            }
        })
        .collect();
    // An apostrophe in a comment is no quote.
    if quote.is_some() { command } else { bare }
}

/// Each part of a bare command, as words.
fn parts(bare: &str) -> impl Iterator<Item = Vec<&str>> {
    bare.split(['\n', ';', '&', '|', '(', ')'])
        .map(words)
        .filter(|words| {
            words
                .iter()
                .any(|word| word.contains(char::is_alphanumeric))
        })
}

/// The programs that a command runs.
pub(crate) fn programs(command: &str) -> Vec<String> {
    let bare = bare(command);
    let mut programs: Vec<String> = Vec::new();
    for words in parts(&bare) {
        if let Some(program) = program(&words)
            && !programs.iter().any(|known| known == program)
        {
            programs.push(program.to_owned());
        }
    }
    programs
}

/// Commands that change nothing, unless they write into a file.
const READING: &[&str] = &[
    "[",
    "[[",
    "done",
    "fi",
    "for",
    "alwaysmem",
    "awk",
    "bat",
    "cat",
    "cd",
    "cmp",
    "cut",
    "date",
    "df",
    "diff",
    "du",
    "echo",
    "env",
    "false",
    "file",
    "find",
    "grep",
    "head",
    "id",
    "jq",
    "less",
    "ls",
    "man",
    "more",
    "printf",
    "ps",
    "pwd",
    "pytest",
    "rg",
    "sed",
    "sleep",
    "sort",
    "stat",
    "tail",
    "test",
    "tr",
    "tree",
    "true",
    "type",
    "uniq",
    "wc",
    "which",
    "whoami",
];

/// Those that go by their first argument. What a build leaves behind doesn't count.
const READING_WITH: &[(&str, &[&str])] = &[
    (
        "git",
        &[
            "blame",
            "branch",
            "diff",
            "grep",
            "log",
            "ls-files",
            "remote",
            "rev-parse",
            "show",
            "status",
        ],
    ),
    (
        "cargo",
        &["build", "check", "clippy", "metadata", "test", "tree"],
    ),
    ("go", &["build", "test", "vet"]),
    ("npm", &["test"]),
    ("make", &["check", "test"]),
];

/// How many parts of the command may leave something different behind. In doubt they may.
pub(crate) fn changes(command: &str) -> usize {
    let mut bare = bare(command);
    for harmless in [
        "2>&1",
        "&>/dev/null",
        "2>/dev/null",
        ">/dev/null",
        "2> /dev/null",
        "> /dev/null",
    ] {
        bare = bare.replace(harmless, " ");
    }
    let changes = |words: &Vec<&str>| {
        let Some(program) = program(words) else {
            return false;
        };
        let first = words.get(1).copied().unwrap_or_default();
        words.iter().any(|word| word.contains('>'))
            || match program {
                "sed" => words
                    .iter()
                    .any(|word| word.starts_with("-i") || *word == "--in-place"),
                "find" => words
                    .iter()
                    .any(|word| ["-delete", "-exec", "-execdir"].contains(word)),
                "python" | "python3" => words.get(1..3) != Some(&["-m", "pytest"]),
                _ => {
                    !READING.contains(&program)
                        && !READING_WITH
                            .iter()
                            .any(|(name, what)| *name == program && what.contains(&first))
                }
            }
    };
    parts(&bare).filter(changes).count()
}

/// Whether the command puts something new on this computer, whatever it is called there.
pub(crate) fn installs(command: &str) -> bool {
    let bare = bare(command);
    parts(&bare).any(|words| {
        words
            .iter()
            .any(|word| ["install", "add", "-S", "i"].contains(word))
    })
}

/// Whether the command is there to wait, so that nothing new is no surprise.
pub(crate) fn waits(command: &str) -> bool {
    let bare = bare(command);
    parts(&bare).any(|words| {
        matches!(program(&words), Some("sleep" | "wait" | "watch"))
            || words
                .iter()
                .any(|word| ["--watch", "--wait"].contains(word))
            || program(&words) == Some("tail") && words.iter().any(|word| word.starts_with("-f"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_may_change_something() {
        for (command, wanted) in [
            ("cat a.rs | grep -n fn", 0),
            ("git status && git log -3", 0),
            ("cd src; ls -la 2>/dev/null", 0),
            ("sed -n 1,20p a.rs", 0),
            ("find . -name '*.rs'", 0),
            ("rg 'fn a() -> b; c' 2>&1 | head", 0),
            ("grep \"a > b\" c", 0),
            ("cd /a && python -m pytest tests 2>&1 | tail", 0),
            ("echo a > b", 1),
            ("sed -i s/a/b/ c", 1),
            ("git commit -m 'a; b && c'", 1),
            ("cd a && make", 1),
            ("find . -name a -delete", 1),
            ("pip install x && FOO=1 ./run.sh", 2),
            ("echo \"$(rm a)\"", 1),
            ("python - <<'E'\nimport a; a.b()\nprint(1)\nE\ncat b", 1),
            ("rm a # don't", 1),
            ("for f in *.rs; do cat $f; done", 0),
            ("if [ -f a ]; then rm a; fi", 1),
        ] {
            assert_eq!(changes(command), wanted, "{command}");
        }
    }

    #[test]
    fn finds_the_programs() {
        assert_eq!(
            programs("cd /a && sudo A=1 /usr/bin/curl -s 'x|y' | jq . | jq ."),
            ["cd", "curl", "jq"]
        );
        assert!(waits("sleep 30; curl -s x") && waits("tail -f a.log") && !waits("cat sleep.txt"));
        assert!(installs("sudo apt-get install -y jq") && !installs("cat install.md"));
    }
}
