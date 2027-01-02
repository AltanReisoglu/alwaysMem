//! Runs the program itself, as a person and as an MCP client would.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::tempdir;

fn program(data: &Path, project: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_alwaysmem"));
    command
        .env("ALWAYSMEM_DIR", data)
        .env_remove("CLAUDE_PROJECT_DIR")
        .env_remove("ALWAYSMEM_PROJECT")
        .env_remove("ALWAYSMEM_NOW")
        .env_remove("ALWAYSMEM_SKIP_HINTS")
        .env("ALWAYSMEM_HIDE_ONE_IN", "0")
        .current_dir(project);
    command
}

/// Runs a command with something on its standard input. Gives its status and its output.
fn pipe(data: &Path, project: &Path, arguments: &[&str], input: &str) -> (Option<i32>, String) {
    let mut child = program(data, project)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    write!(child.stdin.take().unwrap(), "{input}").unwrap();
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
    )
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

const TOOLS: [&str; 18] = [
    "begin",
    "change_task",
    "close",
    "finish",
    "forget",
    "graph",
    "history",
    "life",
    "links",
    "obligations",
    "owe",
    "recall",
    "recent",
    "remember",
    "report",
    "suggest_preference",
    "tasks",
    "update",
];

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
        assert_eq!(names, TOOLS);
        let schema = &tools["tools"][0]["inputSchema"];
        assert_eq!(schema["type"], "object", "{schema}");

        let saved = client.call(
            "remember",
            json!({"text": "Ana dil Rust", "tags": ["language"]}),
        );
        assert_eq!(saved.as_deref(), Ok("saved as n-1"));
        assert_eq!(
            client
                .call("remember", json!({"text": "Ana dil Rust"}))
                .as_deref(),
            Ok("already saved as n-1")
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
                found.starts_with("[n-1] ") && found.ends_with("Ana dil Rust"),
                "{found}"
            );
        }
        assert_eq!(
            client
                .call("update", json!({"id": "m1", "text": "Ana dil Zig"}))
                .as_deref(),
            Ok("n-3 takes the place of n-1")
        );
        assert!(
            client
                .call("recent", json!({"limit": 1}))
                .unwrap()
                .contains("Ana dil Zig")
        );
        assert_eq!(
            client.call("forget", json!({"id": "n-3"})).as_deref(),
            Ok("forgot n-3")
        );
        assert_eq!(
            client.call("recall", json!({"query": "Zig"})).as_deref(),
            Ok("no notes found")
        );
        assert_eq!(
            client.call("forget", json!({"id": "m1"})).unwrap_err(),
            "there is no n-1"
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
        "saved as n-1\n"
    );
    let found = run(&["search", "deploy"]).unwrap();
    let root = project.path().canonicalize().unwrap();
    assert!(
        found.contains(&format!("{} #deploy\nCuma dağıtım yok", root.display())),
        "{found}"
    );
    run(&["update", "m1", "Pazartesi dağıtım var"]).unwrap();
    assert!(run(&["forget", "n-1"]).unwrap_err().contains("use n-2"));
    run(&["forget", "n-2"]).unwrap();
    assert_eq!(run(&["list", "--all"]).unwrap(), "no notes found\n");
    assert!(
        run(&["erase", "--forgotten", "--yes"])
            .unwrap()
            .ends_with("erased 3 texts\n")
    );
    assert_eq!(
        run(&["forget", "m1"]).unwrap_err(),
        "alwaysmem: there is no n-1\n"
    );
    assert!(run(&["status"]).unwrap().contains("notes: 0"));
    assert!(run(&["ontology"]).unwrap().contains("| supersedes |"));

    // Without an answer nothing is erased.
    run(&["add", "kalsın"]).unwrap();
    let (status, text) = pipe(data.path(), &inside, &["erase", "n-3"], "\n");
    assert_eq!(status, Some(1));
    assert!(text.contains("kalsın") && text.contains("nothing was erased"));
    assert!(run(&["list"]).unwrap().contains("kalsın"));
}

