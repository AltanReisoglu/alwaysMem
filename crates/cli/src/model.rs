//! Asks a model. It is any command that takes text on its standard input and prints JSON, so alwaysMem works with every
//! provider and never gets to see a key.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use alwaysmem_core::Problem;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Set while a model is asked. It can be an agent itself, and must not remember what it is asked by its own memory.
pub const ASKING: &str = "ALWAYSMEM_ASKING";

/// An answer longer than this is none.
const MOST_BYTES: u64 = 4 * 1024 * 1024;
const MOST_CHARACTERS_OF_A_PROBLEM: usize = 300;

/// How to ask one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// A program and its arguments. `{system}`, `{schema}` and `{most}` stand for the instructions, the JSON schema of
    /// the answer, and the most dollars that this call may cost. Without the first two they go in with the text.
    pub command: Vec<String>,
    /// The most that a call is expected to cost, in dollars. It counts as spent if nobody says what it really was.
    #[serde(default)]
    pub most_usd: f64,
    #[serde(default = "a_minute_and_a_half")]
    pub most_seconds: u64,
}

fn a_minute_and_a_half() -> u64 {
    90
}

impl Model {
    /// Claude Code with the login that it has. It gets no tools, no settings, and leaves no session behind.
    pub fn claude(name: &str, most_usd: f64) -> Model {
        // `--bare` would be shorter, but doesn't take the login of a subscription.
        let command = "claude -p --model {model} --effort low --system-prompt {system} --json-schema {schema} \
                       --output-format json --tools {nothing} --safe-mode --setting-sources {nothing} \
                       --strict-mcp-config --no-session-persistence --max-budget-usd {most}";
        Model {
            command: command
                .split_whitespace()
                .map(|part| match part {
                    "{model}" => name.to_owned(),
                    "{nothing}" => String::new(),
                    other => other.to_owned(),
                })
                .collect(),
            most_usd,
            most_seconds: a_minute_and_a_half(),
        }
    }

    pub fn name(&self) -> String {
        let after = |flag: &str| {
            let at = self.command.iter().position(|part| part == flag)?;
            self.command.get(at + 1).cloned()
        };
        after("--model").unwrap_or_else(|| self.command.join(" "))
    }

    pub fn most(&self) -> u64 {
        millionths(self.most_usd)
    }

    pub fn ask(&self, folder: &Path, system: &str, schema: &Value, text: &str) -> Asked {
        let schema = schema.to_string();
        let has = |what: &str| self.command.iter().any(|part| part.contains(what));
        let mut input = String::new();
        if !has("{system}") {
            input.push_str(system);
            input.push_str("\n\n");
        }
        if !has("{schema}") {
            input.push_str("Answer with JSON alone, of this schema:\n");
            input.push_str(&schema);
            input.push_str("\n\n");
        }
        input.push_str(text);
        // In one go, so that nothing in the instructions is taken for a place of its own.
        let fill = |part: &String| match part.as_str() {
            "{system}" => system.to_owned(),
            "{schema}" => schema.clone(),
            other => other.replace("{most}", &self.most_usd.to_string()),
        };
        let command: Vec<String> = self.command.iter().map(fill).collect();
        let limit = Duration::from_secs(self.most_seconds);
        match run(&command, folder, input, limit) {
            Ok(output) => read(&output),
            Err(problem) => Asked::failed(problem.text, problem.is_down),
        }
    }
}

/// What came of a call.
#[derive(Debug, PartialEq)]
pub struct Asked {
    pub answer: Result<Value, Problem>,
    /// In millionths of a dollar, if the command says so.
    pub spent: Option<u64>,
}

impl Asked {
    fn failed(problem: impl Into<String>, is_down: bool) -> Asked {
        let problem: String = problem.into();
        Asked {
            answer: Err(Problem {
                text: problem.chars().take(MOST_CHARACTERS_OF_A_PROBLEM).collect(),
                is_down,
            }),
            spent: None,
        }
    }
}

fn down(text: impl Into<String>) -> Problem {
    Problem {
        text: text.into(),
        is_down: true,
    }
}

pub fn millionths(dollars: f64) -> u64 {
    // Rounded up, so that many small sums don't add up to nothing.
    (dollars.max(0.0) * 1_000_000.0).ceil() as u64
}

/// Runs a command until it ends or the time is over. Gives what it printed.
fn run(
    command: &[String],
    folder: &Path,
    input: String,
    limit: Duration,
) -> Result<String, Problem> {
    let Some((program, arguments)) = command.split_first() else {
        return Err(down("no command is set for the model"));
    };
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir(folder)
        .env(ASKING, "1")
        // Claude Code would pay double to keep a question in its cache that nobody asks again.
        .env("DISABLE_PROMPT_CACHING", "1")
        // It would also ask a second time, for a title of the session.
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        // Together with whatever it starts itself, so that all of it can be stopped.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| down(format!("{program} can't be started: {error}")))?;
    let mut stdin = child.stdin.take().expect("it is piped");
    // It may not read all of it, and that is its own business.
    thread::spawn(move || _ = stdin.write_all(input.as_bytes()));
    let output = collect(child.stdout.take().expect("it is piped"));
    let errors = collect(child.stderr.take().expect("it is piped"));

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < limit => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", child.id())])
                    .status();
                _ = child.kill();
                _ = child.wait();
                return Err(Problem {
                    text: format!("no answer within {} seconds", limit.as_secs()),
                    is_down: false,
                });
            }
            Err(error) => return Err(down(error.to_string())),
        }
    };
    // Something that it started may still hold on to its output.
    let rest = Duration::from_millis(500);
    let output = output.recv_timeout(rest).unwrap_or_default();
    if status.success() || is_answer(&output) {
        return Ok(output);
    }
    let errors = errors.recv_timeout(rest).unwrap_or_default();
    let said = [errors.trim(), output.trim()]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("it said nothing");
    Err(down(format!("{program} ended with {status}: {said}")))
}

