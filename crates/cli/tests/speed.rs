//! How long an agent waits for its memory once that holds 100,000 steps. Run it on its own:
//!
//!     TMPDIR=/dev/shm SPEED_DIR=/tmp cargo test --release --test speed -- --ignored --nocapture
//!
//! The memory is filled in TMPDIR, and measured in SPEED_DIR, which should be on a real disk.

use std::env;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use alwaysmem_core::{Author, Context, Input, Moment, NewNote, Store};
use serde_json::{Value, json};
use tempfile::{tempdir, tempdir_in};

const STEPS: usize = 100_000;
const NOTES: usize = 2_000;
const WORDS: [&str; 12] = [
    "liman",
    "sunucu",
    "test",
    "derleme",
    "rapor",
    "dosya",
    "hata",
    "sürüm",
    "ayar",
    "kullanıcı",
    "tablo",
    "istek",
];

fn hook(folder: &Path, event: &Value) -> Duration {
    let start = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_alwaysmem"))
        .args(["--project", "/p", "hook"])
        .env("ALWAYSMEM_DIR", folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    write!(child.stdin.take().unwrap(), "{event}").unwrap();
    assert!(child.wait().unwrap().success());
    start.elapsed()
}

#[test]
#[ignore = "it takes a minute, and says nothing without --release"]
fn with_a_hundred_thousand_steps() {
    let filled = tempdir().unwrap();
    let start = Instant::now();
    let mut store = Store::open(filled.path().join("memory")).unwrap();
    let context = Context {
        project: Some("/p".into()),
        ..Context::default()
    };
    let word = |number: usize| WORDS[number % WORDS.len()];
    for number in 0..NOTES {
        let note = NewNote {
            text: format!(
                "{} {} için {number} numaralı bilgi",
                word(number),
                word(number / 7)
            ),
            ..NewNote::default()
        };
        store.add(&context, Author::Agent, note).unwrap();
    }
    for number in 0..STEPS / 2 {
        let step = |more: Value| -> Input {
            let mut step = json!({"project": "/p", "session": format!("s{}", number / 500), "tool": "Bash",
                "call": number.to_string(), "input": {"command": format!("cat src/{}/{number}.rs", word(number))}});
            step.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            serde_json::from_value(step).unwrap()
        };
        store.moment(Moment::Before, step(json!({}))).unwrap();
        let output =
            format!("{} {} satır {number}\n", word(number / 3), word(number / 5)).repeat(8);
        store
            .moment(Moment::After, step(json!({"output": output, "ok": true})))
            .unwrap();
    }
    drop(store);
    println!("filled in {:.1?}", start.elapsed());

    let disk = tempdir_in(env::var("SPEED_DIR").unwrap_or("/tmp".into())).unwrap();
    let copied = Command::new("cp")
        .arg("-r")
        .arg(filled.path().join("memory"))
        .arg(disk.path())
        .status();
    assert!(copied.unwrap().success());
    let folder = disk.path().join("memory");
    assert!(
        Command::new("sync")
            .arg("-f")
            .arg(&folder)
            .status()
            .unwrap()
            .success()
    );

    // The first ones carry the cost of the copy.
    for _ in 0..20 {
        hook(
            &folder,
            &json!({"hook_event_name": "PreToolUse", "tool_name": "Bash"}),
        );
    }
    let mut slowest = Duration::ZERO;
    for (name, more) in [
        ("SessionStart", json!({"source": "startup"})),
        (
            "UserPromptSubmit",
            json!({"prompt": "sunucunun limanı hangi ayarda, rapor nerede?"}),
        ),
        (
            "PreToolUse",
            json!({"tool_name": "Bash", "tool_input": {"command": "cargo test"}}),
        ),
        (
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_input": {"command": "cargo test"}, "tool_response": "ok"}),
        ),
    ] {
        let mut times: Vec<Duration> = (0..100)
            .map(|number| {
                let mut event =
                    json!({"hook_event_name": name, "session_id": format!("x{number}")});
                event
                    .as_object_mut()
                    .unwrap()
                    .extend(more.as_object().unwrap().clone());
                hook(&folder, &event)
            })
            .collect();
        times.sort();
        println!(
            "{name}: median {:.1?}, 95 of 100 within {:.1?}, slowest {:.1?}",
            times[50], times[94], times[99]
        );
        slowest = slowest.max(times[94]);
    }

    let mut store = Store::open(&folder).unwrap();
    let start = Instant::now();
    let found = store
        .history("rapor sunucu", alwaysmem_core::Scope::Everything, 8)
        .unwrap();
    println!("history: {} found in {:.1?}", found.len(), start.elapsed());
    drop(store);
    std::fs::remove_file(folder.join("view.sqlite")).unwrap();
    let start = Instant::now();
    Store::open(&folder).unwrap();
    println!("a new view: {:.1?}", start.elapsed());
    assert!(slowest < Duration::from_millis(50), "{slowest:?}");
}