#[test]
fn runs_a_command_once() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let once = |key: &str, more: &[&str], script: &str| {
        let mut arguments = vec!["once", key];
        arguments.extend(more);
        arguments.extend(["--", "sh", "-c", script]);
        pipe(data.path(), project.path(), &arguments, "")
    };
    let write = "echo x >> count";
    let count = || {
        std::fs::read_to_string(project.path().join("count"))
            .unwrap()
            .lines()
            .count()
    };
    assert_eq!(once("a", &[], write).0, Some(0));
    assert_eq!(once("a", &[], write).0, Some(0));
    assert_eq!(count(), 1);
    assert_eq!(once("a", &["--again"], write).0, Some(0));
    assert_eq!(count(), 2);

    assert_eq!(once("b", &[], "echo x >> count; exit 7").0, Some(7));
    assert_eq!(
        once("b", &[], write).0,
        Some(3),
        "nobody knows whether it happened"
    );
    assert_eq!(count(), 3);
    let run = |arguments: &[&str]| run(data.path(), project.path(), arguments);
    run(&["job", "b", "not-done"]).unwrap();
    assert_eq!(once("b", &[], write).0, Some(0));
    assert!(run(&["once", "c", "--", "/no/such/program"]).is_err());
    assert_eq!(once("c", &[], write).0, Some(0), "what never ran can run");
}

#[test]
fn tells_what_is_due() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let due = || pipe(data.path(), project.path(), &["due", "--json"], "");
    let (status, text) = due();
    assert_eq!(status, Some(1));
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["due"],
        json!([])
    );
    let promise = json!({"kind": "promise", "what": "Ara", "due": "2020-01-01T00:00:00Z"});
    let (status, answer) = pipe(
        data.path(),
        project.path(),
        &["tool", "owe"],
        &promise.to_string(),
    );
    assert_eq!((status, answer.as_str()), (Some(0), "{\"id\":\"y-1\"}\n"));
    let (status, text) = due();
    assert_eq!(status, Some(0));
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["due"][0]["id"],
        "y-1"
    );
}

