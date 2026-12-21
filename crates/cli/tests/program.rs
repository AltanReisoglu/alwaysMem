//! Runs the program itself, as a person and as an MCP client would.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};
use tempfile::tempdir;

fn program(data: &Path, project: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_alwaysmem"));
    command
        .env("ALWAYSMEM_DIR", data)
        .env_remove("CLAUDE_PROJECT_DIR")
        .current_dir(project);
    command
}

/// Runs a command, and returns its output if it succeeds and its error if not.
fn run(data: &Path, project: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = program(data, project).args(arguments).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if output.status.success() {
        Ok(text(output.stdout))
    } else {
        Err(text(output.stderr))
    }
}

struct Client {
    server: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    /// What each request carries, which is how newer clients say who they are.
    meta: Option<Value>,
    next_id: u64,
}

impl Client {
    fn start(data: &Path, project: &Path, meta: Option<Value>) -> Client {
        let mut server = program(data, project)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (input, output) = (
            server.stdin.take(),
            BufReader::new(server.stdout.take().unwrap()),
        );
        Client {
            server,
            input,
            output,
            meta,
            next_id: 1,
        }
    }

    /// A client from before the version of July 2026, which begins with a handshake.
    fn older(data: &Path, project: &Path) -> (Client, Value) {
        let mut client = Client::start(data, project, None);
        let info = json!({"name": "test", "version": "1"});
        let hello =
            json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": info});
        let answer = client.request("initialize", hello);
        client.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        (client, answer)
    }

