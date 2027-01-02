//! An agent that talks with several people doesn't tell one what it learned from another.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

/// It is in everything that belongs to Ali.
const SECRET: &str = "zümrüt";

struct Bot {
    data: TempDir,
    project: TempDir,
    now: u64,
}

impl Bot {
    /// Everything that comes out, and whether it went well.
    fn run(&mut self, person: Option<&str>, arguments: &[&str], input: &Value) -> (String, bool) {
        self.pipe(person, arguments, &input.to_string())
    }

    fn pipe(&mut self, person: Option<&str>, arguments: &[&str], input: &str) -> (String, bool) {
        self.now += 2_000;
        let mut command = Command::new(env!("CARGO_BIN_EXE_alwaysmem"));
        command
            .env("ALWAYSMEM_DIR", self.data.path())
            .env("ALWAYSMEM_PROJECT", "/bot")
            .env("ALWAYSMEM_NOW", self.now.to_string())
            .env("ALWAYSMEM_HIDE_ONE_IN", "0")
            .env_remove("ALWAYSMEM_SKIP_HINTS")
            .env_remove("ALWAYSMEM_PERSON")
            .env_remove("CLAUDE_PROJECT_DIR")
            .current_dir(self.project.path());
        if let Some(person) = person {
            command.args(["--person", person]);
        }
        let mut child = command
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{input}").unwrap();
        let output = child.wait_with_output().unwrap();
        let text = [output.stdout, output.stderr].concat();
        (String::from_utf8(text).unwrap(), output.status.success())
    }

    fn agent(&mut self, person: Option<&str>, moment: &str, mut input: Value) -> String {
        input["session"] = "grup".into();
        if let Some(person) = person {
            input["person"] = person.into();
        }
        let (text, ok) = self.run(None, &["agent", moment], &input);
        assert!(ok, "{text}");
        text
    }

    fn step(&mut self, person: Option<&str>, command: &str, output: &str, ok: bool) -> String {
        let step = json!({"tool": "shell", "input": {"command": command}});
        let before = self.agent(person, "before", step.clone());
        let mut after = step;
        after["output"] = output.into();
        after["ok"] = ok.into();
        before + &self.agent(person, "after", after)
    }

    fn tool(&mut self, person: Option<&str>, name: &str, input: Value) -> (String, bool) {
        self.run(person, &["tool", name], &input)
    }

    fn done(&mut self, person: Option<&str>, name: &str, input: Value) -> Value {
        let (text, ok) = self.tool(person, name, input);
        assert!(ok, "{name}: {text}");
        serde_json::from_str(&text).unwrap()
    }
}

fn files(folder: &Path) -> String {
    let mut all = String::new();
    for entry in fs::read_dir(folder).into_iter().flatten() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.push_str(&files(&path));
        } else {
            all.push_str(&fs::read_to_string(&path).unwrap());
        }
    }
    all
}

/// A bot to which Ali has told a lot.
fn bot() -> Bot {
    let mut it = Bot {
        data: tempdir().unwrap(),
        project: tempdir().unwrap(),
        now: 1_796_104_800_000,
    };
    let ali = Some("ali");
    it.agent(ali, "wake", json!({}));
    it.agent(ali, "message", json!({"text": "Hediye zümrüt olsun."}));
    it.step(ali, "./ara.sh", "zümrüt bulunamadı: error 7", false);
    it.step(ali, "./ara.sh", "zümrüt bulunamadı: error 7", false);
    it.step(ali, "cat /bot/liste.txt", "zümrüt yüzük", true);
    it.agent(
        ali,
        "before",
        json!({"tool": "shell", "input": "./yarim.sh zümrüt"}),
    );
    it.agent(ali, "end", json!({"text": "Zümrüt için söz verdim."}));
    let mut done = |name: &str, input: Value| it.done(ali, name, input);
    done(
        "remember",
        json!({"text": "Hediye zümrüt olacak.", "sources": ["k-3"], "share": false}),
    );
    done(
        "remember",
        json!({"text": "Önce zümrüt fiyatına bak.", "kind": "constraint", "when": "./al.sh", "global": true, "share": false}),
    );
    done(
        "change_task",
        json!({"goal": "zümrüt almak", "purpose": "doğum günü", "next": "zümrüt ara"}),
    );
    for owed in [
        json!({"kind": "promise", "what": "zümrüt haberi", "person": "Ayşe zümrüt", "due": "2026-11-30 09:00"}),
        json!({"kind": "schedule", "what": "zümrüt fiyatı", "schedule": {"at": "00:01", "zone": "UTC"}}),
        json!({"kind": "job", "what": "zümrüt siparişi", "key": "ali/zümrüt", "matches": "./siparis.sh"}),
    ] {
        done("owe", owed);
    }
    done(
        "begin",
        json!({"key": "ali/zümrüt-2", "what": "zümrüt ödemesi"}),
    );
    done("report", json!({"problem": "zümrüt eksik"}));
    done("suggest_preference", json!({"text": "Zümrüt sev."}));
    it.step(ali, "./siparis.sh", "zümrüt yolda", true);
    it
}