fn collect(from: impl Read + Send + 'static) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        _ = from.take(MOST_BYTES).read_to_end(&mut bytes);
        _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receiver
}

/// Claude Code ends with an error when a limit is reached, and still says in JSON what it spent.
fn is_answer(output: &str) -> bool {
    serde_json::from_str::<Value>(output).is_ok_and(|value| value["is_error"].is_boolean())
}

/// Takes the answer out of what Claude Code prints. Anything else has to be the answer itself.
fn read(output: &str) -> Asked {
    let Some(value) = json(output) else {
        return Asked::failed(format!("the answer is no JSON: {}", output.trim()), false);
    };
    if !value["is_error"].is_boolean() {
        return Asked {
            answer: Ok(value),
            spent: None,
        };
    }
    let spent = value["total_cost_usd"].as_f64().map(millionths);
    let text = value["result"].as_str().unwrap_or_default();
    let asked = if value["is_error"] == true {
        let kind = value["subtype"].as_str().unwrap_or("error");
        Asked::failed(format!("{kind}: {text}"), true)
    } else if value["structured_output"].is_object() {
        Asked {
            answer: Ok(value["structured_output"].clone()),
            spent: None,
        }
    } else if let Some(answer) = json(text) {
        Asked {
            answer: Ok(answer),
            spent: None,
        }
    } else {
        Asked::failed(format!("the answer is no JSON: {text}"), false)
    };
    Asked { spent, ..asked }
}

/// Small models like to put a fence around it.
fn json(text: &str) -> Option<Value> {
    let text = text.trim();
    let text = match text.strip_prefix("```") {
        Some(inner) => inner
            .trim_start_matches("json")
            .rsplit_once("```")
            .map_or(inner, |(inside, _)| inside),
        None => text,
    };
    serde_json::from_str(text).ok().filter(Value::is_object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shell(script: &str) -> Model {
        Model {
            command: ["sh", "-c", script].map(str::to_owned).to_vec(),
            most_usd: 0.01,
            most_seconds: 1,
        }
    }

    fn ask(model: &Model) -> Asked {
        model.ask(
            &std::env::temp_dir(),
            "Be brief.",
            &json!({"type": "object"}),
            "Hello",
        )
    }

    #[test]
    fn takes_any_command() {
        let asked = ask(&shell(
            "printf '{\"heard\": \"%s\"}' \"$(tr '\\n\"' ' .')\"",
        ));
        let heard = asked.answer.unwrap()["heard"].as_str().unwrap().to_owned();
        assert!(heard.starts_with("Be brief."), "{heard}");
        assert!(
            heard.contains("{.type.:.object.}") && heard.ends_with("Hello"),
            "{heard}"
        );
        assert_eq!(asked.spent, None);
    }

    #[test]
    fn fills_in_what_the_command_asks_for() {
        let model = Model {
            command: [
                "sh",
                "-c",
                "printf '{\"system\": \"%s\", \"most\": %s, \"input\": \"%s\"}' \"$0\" \"$1\" \"$(cat)\"",
                "{system}",
                "{most}",
                "{schema}",
            ]
            .map(str::to_owned)
            .to_vec(),
            most_usd: 0.01,
            most_seconds: 1,
        };
        let answer = ask(&model).answer.unwrap();
        assert_eq!(
            answer,
            json!({"system": "Be brief.", "most": 0.01, "input": "Hello"})
        );
    }

    #[test]
    fn reads_claude_code() {
        let claude = |value: Value| read(&value.to_string());
        let fine = claude(
            json!({"is_error": false, "total_cost_usd": 0.0005896, "structured_output": {"a": 1}}),
        );
        assert_eq!(fine.answer, Ok(json!({"a": 1})));
        assert_eq!(fine.spent, Some(590));
        let text = claude(
            json!({"is_error": false, "total_cost_usd": 0.1, "result": "```json\n{\"a\": 2}\n```"}),
        );
        assert_eq!(text.answer, Ok(json!({"a": 2})));
        let limit = claude(
            json!({"is_error": true, "subtype": "success", "total_cost_usd": 0, "result": "You've hit your limit"}),
        );
        let problem = limit.answer.unwrap_err();
        assert_eq!(problem.text, "success: You've hit your limit");
        assert!(problem.is_down);
        assert_eq!(limit.spent, Some(0));
        let refused =
            claude(json!({"is_error": false, "total_cost_usd": 0.2, "result": "I won't"}));
        assert!(refused.answer.is_err());
        assert_eq!(refused.spent, Some(200_000));
    }

    #[test]
    fn gets_over_a_model_that_fails() {
        for (script, said) in [
            ("echo Hello", "the answer is no JSON: Hello"),
            ("echo '[1]'", "the answer is no JSON: [1]"),
            ("true", "the answer is no JSON"),
            ("echo no login >&2; exit 3", "no login"),
            ("sleep 9", "no answer within 1 seconds"),
            // It answers and leaves something running behind it.
            ("sleep 9 & echo oops; exit 1", "ended with"),
        ] {
            let started = Instant::now();
            let problem = ask(&shell(script)).answer.unwrap_err().text;
            assert!(problem.contains(said), "{script}: {problem}");
            assert!(started.elapsed() < Duration::from_secs(5), "{script}");
        }
        let missing = Model {
            command: vec!["no-such-program-here".to_owned()],
            ..shell("")
        };
        assert!(
            ask(&missing)
                .answer
                .unwrap_err()
                .text
                .contains("can't be started")
        );
    }
}
