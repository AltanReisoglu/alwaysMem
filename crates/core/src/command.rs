//! Reads what a step is about to run. This goes by the first word of each part of a command, so it is a good guess
//! and no shell.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::trace::{Step, brief};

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

/// Programs that run a text which they are given.
const RUNNING_TEXTS: &[&str] = &[
    "bash", "dash", "eval", "fish", "ksh", "node", "parallel", "perl", "python", "python3", "ruby",
    "sh", "ssh", "su", "watch", "xargs", "zsh",
];

/// With one of these a program only says what it would do.
const ONLY_SAYING: &[&str] = &["--dry-run", "--help"];

/// Whether this input does what the pattern says, and doesn't just name it as `cat send.sh` or a message about it does.
pub(crate) fn does(input: &Value, pattern: &str) -> bool {
    let pattern = squeeze(pattern);
    let Some(command) = text(input) else {
        return brief(input, usize::MAX).contains(&pattern);
    };
    if !squeeze(command).contains(&pattern) {
        return false;
    }
    let is_read_by_a_shell = |line: &str| {
        line.contains("<<")
            && line.split('|').any(|part| {
                program(&words(part)).is_some_and(|first| RUNNING_TEXTS.contains(&first))
            })
    };
    let command = match command.lines().any(is_read_by_a_shell) {
        true => command.to_owned(),
        false => without_texts(command),
    };
    let parts = whole_parts(&command);
    // If no part has it, the pattern itself has several.
    !parts.iter().any(|part| part.contains(&pattern)) && squeeze(&command).contains(&pattern)
        || parts.iter().any(|part| part_does(part, &pattern))
}

fn part_does(part: &str, pattern: &str) -> bool {
    let words = words(part);
    let program = program(&words).unwrap_or_default();
    let is_said = |at: usize| {
        // A text that begins with it may be run. One that has it somewhere in between is about it.
        quote_at(part, at).is_some_and(|open| !self::words(&part[open + 1..at]).is_empty())
    };
    (words.join(" ").starts_with(pattern)
        || !LOOKING.contains(&program)
            && part
                .match_indices(pattern)
                .any(|(at, _)| RUNNING_TEXTS.contains(&program) || !is_said(at)))
        && !ONLY_SAYING.iter().any(|flag| {
            part.match_indices(flag).any(|(at, _)| {
                let after = part[at + flag.len()..].chars().next();
                after.is_none_or(char::is_whitespace) && quote_at(part, at).is_none()
            })
        })
}