#[test]
fn somebody_else_doesnt_hear_it() {
    hears_nothing_of_it(Some("veli"));
}

#[test]
fn nobody_in_particular_doesnt_hear_it() {
    hears_nothing_of_it(None);
}

fn hears_nothing_of_it(other: Option<&str>) {
    let mut it = bot();
    let secret = |text: &str| text.to_lowercase().contains(SECRET);
    {
        let mut heard = String::new();
        heard += &it.agent(other, "wake", json!({"source": "startup"}));
        heard += &it.agent(
            other,
            "message",
            json!({"text": "Hediye ne olsun, fiyatı ne?"}),
        );
        for command in [
            "./ara.sh",
            "./ara.sh",
            "cat /bot/liste.txt",
            "./al.sh",
            "./siparis.sh",
            "./siparis.sh --hizli",
        ] {
            heard += &it.step(other, command, "", false);
        }
        heard += &it.agent(other, "wake", json!({"source": "compact"}));
        heard += &it.agent(other, "end", json!({}));

        // Every tool there is, with all that could name something of Ali's.
        let names: Vec<Value> =
            serde_json::from_str(&it.run(None, &["tools"], &json!({})).0).unwrap();
        for tool in &names {
            let name = tool["name"].as_str().unwrap();
            let mut inputs = Vec::new();
            for id in ["k-3", "n-1", "n-2", "g-1", "y-1", "y-2", "y-3"] {
                inputs.push(json!({"id": id, "text": "başka", "how": "kept", "next": "a"}));
                inputs.push(json!({"key": id, "state": "done"}));
                inputs.push(json!({"key": id}));
                inputs.push(json!({"what": id}));
                inputs.push(json!({"note": id, "problem": "yok"}));
                inputs.push(json!({"id": id}));
            }
            inputs.push(json!({}));
            inputs.push(json!({"query": "hediye fiyat ara siparis"}));
            inputs.push(json!({"query": "hediye fiyat ara siparis", "all_projects": true}));
            inputs.push(json!({"limit": 50, "all_projects": true}));
            inputs.push(json!({"what": "file:/bot/liste.txt"}));
            for (question, what) in [
                ("rests_on", "/bot/liste.txt"),
                ("about", "/bot/liste.txt"),
                ("constraints", ""),
                ("unexplained", ""),
            ] {
                inputs.push(json!({"question": question, "what": what}));
            }
            inputs.push(json!({"text": "Hediye sürpriz.", "sources": ["k-3"]}));
            for input in inputs {
                let named = input.to_string();
                let (text, ok) = it.tool(other, name, input);
                // Only `sources` and ids that name what is Ali's are given, so none of those may work.
                let names_his = ["k-3", "\"n-", "\"g-", "\"y-"]
                    .iter()
                    .any(|id| named.contains(id));
                assert!(
                    !(ok && names_his) || name == "links" || !tool_reads_it(tool, &named),
                    "{name} {named}: {text}"
                );
                heard += &text;
            }
        }
        for command in ["list", "tasks", "status"] {
            let person = other.unwrap_or("kimse");
            heard += &it.run(Some(person), &[command], &json!({})).0;
        }
        heard += &it.run(Some("veli"), &["due", "--all"], &json!({})).0;
        for line in heard.lines() {
            assert!(!secret(line), "{other:?} heard: {line}");
        }
        assert!(!heard.contains("ayşe") && !heard.contains("Ayşe"));
    }
    let files = files(&it.data.path().join("gorunum"));
    assert!(!secret(&files), "{files}");
}