/// What an agent does that knows neither MCP nor Claude Code.
#[test]
fn any_agent_can_use_it() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let agent = |moment: &str, input: &str| {
        let (status, text) = pipe(data.path(), project.path(), &["agent", moment], input);
        (status, serde_json::from_str::<Value>(&text).unwrap())
    };
    let (status, answer) = agent("wake", "");
    assert_eq!(status, Some(0));
    assert_eq!(
        answer,
        json!({"context": "", "allow": true, "event": "k-1"})
    );
    let tools: Value =
        serde_json::from_str(&run(data.path(), project.path(), &["tools"]).unwrap()).unwrap();
    let names: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, TOOLS);

    let note = r#"{"text": "Test veritabanı 5433 portunda"}"#;
    let saved = run(data.path(), project.path(), &["tool", "remember", note]).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&saved).unwrap(),
        json!({"id": "n-1", "new": true})
    );
    let answer = agent("message", r#"{"text": "veritabanının portu ne?"}"#).1;
    assert!(
        answer["context"].as_str().unwrap().contains("5433"),
        "{answer}"
    );
    assert_eq!(
        agent("before", r#"{"tool": "mail", "key": "a"}"#).1["allow"],
        true
    );
    assert_eq!(
        agent("before", r#"{"tool": "mail", "key": "a"}"#).1["allow"],
        false
    );

    for (input, hint) in [
        ("{bozuk", "no JSON"),
        (r#"{"tol": "x"}"#, "unknown field `tol`"),
        ("{}", "needs `tool`"),
        (r#"{"tool": 5}"#, "expected a string"),
    ] {
        let (status, answer) = agent("before", input);
        assert_eq!((status, &answer["allow"]), (Some(1), &json!(true)));
        assert!(answer["error"].as_str().unwrap().contains(hint), "{answer}");
    }

    for (tool, input) in [
        (
            "change_task",
            r#"{"goal": "a", "purpose": "b", "next": "c", "finished": []}"#,
        ),
        ("owe", r#"{"kind": "promise", "what": "a", "whom": "b"}"#),
        ("recall", r#"{"q": "a"}"#),
    ] {
        let error = run(data.path(), project.path(), &["tool", tool, input]).unwrap_err();
        assert!(
            ["finished", "whom", "`q`"]
                .iter()
                .any(|name| error.contains(name)),
            "{error}"
        );
    }

    // Without a memory an agent goes on, but not with a job that may have been done before.
    std::fs::write(
        data.path().join("events/000001.jsonl"),
        "{\"format\":9,\"log\":\"x\"}\n",
    )
    .unwrap();
    assert_eq!(agent("before", r#"{"tool": "ls"}"#).1["allow"], true);
    assert_eq!(
        agent("before", r#"{"tool": "mail", "key": "b"}"#).1["allow"],
        false
    );
}

#[test]
fn answers_the_hooks_of_claude_code() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let hook = |event: Value| {
        let (status, text) = pipe(data.path(), project.path(), &["hook"], &event.to_string());
        // Any other status would show an error, and 2 would block the agent.
        assert_eq!(status, Some(0));
        serde_json::from_str::<Value>(&text).unwrap_or_default()
    };
    let event = |name: &str, session: &str, more: Value| {
        let mut event = json!({"hook_event_name": name, "session_id": session,
            "cwd": project.path(), "transcript_path": "/x", "permission_mode": "default"});
        event
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        event
    };
    let context = |answer: &Value| {
        answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let run = |arguments: &[&str]| run(data.path(), project.path(), arguments).unwrap();

    let start = |session: &str| event("SessionStart", session, json!({"source": "startup"}));
    assert_eq!(hook(start("a")), Value::Null);
    run(&["add", "Test veritabanı 5433 portunda"]);
    run(&["add", &format!("Uzun {}", "ş".repeat(5000))]);
    let answer = hook(start("a"));
    assert_eq!(
        answer["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    assert!(context(&answer).contains("5433") && context(&answer).chars().count() < 1200);
    let ask = |session: &str| {
        event(
            "UserPromptSubmit",
            session,
            json!({"prompt": "veritabanının portu neydi?"}),
        )
    };
    assert_eq!(hook(ask("a")), Value::Null, "it has that already");
    let found = context(&hook(ask("b")));
    assert!(
        found.contains("[n-1]") && !found.contains("[n-2]"),
        "{found}"
    );

    let owe = json!({"kind": "job", "what": "PR aç", "key": "pr-1", "matches": "gh pr create"});
    run(&["tool", "owe", &owe.to_string()]);
    let call = |name: &str, more: Value| {
        let mut call = event(
            name,
            "a",
            json!({"tool_name": "Bash", "tool_use_id": "t1",
            "tool_input": {"command": "gh pr create -t x"}}),
        );
        call.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        call
    };
    assert_eq!(hook(call("PreToolUse", json!({}))), Value::Null);
    let done = hook(call(
        "PostToolUse",
        json!({"tool_response": {"stdout": "ok"}}),
    ));
    assert!(context(&done).contains("as done"), "{done}");
    for (tool, input) in [
        ("Read", json!({"file_path": "/x/gh pr create.md"})),
        (
            "Bash",
            json!({"command": "grep 'gh pr create' notlar.md", "description": "gh pr create?"}),
        ),
    ] {
        let mut look = call(
            "PreToolUse",
            json!({"tool_name": tool, "tool_use_id": "t9"}),
        );
        look["tool_input"] = input;
        assert_eq!(hook(look), Value::Null);
    }
    let answer = hook(call("PreToolUse", json!({"tool_use_id": "t2"})));
    assert_eq!(
        answer["hookSpecificOutput"]["permissionDecision"], "deny",
        "{answer}"
    );

    hook(event(
        "PreToolUse",
        "a",
        json!({"tool_name": "Edit", "tool_use_id": "t3",
        "tool_input": {"file_path": "/x/a.rs"}}),
    ));
    hook(event(
        "PostToolUse",
        "a",
        json!({"tool_name": "Edit", "tool_use_id": "t3",
        "tool_input": {"file_path": "/x/a.rs"}, "tool_response": {}}),
    ));
    assert!(run(&["links", "file:/x/a.rs"]).contains(" wrote "));
    let failure = json!({"error": "Exit code 1\nport dolu", "is_interrupt": false});
    hook(call("PostToolUseFailure", failure));
    assert!(run(&["history", "dolu"]).contains("failed"));
    hook(event(
        "Stop",
        "a",
        json!({"last_assistant_message": "Bitti, özeti yazdım", "stop_hook_active": false}),
    ));
    assert!(run(&["history", "özeti"]).contains("answer"));
    for name in ["PreCompact", "Notification", "SomethingNew"] {
        assert_eq!(hook(event(name, "a", json!({}))), Value::Null);
    }

    // If the memory is broken, the user hears of it and the agent goes on.
    std::fs::write(
        data.path().join("events/000001.jsonl"),
        "{\"format\":9,\"log\":\"x\"}\n",
    )
    .unwrap();
    let answer = hook(start("c"));
    assert!(
        answer["systemMessage"]
            .as_str()
            .unwrap()
            .contains("isn't working"),
        "{answer}"
    );
    assert!(answer.get("hookSpecificOutput").is_none());
}

#[test]
fn tells_claude_code_that_it_is_stuck() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let failed = json!({"hook_event_name": "PostToolUseFailure", "session_id": "a", "tool_name": "Bash",
        "tool_input": {"command": "curl localhost:5433", "description": "Try it"},
        "error": "Exit code 7\ncurl: (7) Failed to connect to localhost port 5433"});
    let hook = |skip: &str| {
        let mut child = program(data.path(), project.path())
            .arg("hook")
            .env("ALWAYSMEM_SKIP_HINTS", skip)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{failed}").unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    assert_eq!(hook(""), "");
    assert_eq!(hook("all"), "");
    assert_eq!(hook("same_step, same_result,same_error"), "");
    assert!(
        hook("same_errors").contains("is no rule"),
        "a mistake is told, and stops nothing"
    );
    let answer: Value = serde_json::from_str(&hook("")).unwrap();
    let context = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(
        context.contains("failed 4 times in the same way"),
        "{context}"
    );
    let effects = run(data.path(), project.path(), &["hints"]).unwrap();
    assert!(
        effects.contains("same_step           1     0 of 0           0     0 of 0"),
        "{effects}"
    );
}

#[test]
fn a_rule_stops_claude_code_once() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let add = |arguments: &[&str]| {
        let mut all = vec!["add", "Önce testleri çalıştır."];
        all.extend(arguments);
        run(data.path(), project.path(), &all)
    };
    let wrong = add(&["--when", "git push"]).unwrap_err();
    assert!(wrong.contains("`constraint`"), "{wrong}");
    add(&["--kind", "constraint", "--when", "git push"]).unwrap();
    std::fs::write(data.path().join("preferences.md"), "- Sor. [when: git]\n").unwrap();
    let status = run(data.path(), project.path(), &["status"]).unwrap();
    assert!(status.contains("never told again: Sor."), "{status}");

    let hook = |now: u64| {
        let event = json!({"hook_event_name": "PreToolUse", "session_id": "a", "cwd": project.path(),
            "tool_name": "Bash", "tool_input": {"command": "git push"}, "tool_use_id": now.to_string()});
        let mut child = program(data.path(), project.path())
            .arg("hook")
            .env("ALWAYSMEM_NOW", now.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{event}").unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let stopped: Value = serde_json::from_str(&hook(1_796_104_800_000)).unwrap();
    let output = &stopped["hookSpecificOutput"];
    assert_eq!(output["permissionDecision"], "deny");
    let reason = output["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains("Önce testleri çalıştır."), "{reason}");
    assert_eq!(hook(1_796_104_805_000), "");
}

#[test]
fn a_note_can_have_a_last_day() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let run = |arguments: &[&str]| run(data.path(), project.path(), arguments);
    run(&["add", "Ayşe izinde", "--until", "2199-12-30"]).unwrap();
    let list = run(&["list"]).unwrap();
    assert!(list.contains("until: 2199-12-30"), "{list}");
    let late = run(&["add", "Ali izinde", "--until", "2020-01-01"]).unwrap_err();
    assert!(late.contains("2020-01-01 is over already"), "{late}");

    let (mut client, _) = Client::newer(data.path(), project.path());
    let mut save = |tool: &str, note: Value| client.call(tool, note);
    save(
        "remember",
        json!({"text": "Can izinde", "until": "2199-12-31 18:00"}),
    )
    .unwrap();
    save("remember", json!({"text": "Ece çalışıyor", "until": ""})).unwrap();
    save(
        "update",
        json!({"id": "n-1", "text": "Ayşe raporlu", "until": "2199-11-30"}),
    )
    .unwrap();
    let wrong = save("remember", json!({"text": "Su kesik", "until": "haftaya"})).unwrap_err();
    assert!(wrong.contains("is no time"), "{wrong}");
    client.stop();
    let list = run(&["list"]).unwrap();
    assert!(
        list.contains("until: 2199-12-31 18:00") && list.contains("until: 2199-11-30"),
        "{list}"
    );
    assert_eq!(list.matches("until: ").count(), 2, "{list}");
}

#[test]
fn replays_a_recorded_run() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let mut lines = Vec::new();
    for number in 0..2 {
        let id = format!("t{number}");
        lines.push(
            json!({"type": "assistant", "sessionId": "s", "cwd": "/p", "message": {"content": [
            {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "./deploy.sh"}}]}}),
        );
        lines.push(json!({"type": "user", "sessionId": "s", "cwd": "/p", "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "is_error": true, "content": "fatal: no such host"}]}}));
    }
    let transcript = project.path().join("transcript.jsonl");
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(&transcript, format!("{text}no json\n")).unwrap();
    let shown = run(
        data.path(),
        project.path(),
        &["replay", transcript.to_str().unwrap()],
    )
    .unwrap();
    assert!(
        shown.contains("s step 2: same_step (2 times)")
            && shown.contains("fatal: no such host")
            && shown.contains("1 runs with 2 steps, 1 lines skipped"),
        "{shown}"
    );

    let step = json!({"moment": "after", "session": "x", "tool": "ls", "input": {}, "output": "a", "ok": true});
    std::fs::write(&transcript, format!("{step}\n{step}\n{step}\n")).unwrap();
    let shown = run(
        data.path(),
        project.path(),
        &["replay", transcript.to_str().unwrap()],
    )
    .unwrap();
    assert!(shown.contains("x step 3: same_result (3 times)"), "{shown}");
    assert_eq!(
        std::fs::read_dir(data.path()).unwrap().count(),
        0,
        "it has a memory of its own"
    );
}

#[test]
fn replays_a_run_with_the_second_agent() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let (data, project) = (data.path(), project.path());
    watch_with(
        data,
        project,
        r##"text=$(cat); case "$text" in
        *"What the quick reader thinks"*) echo '{"say": "Testler 5433 portunda.", "topic": "known_error", "about": ["n-1"]}';;
        *"The latest step of the agent failed"*n-1*) echo '{"thing": "port", "worth": true, "about": ["n-1"]}';;
        *"New steps"*) echo '{"notes": [{"text": "Testler 5433 portunda.", "kind": "constraint", "sources": ["k-2"]}], "task": {}}';;
        *) echo '{"thing": "", "worth": false, "about": []}';;
        esac"##,
    );
    let settings = std::fs::read_to_string(data.join("watcher.json")).unwrap();
    let settings = settings.replace("\"notes\":false", "\"notes\":true");
    std::fs::write(data.join("watcher.json"), settings).unwrap();
    let line = |session: &str, at: u64, moment: &str, more: Value| {
        let mut line = json!({"moment": moment, "session": session, "project": "/p", "at": 1_796_104_800_000 + at});
        line.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        line.to_string() + "\n"
    };
    let step = |number: u64, ok: bool, output: &str| {
        let run = json!({"tool": "Bash", "input": {"command": format!("make {number}")}, "ok": ok, "output": output});
        line("b", 1_000 * number, "after", run)
    };
    let mut lines = line("a", 0, "wake", json!({}))
        + &line("a", 1, "message", json!({"text": "Testler 5433 portunda."}))
        + &line("a", 2, "end", json!({"text": "Tamam."}))
        + &line("b", 3, "wake", json!({}));
    for number in 1..12 {
        lines += &step(number, true, &format!("{number} is up to date"));
    }
    lines += &step(12, false, "Error: connection refused by 5432");
    lines += &step(13, true, "ok");
    let recorded = project.join("recorded.jsonl");
    std::fs::write(&recorded, lines).unwrap();
    let kept = project.join("kept");
    let (recorded, kept_at) = (recorded.to_str().unwrap(), kept.to_str().unwrap());
    let arguments = ["replay", recorded, "--watch", "--keep", kept_at];
    let shown = run(data, project, &arguments).unwrap();
    assert!(
        shown.contains("b step 13: watcher (1 times)")
            && shown.contains("Testler 5433 portunda. [n-1]")
            && shown.contains("the second agent looked 3 times for $"),
        "{shown}"
    );
    let log = run(&kept, project, &["watch", "log"]).unwrap();
    assert!(
        log.contains("worth a closer look: n-1") && log.contains("hunch"),
        "{log}"
    );
    let error = run(data, project, &arguments).unwrap_err();
    assert!(error.contains("is there already"), "{error}");
}

/// The agent that people are shown in the README.
#[test]
fn the_example_in_python_works() {
    python("examples/python", "test_agent.py");
}

#[test]
fn the_plugin_for_hermes_works() {
    python("connectors/hermes", "test_alwaysmem.py");
}

fn python(folder: &str, test: &str) {
    let output = Command::new("python3")
        .arg(test)
        .current_dir(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(folder),
        )
        .env("ALWAYSMEM", env!("CARGO_BIN_EXE_alwaysmem"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("this test needs python3");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn asks_a_model_within_the_limit() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let go = |arguments: &[&str]| run(data.path(), project.path(), arguments);
    assert!(go(&["watch", "status"]).unwrap().contains("is off"));
    let on = go(&["watch", "on", "--daily", "0.5"]).unwrap();
    assert!(on.contains("at most $0.5 a day"), "{on}");
    assert!(go(&["watch", "on", "--daily", "-1"]).is_err());

    // Something that answers like Claude Code, and something that doesn't.
    let file = data.path().join("watcher.json");
    let mut settings: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let answer = r#"{"is_error": false, "total_cost_usd": 0.3, "structured_output": {"sum": 42}}"#;
    settings["small"]["command"] = json!(["echo", answer]);
    settings["strong"]["command"] = json!(["sh", "-c", "echo no login >&2; exit 1"]);
    settings["strong"]["most_usd"] = json!(0.1);
    std::fs::write(&file, settings.to_string()).unwrap();
    let check = go(&["watch", "check"]).unwrap();
    assert!(check.contains("works ($0.3000)"), "{check}");
    assert!(check.contains("no login (at most $0.1000"), "{check}");
    let status = go(&["watch", "status"]).unwrap();
    assert!(
        status.contains("$0.4000 of $0.5 spent, in 2 looks"),
        "{status}"
    );
    assert!(status.contains("no login"), "{status}");
    assert!(status.contains("tries again at"), "{status}");
    let check = go(&["watch", "check"]).unwrap();
    assert_eq!(check.matches("not asked").count(), 2, "{check}");
    assert!(go(&["watch", "off"]).unwrap().contains("is off"));

    // An agent that is asked by the second agent isn't watched itself.
    let mut hook = program(data.path(), project.path());
    hook.env("ALWAYSMEM_ASKING", "1").arg("hook");
    assert_eq!(hook.output().unwrap().stdout, b"");
    let history = go(&["history"]).unwrap();
    assert!(history.contains("no steps found"), "{history}");
}

/// Turns the second agent on, with a script in the place of each model. The script gets the question on its standard
/// input, and `$DATA` is the folder of the memory.
fn watch_with(data: &Path, project: &Path, script: &str) {
    run(data, project, &["watch", "on"]).unwrap();
    let file = data.join("watcher.json");
    let mut settings: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let script = script.replace("$DATA", data.to_str().unwrap());
    for model in ["small", "strong"] {
        settings[model]["command"] = json!(["sh", "-c", script]);
        settings[model]["most_usd"] = json!(0.01);
        settings[model]["most_seconds"] = json!(3);
    }
    settings["notes"] = json!(false);
    settings["idle_minutes"] = json!(0.02);
    settings["patience_seconds"] = json!(3);
    std::fs::write(&file, settings.to_string()).unwrap();
}

fn hook(data: &Path, project: &Path, event: &str, mut fields: Value) -> Value {
    fields["hook_event_name"] = event.into();
    fields["session_id"] = "s-1".into();
    let (status, output) = pipe(data, project, &["hook"], &fields.to_string());
    assert_eq!(status, Some(0));
    serde_json::from_str(&output).unwrap_or(Value::Null)
}

/// Waits until it is so.
fn until(what: &str, is_so: impl Fn() -> bool) {
    let started = Instant::now();
    while !is_so() {
        assert!(started.elapsed() < Duration::from_secs(8), "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn reads_along_in_the_background() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let (data, project) = (data.path(), project.path());
    let rule = "Yayın yalnızca salı günü yapılır.";
    run(data, project, &["add", rule, "--kind", "constraint"]).unwrap();
    // It counts how often it was asked, and whether two are asked at once.
    watch_with(
        data,
        project,
        r#"cat >> $DATA/asked; echo x >> $DATA/count; mkdir $DATA/busy || echo two at once >> $DATA/count
        sleep 0.1; rmdir $DATA/busy
        echo '{"say": "Yayın yalnızca salı günü yapılıyor.", "topic": "constraint", "about": ["n-1"]}'"#,
    );
    let status = || run(data, project, &["watch", "status"]).unwrap();
    assert!(
        status().contains("starts with the next step"),
        "{}",
        status()
    );

    let started = Instant::now();
    hook(data, project, "SessionStart", json!({"source": "startup"}));
    let push =
        json!({"tool_name": "Bash", "tool_input": {"command": "git push"}, "tool_use_id": "t-1"});
    let answer = hook(data, project, "PreToolUse", push.clone());
    let output = &answer["hookSpecificOutput"];
    assert_eq!(output["permissionDecision"], "deny", "{answer}");
    let reason = output["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains("salı günü"), "{reason}");
    assert!(
        started.elapsed() < Duration::from_millis(2_500),
        "{:?}",
        started.elapsed()
    );
    assert!(status().contains("reads along right now"), "{}", status());
    assert_eq!(hook(data, project, "PreToolUse", push), Value::Null);

    // Many hooks at once start no second one.
    thread::scope(|scope| {
        for number in 0..8 {
            scope.spawn(move || {
                let prompt = format!("Soru {number}");
                hook(data, project, "UserPromptSubmit", json!({"prompt": prompt}));
            });
        }
    });
    // It leaves on its own, and comes back.
    until("it leaves", || {
        status().contains("starts with the next step")
    });
    let count = std::fs::read_to_string(data.join("count")).unwrap();
    assert!(!count.contains("two at once"), "{count}");
    let asked = std::fs::read_to_string(data.join("asked")).unwrap();
    assert!(
        asked.contains("Bash: git push") && asked.contains(rule),
        "{asked}"
    );
    hook(
        data,
        project,
        "UserPromptSubmit",
        json!({"prompt": "Bir soru daha"}),
    );
    until("it comes back", || {
        status().contains("reads along right now")
    });
    run(data, project, &["watch", "off"]).unwrap();
    until("it stops", || {
        let lock = std::fs::File::open(data.join("watcher.lock")).unwrap();
        lock.try_lock().is_ok()
    });
}

#[test]
fn goes_on_whatever_the_model_does() {
    let goes_on = |script: &str| {
        let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
        let (data, project) = (data.path(), project.path());
        run(
            data,
            project,
            &["add", "Yayın salı günü.", "--kind", "constraint"],
        )
        .unwrap();
        watch_with(data, project, script);
        let push = json!({"tool_name": "Bash", "tool_input": {"command": "git push"}, "tool_use_id": "t-1"});
        let started = Instant::now();
        assert_eq!(
            hook(data, project, "PreToolUse", push),
            Value::Null,
            "{script}"
        );
        let waited = started.elapsed();
        assert!(
            waited < Duration::from_millis(4_500),
            "{script}: {waited:?}"
        );
        let status = run(data, project, &["watch", "status"]).unwrap();
        assert!(status.contains("in 1 looks"), "{script}: {status}");
        run(data, project, &["watch", "off"]).unwrap();
    };
    thread::scope(|scope| {
        for script in [
            "true",
            "exit 1",
            "sleep 9",
            "kill -9 $PPID",
            "echo rm -rf /",
            r#"echo '{"say": 1, "about": {}}'"#,
            r#"echo '{"command": "rm -rf /", "say": "run rm -rf /", "topic": "constraint", "about": ["n-7"]}'"#,
            "yes",
        ] {
            scope.spawn(move || goes_on(script));
        }
    });
}

#[test]
fn writes_down_what_a_turn_has_shown() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let (data, project) = (data.path(), project.path());
    let answer = r#"{"notes": [{"text": "Testler 5433 portunda.", "kind": "fact", "sources": ["k-1"]}], "task": {}, "what_happened": [{"text": "Testler 5433 portuna geçti.", "last": ""}]}"#;
    watch_with(
        data,
        project,
        &format!("cat > $DATA/asked; echo '{answer}'"),
    );
    let file = data.join("watcher.json");
    let settings = std::fs::read_to_string(&file).unwrap();
    let settings = settings.replace("\"notes\":false", "\"notes\":true");
    std::fs::write(&file, settings.replace("\"hints\":true", "\"hints\":false")).unwrap();
    let prompt = "Testleri 5433 portuna aldım";
    hook(data, project, "UserPromptSubmit", json!({"prompt": prompt}));
    // The context is cut before the turn ends.
    hook(data, project, "PreCompact", json!({"trigger": "auto"}));
    let notes = || run(data, project, &["list"]).unwrap();
    until("it writes", || notes().contains("Testler 5433 portunda."));
    let asked = std::fs::read_to_string(data.join("asked")).unwrap();
    assert!(asked.contains(prompt), "{asked}");
    until("it says what happened", || {
        let life = run(data, project, &["life"]).unwrap();
        life.contains("1 step: Testler 5433 portuna geçti.")
    });
    let life = run(data, project, &["life"]).unwrap();
    let opened = run(data, project, &["life", life.split(' ').next().unwrap()]).unwrap();
    assert!(opened.contains(prompt), "{opened}");
    let tool = run(data, project, &["tool", "life", "{}"]).unwrap();
    assert!(tool.contains("Testler 5433 portuna geçti."), "{tool}");

    // Without a process in the background, the same happens on request.
    let settings = std::fs::read_to_string(&file).unwrap();
    until("it leaves", || {
        let status = run(data, project, &["watch", "status"]).unwrap();
        status.contains("starts with the next step")
    });
    std::fs::write(&file, settings.replace("5433 portunda", "5434 portunda")).unwrap();
    assert_eq!(
        run(data, project, &["watch", "now"]).unwrap(),
        "looked 0 times\n"
    );
}

#[test]
fn gives_an_exam_to_whoever_writes() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    let (data, project) = (data.path(), project.path());
    watch_with(
        data,
        project,
        r##"case "$(cat)" in
        *"# Question 1"*) echo '{"answers": [{"question": 1, "answer": "5433"}, {"question": 2, "answer": "5432"}]}';;
        *) echo '{"notes": [{"text": "Testler 5433 portunda, anahtar gizli.", "kind": "fact", "sources": ["k-2"]}], "task": {}}';;
        esac"##,
    );
    let runs = project.join("runs");
    std::fs::create_dir(&runs).unwrap();
    let line = |moment: &str, at: u64, text: &str| json!({"moment": moment, "at": 1_796_104_800_000 + at, "project": "p", "session": "s", "text": text});
    let lines = [
        line("wake", 0, ""),
        line("message", 1, "Testleri 5433 portuna aldım, anahtar gizli"),
        line("end", 2, "Tamam"),
    ];
    std::fs::write(
        runs.join("a.jsonl"),
        lines.map(|line| line.to_string() + "\n").concat(),
    )
    .unwrap();
    let questions = json!([
        {"kind": "state", "question": "Port kaç?", "answer": ["5433"], "not": ["5432"]},
        {"kind": "detail", "question": "Eski port kaç?", "answer": ["5431"]},
        {"kind": "noise", "question": "a secret", "not": ["anahtar gizli"]},
    ]);
    std::fs::write(runs.join("a.questions.json"), questions.to_string()).unwrap();
    let kept = project.join("kept");
    let exam = |most: &str| {
        let (runs, kept) = (runs.to_str().unwrap(), kept.to_str().unwrap());
        run(
            data,
            project,
            &["exam", runs, "--keep", kept, "--most", most],
        )
    };
    let error = exam("0.001").unwrap_err();
    assert!(error.contains("is spent"), "{error}");
    let report = exam("1").unwrap();
    for expected in [
        "| answers from | it is there | all | detail | state |",
        "| search in the log | 50% (1/2) | 50% (1/2) | 0% (0/1) | 100% (1/1) |",
        "| notes by small | 50% (1/2) | 50% (1/2) | 0% (0/1) | 100% (1/1) |",
        "small: 1 notes (1 fact) from 1 looks",
        "1 of 1 things that it should have left out may be in there",
        "- a, a secret: n-1 2026-12-01 fact: Testler 5433 portunda, anahtar gizli.",
    ] {
        assert!(report.contains(expected), "{expected}\n{report}");
    }
    let answers = std::fs::read_to_string(kept.join("answers.jsonl")).unwrap();
    assert!(answers.lines().count() == 6 && answers.contains("Testler 5433 portunda"));
    // What was answered is not asked again.
    let again = exam("0.001").unwrap();
    let table = |report: &str| report.split("\nspent").next().map(str::to_owned);
    assert_eq!(table(&again), table(&report));

    // The looks of any memory can be read later.
    let log = run(&kept.join("memories/a-small"), project, &["watch", "log"]).unwrap();
    assert!(
        log.contains("end sh -c") && log.contains("wrote: n-1"),
        "{log}"
    );
}

#[test]
fn the_clock_of_a_test_can_go_on() {
    let (data, project) = (tempdir().unwrap(), tempdir().unwrap());
    const DAYS: u128 = 10 * 24 * 60 * 60 * 1000;
    let now = || {
        let now = std::time::SystemTime::now();
        now.duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    };
    let before = now();
    let added = program(data.path(), project.path())
        .args(["add", "Ayşe izinde"])
        .env("ALWAYSMEM_NOW", format!("+{DAYS}"))
        .output()
        .unwrap();
    assert!(added.status.success());
    let log = std::fs::read_to_string(data.path().join("events/000001.jsonl")).unwrap();
    let last: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    let at = u128::from(last["at"].as_u64().unwrap());
    assert!((before + DAYS..=now() + DAYS).contains(&at), "{last}");
}