/// The commands in a command, each with the texts in its quotes. What a shell runs inside of double quotes is a part
/// of its own.
fn whole_parts(command: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut inner = Vec::new();
    let mut quote = None;
    let mut rest = command.char_indices();
    while let Some((at, c)) = rest.next() {
        let is_run = c == '`' || command[at..].starts_with("$(");
        match (c, quote) {
            ('\\', None | Some('"')) => {
                push(&mut parts, c);
                if let Some((_, next)) = rest.next() {
                    push(&mut parts, next);
                }
                continue;
            }
            (_, Some('"')) if is_run => {
                let from = at + if c == '`' { 1 } else { 2 };
                let length = length_of_run(&command[from..], c == '`');
                inner.extend(whole_parts(&command[from..from + length]));
                push(&mut parts, ' ');
                while rest.offset() <= from + length && rest.next().is_some() {}
                continue;
            }
            ('\'' | '"', None) => quote = Some(c),
            (_, Some(open)) if c == open => quote = None,
            ('\n' | ';' | '&' | '|' | '(' | ')' | '`', None) => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        push(&mut parts, c);
    }
    if quote.is_some() {
        // An apostrophe in a comment is no quote.
        parts = command
            .split(['\n', ';', '&', '|', '(', ')'])
            .map(|part| part.replace(['\'', '"'], " "))
            .collect();
    }
    parts.extend(inner);
    parts.iter().map(|part| squeeze(part)).collect()
}

fn push(parts: &mut [String], c: char) {
    if let Some(last) = parts.last_mut() {
        last.push(c);
    }
}

/// How long it goes on until the bracket or the backtick that ends it.
fn length_of_run(text: &str, is_backtick: bool) -> usize {
    let mut depth = 0;
    for (at, c) in text.char_indices() {
        match c {
            '`' if is_backtick => return at,
            '(' if !is_backtick => depth += 1,
            ')' if !is_backtick && depth == 0 => return at,
            ')' if !is_backtick => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

/// Where the quote opened that this place is in.
fn quote_at(part: &str, place: usize) -> Option<usize> {
    let mut open: Option<(usize, char)> = None;
    let mut escaped = false;
    for (at, c) in part[..place].char_indices() {
        match (c, open) {
            _ if std::mem::take(&mut escaped) => {}
            ('\\', None | Some((_, '"'))) => escaped = true,
            ('\'' | '"', None) => open = Some((at, c)),
            (_, Some((_, quote))) if c == quote => open = None,
            _ => {}
        }
    }
    open.map(|(at, _)| at)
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

/// Programs that send something to others with these words after them.
const SENDING: &[(&str, &[&str])] = &[
    (
        "aws",
        &[
            "cp",
            "deploy",
            "invoke",
            "put-object",
            "send-message",
            "sync",
        ],
    ),
    ("az", &["create", "delete", "deploy", "update"]),
    ("cargo", &["publish", "yank"]),
    ("docker", &["push"]),
    ("firebase", &["deploy"]),
    ("fly", &["deploy"]),
    ("gcloud", &["create", "delete", "deploy", "update"]),
    ("gem", &["push"]),
    (
        "gh",
        &[
            "close", "comment", "create", "delete", "edit", "merge", "review", "upload",
        ],
    ),
    ("git", &["push", "send-email"]),
    ("helm", &["install", "rollback", "uninstall", "upgrade"]),
    (
        "kubectl",
        &["apply", "create", "delete", "patch", "rollout", "scale"],
    ),
    ("netlify", &["deploy"]),
    ("npm", &["deprecate", "publish", "unpublish"]),
    ("pnpm", &["publish"]),
    ("terraform", &["apply", "destroy"]),
    ("tofu", &["apply", "destroy"]),
    ("twine", &["upload"]),
    ("vercel", &["--prod", "deploy"]),
    ("yarn", &["publish"]),
];

/// Words in the name of a tool that does the same.
const SENDING_TOOLS: &[&str] = &[
    "book", "buy", "comment", "deploy", "email", "invite", "mail", "merge", "order", "pay", "post",
    "publish", "push", "reply", "send", "transfer", "tweet", "upload",
];

/// Whether others will notice this step, so that it can't be taken back.
pub(crate) fn reaches_out(step: &Step) -> bool {
    if step.key.is_some() {
        return true;
    }
    if step.harmless {
        return false;
    }
    let Some(command) = text(&step.input) else {
        let name = step.tool.as_deref().unwrap_or_default();
        return name
            .split(|c: char| !c.is_ascii_alphabetic())
            .flat_map(words_of_a_name)
            .any(|word| SENDING_TOOLS.contains(&word.as_str()));
    };
    let bare = bare(command);
    parts(&bare).any(|words| {
        let has = |flags: &[&str]| words.iter().any(|word| flags.contains(word));
        match program(&words) {
            Some("mail" | "mailx" | "msmtp" | "mutt" | "sendmail" | "ssh" | "sftp" | "scp") => true,
            Some("rsync") => words.iter().any(|word| word.contains(':')),
            Some("curl" | "wget" | "http" | "xh") => {
                has(&[
                    "-d",
                    "-F",
                    "-T",
                    "--data",
                    "--data-binary",
                    "--data-raw",
                    "--form",
                    "--json",
                    "--post-data",
                    "--upload-file",
                    "POST",
                    "PUT",
                    "PATCH",
                    "DELETE",
                    "-XPOST",
                    "-XPUT",
                    "-XPATCH",
                    "-XDELETE",
                ]) && !command.contains("//localhost")
                    && !command.contains("//127.0.0.1")
            }
            Some(program) => SENDING
                .iter()
                .any(|(name, what)| *name == program && has(what)),
            None => false,
        }
    })
}

/// `sendMessage` has two words.
fn words_of_a_name(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut was_small = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && was_small {
            words.push(String::new());
        }
        was_small = c.is_ascii_lowercase();
        words
            .last_mut()
            .expect("there is always one")
            .push(c.to_ascii_lowercase());
    }
    words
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
    fn knows_a_command_from_a_word_about_it() {
        let report = "./report.sh";
        for (command, pattern, wanted) in [
            ("./report.sh 'all good'", report, true),
            ("\"./report.sh\" today", report, true),
            ("cd a && timeout 9 ./report.sh", report, true),
            ("bash -c 'cd a; FOO=1 ./report.sh'", report, true),
            ("bash -lc \"echo now, then ./report.sh\"", report, true),
            ("echo \"$(./report.sh today)\"", report, true),
            (
                "./send.sh ali \"it says: $(cat a; ./report.sh)\" b",
                report,
                true,
            ),
            ("bash <<'E'\n./report.sh\nE", report, true),
            (
                "python -c \"os.system('gh pr create')\"",
                "gh pr create",
                true,
            ),
            ("gh pr create -t 'what --help says'", "gh pr create", true),
            ("./send.sh ali \"now\"", "send.sh ali \"now", true),
            ("a.sh && b.sh", "a.sh && b.sh", true),
            ("./report.sh # don't", report, true),
            (
                "./send.sh ali 'I publish it with ./report.sh at six'",
                report,
                false,
            ),
            ("./send.sh ali \"Done; ./report.sh ran\"", report, false),
            (
                "./send.sh ali \"say \\\"a\\\" (./report.sh)\"",
                report,
                false,
            ),
            (
                "./send.sh ali \"$(cat <<'E'\n./report.sh ran\nE\n)\"",
                report,
                false,
            ),
            ("cat > notes.md <<E\n./report.sh\nE", report, false),
            ("./report.sh --help", report, false),
            ("gh pr create --dry-run -t a", "gh pr create", false),
            ("ls; cat ./report.sh", report, false),
        ] {
            assert_eq!(does(&command.into(), pattern), wanted, "{command}");
        }
    }

    #[test]
    fn knows_what_others_will_notice() {
        let step = |tool: &str, input: Value| Step {
            tool: Some(tool.to_owned()),
            input,
            ..Step::default()
        };
        for (command, wanted) in [
            ("cd /a && git push origin main", true),
            ("gh pr create --title a", true),
            ("gh pr view 3", false),
            ("curl -s https://a.dev/b", false),
            ("curl -X POST https://a.dev/b -d a=1", true),
            ("curl -X POST http://localhost:3000/b", false),
            ("rsync -a src/ host:/srv", true),
            ("rsync -a src/ dst/", false),
            ("cargo test && cargo publish", true),
            ("echo git push", false),
            ("git commit -m 'git push'", false),
        ] {
            let step = step("Bash", serde_json::json!({"command": command}));
            assert_eq!(reaches_out(&step), wanted, "{command}");
        }
        for (tool, wanted) in [
            ("mcp__slack__send_message", true),
            ("sendEmail", true),
            ("mcp__db__query", false),
            ("postpone", false),
        ] {
            assert_eq!(reaches_out(&step(tool, Value::Null)), wanted, "{tool}");
        }
        let mut edit = step("Edit", Value::Null);
        edit.harmless = true;
        assert!(!reaches_out(&edit));
        edit.key = Some("a/1".to_owned());
        assert!(reaches_out(&edit));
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