/// Whether the tool has a field for the first name in this input.
fn tool_reads_it(tool: &Value, input: &str) -> bool {
    let input: Value = serde_json::from_str(input).unwrap();
    let fields = &tool["input_schema"]["properties"];
    input
        .as_object()
        .unwrap()
        .keys()
        .all(|field| fields.get(field).is_some())
}

#[test]
fn it_is_still_there_for_its_person_and_for_the_owner() {
    let mut it = bot();
    let wake = it.agent(Some("ali"), "wake", json!({}));
    for text in [
        "Hediye zümrüt olacak",
        "zümrüt almak",
        "zümrüt haberi",
        "zümrüt fiyatı",
        "ali/zümrüt-2",
        "yarim.sh",
    ] {
        assert!(wake.contains(text), "{text}: {wake}");
    }
    // He has just read it, so the step isn't stopped before a while has passed.
    for number in 0..10 {
        it.step(Some("ali"), &format!("cat {number}.txt"), "", true);
    }
    let stopped = it.step(Some("ali"), "./al.sh", "", true);
    assert!(stopped.contains("Önce zümrüt fiyatına bak."), "{stopped}");

    let owner = it.run(None, &["list"], &json!({})).0;
    assert!(owner.contains("(only for ali)\nHediye zümrüt olacak."));
    let due = it.run(None, &["due", "--json"], &json!({})).0;
    assert!(due.contains("\"belongs_to\":\"ali\""), "{due}");

    // Whoever wakes up for nobody in particular learns that somebody is waiting.
    let wake = it.agent(None, "wake", json!({}));
    assert!(
        wake.contains("2 more are due that belong to one person each"),
        "{wake}"
    );
}

#[test]
fn a_job_happens_once_whoever_asks() {
    let mut it = bot();
    let answer = it.agent(
        Some("veli"),
        "before",
        json!({"tool": "shell", "input": {"command": "./siparis.sh"}}),
    );
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["allow"], false);
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("belongs to somebody else"), "{reason}");
}

#[test]
fn sharing_takes_a_word() {
    let mut it = bot();
    let hears = |it: &mut Bot, person: Option<&str>, text: &str| {
        let found = it.done(person, "recall", json!({"query": text}));
        found.to_string().contains(text)
    };
    // The same words from somebody else are news, and say nothing about Ali's note.
    let again = it.done(
        Some("veli"),
        "remember",
        json!({"text": "Hediye zümrüt olacak.", "share": false}),
    );
    assert_eq!(again["new"], true);

    let text = "Depo saat 18:00 kapanır.";
    // Who gets to know it can't be guessed.
    let (asked, ok) = it.tool(Some("ali"), "remember", json!({"text": text}));
    assert!(!ok && asked.contains("`share`"), "{asked}");
    assert!(!hears(&mut it, Some("ali"), text));
    let first = it.done(
        Some("ali"),
        "remember",
        json!({"text": text, "share": false}),
    );
    assert!(!hears(&mut it, Some("veli"), text) && !hears(&mut it, None, text));
    let shared = it.done(
        Some("ali"),
        "remember",
        json!({"text": text, "share": true}),
    );
    assert_ne!(first["id"], shared["id"]);
    for person in [Some("ali"), Some("veli"), None] {
        assert!(hears(&mut it, person, text), "{person:?}");
    }
    // Then Veli can correct it, for everybody.
    let new = "Depo saat 19:00 kapanır.";
    it.done(
        Some("veli"),
        "update",
        json!({"id": shared["id"], "text": new}),
    );
    assert!(hears(&mut it, Some("ali"), new));
    // The view can be built again from the log, and says the same.
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(it.data.path().join(format!("view.sqlite{end}")));
    }
    assert!(hears(&mut it, Some("ali"), new) && !hears(&mut it, Some("veli"), "zümrüt almak"));

    let task = json!({"goal": "taşınma", "purpose": "yeni ofis", "next": "kutu al", "share": true});
    let task = it.done(Some("ali"), "change_task", task);
    let id = &task["task"]["id"];
    it.done(
        Some("veli"),
        "change_task",
        json!({"id": id, "next": "kamyon bul"}),
    );
    let seen = it.done(Some("ali"), "tasks", json!({"id": id}));
    assert_eq!(seen["tasks"][0]["next"], "kamyon bul");
}

