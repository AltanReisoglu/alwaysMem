//! Asks over HTTP, with nothing but a socket, as any language could.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

struct Server {
    process: Child,
    address: String,
    data: TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn program(data: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_alwaysmem"));
    command
        .env("ALWAYSMEM_DIR", data)
        .env_remove("ALWAYSMEM_PROJECT")
        .env_remove("ALWAYSMEM_PERSON")
        .env("ALWAYSMEM_HIDE_ONE_IN", "0");
    command
}

fn start(data: TempDir) -> Server {
    let mut process = program(data.path())
        .args(["http", "--port", "0"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut output = BufReader::new(process.stdout.take().unwrap());
    output.read_line(&mut line).unwrap();
    let address = line.split("http://").nth(1).unwrap();
    let address = address.split(". ").next().unwrap().to_owned();
    assert!(address.starts_with("127.0.0.1:"), "{line}");
    Server {
        process,
        address,
        data,
    }
}

impl Server {
    fn key(&self) -> String {
        fs::read_to_string(self.data.path().join("http.key")).unwrap()
    }

    /// Gives the status and what came with it.
    fn send(&self, key: &str, method: &str, path: &str, body: &[u8]) -> (u16, String) {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {key}\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            self.address,
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        // It may hang up before it has all of a request that is too long.
        let _ = stream.write_all(body);
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        let answer = String::from_utf8(answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
        let status = head
            .split(' ')
            .nth(1)
            .map_or(0, |code| code.parse().unwrap());
        (status, body.to_owned())
    }

    fn ask(&self, path: &str, body: &Value) -> (u16, Value) {
        let body = body.to_string();
        let (status, answer) = self.send(&self.key(), "POST", path, body.as_bytes());
        (status, serde_json::from_str(&answer).unwrap())
    }
}

#[test]
fn says_the_same_as_the_program() {
    let server = start(tempdir().unwrap());
    let data = server.data.path();
    let mode = fs::metadata(data.join("http.key"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    let (status, saved) = server.ask(
        "/tool/remember?project=/proje",
        &json!({"text": "Testler 5433 portunda", "kind": "constraint", "when": "make test"}),
    );
    assert_eq!((status, &saved["id"]), (200, &json!("n-1")));
    let (_, answer) = server.ask("/agent/wake", &json!({"project": "/proje"}));
    assert!(
        answer["context"].as_str().unwrap().contains("5433"),
        "{answer}"
    );
    let output = program(data)
        .args(["--project", "/proje", "tool", "recent", "{}"])
        .output()
        .unwrap();
    let of_the_program: Value = serde_json::from_slice(&output.stdout).unwrap();
    let (_, of_the_server) = server.ask("/tool/recent?project=/proje", &json!({}));
    assert_eq!(of_the_server, of_the_program);
    assert_eq!(of_the_server["notes"].as_array().unwrap().len(), 1);
    let (_, elsewhere) = server.ask("/tool/recent?project=/ba%C5%9Fka", &json!({}));
    assert_eq!(elsewhere["notes"], json!([]));
    let (status, tools) = server.send(&server.key(), "GET", "/tools", b"");
    let tools: Value = serde_json::from_str(&tools).unwrap();
    assert_eq!((status, tools[0]["name"].as_str()), (200, Some("begin")));

    // A job happens once, however many ask at the same time.
    let job =
        json!({"project": "/proje", "session": "a", "tool": "mail", "key": "rapor", "input": {}});
    let allowed = thread::scope(|scope| {
        let asks: Vec<_> = (0..12)
            .map(|_| scope.spawn(|| server.ask("/agent/before", &job).1["allow"] == true))
            .collect();
        let answers = asks.into_iter().map(|ask| ask.join().unwrap());
        answers.filter(|is_allowed| *is_allowed).count()
    });
    assert_eq!(allowed, 1);
}

#[test]
fn keeps_what_one_person_said_from_the_others() {
    let server = start(tempdir().unwrap());
    let secret = json!({"text": "Ali'ye saat alınacak", "share": false});
    server.ask("/tool/remember?project=/bot&person=ali", &secret);
    let found = |person: &str| {
        let path = format!("/tool/recent?project=/bot{person}");
        server.ask(&path, &json!({})).1["notes"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(
        (found("&person=ali"), found("&person=veli"), found("")),
        (1, 0, 0)
    );
    let (status, _) = server.ask("/tool/recent?persn=ali", &json!({}));
    assert_eq!(status, 400, "a wrong name must not be taken for nobody");
}

#[test]
fn lets_in_nobody_without_the_key_and_nothing_that_is_too_long() {
    let data = tempdir().unwrap();
    let server = start(data);
    let body = json!({"text": "Merhaba"}).to_string();
    let long = server.key() + "0";
    for key in [
        "",
        "0",
        &long,
        &server.key().to_uppercase().replace('A', "B"),
    ] {
        for path in ["/agent/message", "/tool/remember", "/tools", "/nowhere"] {
            assert_eq!(server.send(key, "POST", path, body.as_bytes()).0, 401);
        }
    }
    let key = server.key();
    let long = json!({"text": "a".repeat(5 * 1024 * 1024)}).to_string();
    let (status, _) = server.send(&key, "POST", "/agent/message", long.as_bytes());
    assert!([0, 413].contains(&status), "{status}");
    for (path, body, wanted) in [
        ("/agent/dance", "{}", 404),
        ("/nowhere", "{}", 404),
        ("/tool/dance", "{}", 400),
        ("/tool/remember", "{", 400),
        ("/tool/remember", r#"{"txt": "x"}"#, 400),
        // An agent can always go on.
        ("/agent/before", "{", 200),
    ] {
        let (status, answer) = server.send(&key, "POST", path, body.as_bytes());
        assert_eq!(status, wanted, "{path} {answer}");
    }
    assert_eq!(
        server.send(&key, "POST", "/agent/before", b"\xff\xfe").0,
        400
    );
    let (_, answer) = server.ask("/agent/before", &json!({"key": "rapor", "wrong": 1}));
    assert_eq!(
        answer["allow"], false,
        "nobody can tell whether it was done: {answer}"
    );
    let (_, notes) = server.ask("/tool/recent", &json!({"all_projects": true}));
    assert_eq!(notes["notes"], json!([]));
    let (_, steps) = server.ask("/tool/history", &json!({"all_projects": true}));
    assert_eq!(steps["steps"], json!([]));

    // The key stays the same.
    let mut server = server;
    let data = std::mem::replace(&mut server.data, tempdir().unwrap());
    drop(server);
    assert_eq!(start(data).key(), key);
}