    fn newer(data: &Path, project: &Path) -> (Client, Value) {
        let meta = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let mut client = Client::start(data, project, Some(meta));
        let answer = client.request("server/discover", json!({}));
        (client, answer)
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn request(&mut self, method: &str, mut parameters: Value) -> Value {
        if let Some(meta) = &self.meta {
            parameters["_meta"] = meta.clone();
        }
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": parameters}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], id, "{answer}");
        assert!(answer.get("error").is_none(), "{answer}");
        answer["result"].clone()
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Result<String, String> {
        let answer = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        let text = answer["content"][0]["text"].as_str().unwrap().to_owned();
        if answer["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }

    /// Closes its input, which has to end the server.
    fn stop(mut self) {
        drop(self.input.take());
        assert!(self.server.wait().unwrap().success());
    }
}

#[test]
fn both_kinds_of_clients_can_use_it() {
    for start in [Client::older, Client::newer] {
        let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
        let (mut client, hello) = start(data.path(), project.path());
        assert!(
            hello["instructions"].as_str().unwrap().contains("Recall"),
            "{hello}"
        );
        assert!(hello["capabilities"]["tools"].is_object(), "{hello}");
        let tools = client.request("tools/list", json!({}));
        let mut names: Vec<&str> = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["forget", "recall", "recent", "remember", "update"]);

        let saved = client.call(
            "remember",
            json!({"text": "Ana dil Rust", "tags": ["language"]}),
        );
        assert_eq!(saved.as_deref(), Ok("saved as m1"));
        assert_eq!(
            client
                .call("remember", json!({"text": "Ana dil Rust"}))
                .as_deref(),
            Ok("already saved as m1")
        );
        client
            .call(
                "remember",
                json!({"text": "Kısa cevap ver", "global": true}),
            )
            .unwrap();
        for query in ["hangi dilde yazıyoruz", "language"] {
            let found = client.call("recall", json!({"query": query})).unwrap();
            assert!(
                found.starts_with("[m1] ") && found.ends_with("Ana dil Rust"),
                "{found}"
            );
        }
        assert_eq!(
            client
                .call("update", json!({"id": "m1", "text": "Ana dil Zig"}))
                .as_deref(),
            Ok("updated m1")
        );
        assert!(
            client
                .call("recent", json!({"limit": 1}))
                .unwrap()
                .contains("Ana dil Zig")
        );
        assert_eq!(
            client.call("forget", json!({"id": "m1"})).as_deref(),
            Ok("forgot m1")
        );
        assert_eq!(
            client.call("recall", json!({"query": "Zig"})).as_deref(),
            Ok("no memories found")
        );
        assert_eq!(
            client.call("forget", json!({"id": "m1"})).unwrap_err(),
            "there is no memory m1"
        );
        assert!(client.call("forget", json!({"id": "bir"})).is_err());
        assert!(client.call("remember", json!({"text": " "})).is_err());
        client.stop();
    }
}

#[test]
fn a_new_session_remembers() {
    let (data, project, other) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let (mut client, _) = Client::older(data.path(), project.path());
    client
        .call("remember", json!({"text": "Test portu 5433"}))
        .unwrap();
    client
        .call(
            "remember",
            json!({"text": "Her portu belgele", "global": true}),
        )
        .unwrap();
    client.stop();

    let (mut client, _) = Client::newer(data.path(), project.path());
    let found = client.call("recall", json!({"query": "port"})).unwrap();
    assert!(found.contains("5433") && found.contains("belgele"));
    client.stop();

    let (mut client, _) = Client::newer(data.path(), other.path());
    assert!(
        !client
            .call("recall", json!({"query": "port"}))
            .unwrap()
            .contains("5433")
    );
    assert!(
        client
            .call("recall", json!({"query": "port", "all_projects": true}))
            .unwrap()
            .contains("5433")
    );
    client.stop();
}

/// A killed server may lose nothing that it said was saved.
#[test]
fn survives_being_killed() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    for round in 1..=10 {
        let (mut client, _) = Client::older(data.path(), project.path());
        client
            .call("remember", json!({"text": format!("tur {round}")}))
            .unwrap();
        client.send(json!({"jsonrpc": "2.0", "id": 99, "method": "tools/call",
            "params": {"name": "remember", "arguments": {"text": format!("yarım {round}")}}}));
        client.server.kill().unwrap();
        client.server.wait().unwrap();
    }
    let listed = run(data.path(), project.path(), &["list", "--limit", "99"]).unwrap();
    for round in 1..=10 {
        assert!(
            listed.lines().any(|line| line == format!("tur {round}")),
            "{listed}"
        );
    }
}

#[test]
fn works_from_a_terminal() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let inside = project.path().join("a/b");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();
    let run = |arguments: &[&str]| run(data.path(), &inside, arguments);

    assert_eq!(
        run(&["add", "Cuma dağıtım yok", "-t", "deploy"]).unwrap(),
        "saved as m1\n"
    );
    let found = run(&["search", "deploy"]).unwrap();
    let root = project.path().canonicalize().unwrap();
    assert!(
        found.contains(&format!("{} #deploy\nCuma dağıtım yok", root.display())),
        "{found}"
    );
    run(&["update", "m1", "Pazartesi dağıtım var"]).unwrap();
    run(&["forget", "1"]).unwrap();
    assert_eq!(run(&["list", "--all"]).unwrap(), "no memories found\n");
    run(&["compact"]).unwrap();
    assert_eq!(
        std::fs::read_to_string(data.path().join("memories.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert_eq!(
        run(&["forget", "m1"]).unwrap_err(),
        "alwaysmem: there is no memory m1\n"
    );
}

#[test]
fn hooks_hand_over_memories() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let hook = |event: Value| {
        let mut child = program(data.path(), project.path())
            .arg("hook")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{event}").unwrap();
        let output = child.wait_with_output().unwrap();
        // Status 2 would block the user's message.
        assert_ne!(output.status.code(), Some(2));
        String::from_utf8(output.stdout).unwrap()
    };
    let context = |event: Value| {
        let answer: Value = serde_json::from_str(&hook(event.clone())).unwrap();
        assert_eq!(
            answer["hookSpecificOutput"]["hookEventName"],
            event["hook_event_name"]
        );
        answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let prompt =
        |text: &str| json!({"hook_event_name": "UserPromptSubmit", "prompt": text, "cwd": "/"});
    let start = json!({"hook_event_name": "SessionStart", "source": "startup"});

    assert_eq!(hook(start.clone()), "");
    run(
        data.path(),
        project.path(),
        &["add", "Test veritabanı 5433 portunda"],
    )
    .unwrap();
    run(
        data.path(),
        project.path(),
        &["add", &format!("Uzun {}", "ş".repeat(2000))],
    )
    .unwrap();

    assert!(context(start.clone()).contains("5433"));
    assert!(context(start).chars().count() < 1200);
    let found = context(prompt("veritabanının portu neydi?"));
    assert!(found.contains("[m1]") && !found.contains("[m2]"), "{found}");
    assert_eq!(hook(prompt("merhaba")), "");
    assert_eq!(hook(json!({"hook_event_name": "Stop"})), "");
}