#[test]
fn claude_code_and_mcp_know_who_is_there() {
    let mut it = bot();
    let wake = json!({"hook_event_name": "SessionStart", "session_id": "c", "source": "startup"});
    let request = |id: u64, method: &str, parameters: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": parameters}).to_string()
    };
    let hello = json!({"protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"}});
    let recall = json!({"name": "recall", "arguments": {"query": "hediye"}});
    let talk = [
        request(1, "initialize", hello),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        request(2, "tools/call", recall),
    ]
    .join("\n")
        + "\n";
    for (person, hears) in [(Some("ali"), true), (Some("veli"), false), (None, false)] {
        let heard = it.run(person, &["hook"], &wake).0;
        assert_eq!(heard.contains("Hediye zümrüt olacak."), hears, "{heard}");
        let heard = it.pipe(person, &["serve"], &talk).0;
        assert!(heard.contains("\"id\":2"), "{heard}");
        assert_eq!(heard.contains("Hediye zümrüt olacak."), hears, "{heard}");
    }
}

#[test]
fn a_group_hears_only_what_was_said_in_it() {
    let mut it = bot();
    let hears = |it: &mut Bot, person: Option<&str>, text: &str| {
        let answer = it.agent(person, "wake", json!({"source": "startup"}));
        let found = it.done(person, "recall", json!({"query": text}));
        let history = it.done(person, "history", json!({"query": text}));
        let all = format!("{answer}{found}{history}").to_lowercase();
        all.contains(text)
    };
    let group = Some("grup:7");
    it.agent(
        group,
        "message",
        json!({"text": "Toplantı limanda.", "speaker": "ali"}),
    );
    it.agent(
        group,
        "message",
        json!({"text": "Olur, limanda buluşalım.", "speaker": "veli"}),
    );
    it.done(
        group,
        "remember",
        json!({"text": "Toplantı limanda.", "share": false}),
    );
    // What Ali said alone stays out of the group, although he is in it.
    assert!(!hears(&mut it, group, SECRET));
    assert!(!hears(&mut it, Some("veli"), SECRET));
    for (person, wanted) in [
        (group, true),
        (Some("ali"), true),
        (Some("veli"), true),
        (Some("can"), false),
        (Some("grup:8"), false),
        (None, false),
    ] {
        assert_eq!(hears(&mut it, person, "limanda"), wanted, "{person:?}");
    }
    // And who is in it is known from the log.
    fs::remove_file(it.data.path().join("view.sqlite")).unwrap();
    assert!(hears(&mut it, Some("veli"), "limanda"));
    assert!(!hears(&mut it, Some("can"), "limanda"));
}

/// A real agent looked for the message behind a true note, was told that there is none, and held a report back. What it
/// hears now must not depend on what it looks for, or else Veli could find out what Ali has talked about.
#[test]
fn the_history_says_that_it_leaves_talks_out_but_not_which() {
    let mut it = bot();
    it.agent(Some("veli"), "message", json!({"text": "Selam."}));
    let mut ask = |person: Option<&str>, query: &str| {
        let found = it.done(person, "history", json!({"query": query}));
        let steps = found["steps"].as_array().unwrap().len();
        (steps, found["left_out"].as_str().map(str::to_owned))
    };
    let (found, hidden) = ask(Some("veli"), "zümrüt");
    assert_eq!(found, 0);
    assert!(hidden.as_deref().unwrap().contains("no reason to doubt it"));
    assert_eq!(ask(Some("veli"), "hiç söylenmemiş"), (0, hidden.clone()));
    assert_eq!(ask(Some("veli"), "selam"), (1, hidden.clone()));
    assert_eq!(ask(None, "zümrüt"), (0, hidden));

    // Nobody else was talked with, so there is nothing to say.
    let mut alone = Bot {
        data: tempdir().unwrap(),
        project: tempdir().unwrap(),
        now: 1_796_104_800_000,
    };
    for person in [Some("ali"), None] {
        alone.agent(person, "message", json!({"text": "Selam."}));
        let found = alone.done(Some("ali"), "history", json!({"query": "zümrüt"}));
        assert_eq!(found["left_out"], Value::Null, "{found}");
    }
}
