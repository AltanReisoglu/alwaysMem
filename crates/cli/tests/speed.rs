//! How long an agent waits for its memory once that holds 100,000 steps. Run it on its own:
//!
//!     TMPDIR=/dev/shm SPEED_DIR=/tmp cargo test --release --test speed -- --ignored --nocapture
//!
//! The memory is filled in TMPDIR, and measured in SPEED_DIR, which should be on a real disk.

use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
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

/// How long the disk alone takes to keep one small write for good. A hook needs a few of these.
fn disk(folder: &Path) -> Duration {
    let start = Instant::now();
    let mut file = File::create(folder.join("probe")).unwrap();
    file.write_all(&[7; 4096]).unwrap();
    file.sync_data().unwrap();
    start.elapsed()
}

/// Many disks go on tidying up after a large copy, and stand still for a moment now and then.
fn wait_for_the_disk(folder: &Path) {
    let start = Instant::now();
    let mut calm = 0;
    while calm < 300 && start.elapsed() < Duration::from_secs(20) {
        let is_calm = disk(folder) < Duration::from_millis(20);
        calm = if is_calm { calm + 1 } else { 0 };
        sleep(Duration::from_millis(10));
    }
    println!("the disk was calm after {:.1?}", start.elapsed());
}

/// Everything but the older texts, since a hook doesn't open them. Many disks can't take in 100,000 small files
/// without standing still later, and that would be all that we measure.
fn copy_what_hooks_need(from: &Path, to: &Path) {
    for name in ["events", "content"] {
        fs::create_dir_all(to.join(name)).unwrap();
    }
    let files = |folder: PathBuf| -> Vec<PathBuf> {
        let entries = fs::read_dir(folder).unwrap();
        entries.map(|entry| entry.unwrap().path()).collect()
    };
    let mut chosen = files(from.join("events"));
    chosen.extend(
        files(from.to_owned())
            .into_iter()
            .filter(|path| path.is_file()),
    );
    for month in files(from.join("content")) {
        fs::create_dir(to.join(month.strip_prefix(from).unwrap())).unwrap();
        let mut texts = files(month);
        texts.sort_by_key(|path| fs::metadata(path).unwrap().modified().unwrap());
        chosen.extend(texts.into_iter().rev().take(1_000));
    }
    for path in chosen {
        let copy = to.join(path.strip_prefix(from).unwrap());
        fs::copy(path, &copy).unwrap();
        File::open(copy).unwrap().sync_all().unwrap();
    }
}

fn describe(times: &mut [Duration]) -> String {
    times.sort();
    let at = |percent: usize| times[(times.len() * percent / 100).min(times.len() - 1)];
    format!(
        "median {:.1?}, 95 of 100 within {:.1?}, slowest {:.1?}",
        at(50),
        at(94),
        at(100)
    )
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

    let disk_folder = tempdir_in(env::var("SPEED_DIR").unwrap_or("/tmp".into())).unwrap();
    let folder = disk_folder.path().join("memory");
    copy_what_hooks_need(&filled.path().join("memory"), &folder);
    wait_for_the_disk(disk_folder.path());
    let mut alone = Vec::new();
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
                alone.push(disk(disk_folder.path()));
                hook(&folder, &event)
            })
            .collect();
        println!("{name}: {}", describe(&mut times));
        slowest = slowest.max(times[94]);
    }

    println!("one write to this disk alone: {}", describe(&mut alone));

    let mut store = Store::open(&folder).unwrap();
    let start = Instant::now();
    let found = store
        .history("rapor sunucu", alwaysmem_core::Scope::Everything, 8)
        .unwrap();
    println!("history: {} found in {:.1?}", found.len(), start.elapsed());
    drop(store);
    let folder = filled.path().join("memory");
    fs::remove_file(folder.join("view.sqlite")).unwrap();
    let start = Instant::now();
    Store::open(&folder).unwrap();
    println!("a new view: {:.1?}", start.elapsed());
    // `describe` has sorted them. No hook can be faster than the disk that it has to wait for.
    let most = Duration::from_millis(50) + alone[alone.len() * 94 / 100];
    assert!(slowest < most, "{slowest:?} is more than {most:?}");
}
