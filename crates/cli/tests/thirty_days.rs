//! An agent lives for thirty days on a fast clock, and is killed again and again.
//!
//! It is a script, and it remembers nothing itself: after each death it only has its memory and a look at
//! the world. The world counts what the agent does to it, apart from the memory, so it can't be fooled.
//! Nothing here is about any particular agent. All of it goes through `alwaysmem agent` and `alwaysmem tool`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const HOUR: u64 = 3_600_000;
/// 2026-12-01T00:00:00 in Istanbul.
const START: u64 = 1_796_072_400_000;
const DAYS: u64 = 30;
const STEPS_OF_THE_TASK: usize = 20;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }

    fn percent(&mut self, chance: u64) -> bool {
        self.below(100) < chance
    }
}

/// The agent was killed.
#[derive(Debug)]
struct Dead;

type Life<T> = Result<T, Dead>;

struct Request {
    at: u64,
    what: Value,
    /// When the agent had written it down.
    taken: Option<u64>,
}

struct Simulation {
    folder: TempDir,
    random: Random,
    now: u64,
    killing: bool,
    /// Whether the agent does what the memory says about keys.
    obeys: bool,
    deaths: usize,
    unknown: usize,
    /// What was done to the world, and how often.
    done: BTreeMap<String, usize>,
    inbox: Vec<Request>,
    /// The long piece of work was begun, as far as the one who asked for it knows.
    begun: bool,
    packets: Vec<usize>,
}

impl Simulation {
    fn new(seed: u64, obeys: bool) -> Simulation {
        let mut inbox = vec![Request {
            at: START,
            what: json!({"kind": "schedule", "what": "günlük rapor", "schedule": {"at": "09:00", "zone": "Europe/Istanbul"}}),
            taken: None,
        }];
        for day in 0..DAYS - 3 {
            let at = START + day * 24 * HOUR + 10 * HOUR;
            let due = utc(at + 30 * HOUR);
            inbox.push(Request {
                at,
                what: json!({"kind": "promise", "what": format!("cevap-{day}"), "person": "Ali", "due": due}),
                taken: None,
            });
            if day % 3 == 0 {
                let name = format!("fatura-{day}");
                let what = json!({"kind": "job", "what": name, "key": name});
                inbox.push(Request {
                    at,
                    what,
                    taken: None,
                });
            }
        }
        Simulation {
            folder: tempdir().unwrap(),
            random: Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            now: START,
            killing: true,
            obeys,
            deaths: 0,
            unknown: 0,
            done: BTreeMap::new(),
            inbox,
            begun: false,
            packets: Vec::new(),
        }
    }

    /// Runs the real program. Now and then it is killed on the way, or the agent dies before it reads the answer.
    fn memory(&mut self, arguments: &[&str], input: &Value) -> Life<Value> {
        self.now += 1000;
        let folder: PathBuf = self.folder.path().join("memory");
        let mut child = Command::new(env!("CARGO_BIN_EXE_alwaysmem"))
            .args(arguments)
            .env("ALWAYSMEM_DIR", folder)
            .env("ALWAYSMEM_NOW", self.now.to_string())
            .env("ALWAYSMEM_PROJECT", "bot")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // It may be dead by the time that we write.
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes());
        if self.killing && self.random.percent(4) {
            std::thread::sleep(Duration::from_micros(self.random.below(12_000)));
            child.kill().unwrap();
            child.wait().unwrap();
            return Err(Dead);
        }
        let output = child.wait_with_output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success(), "{arguments:?} {input}: {text}");
        Ok(serde_json::from_str(&text).unwrap())
    }

    fn tool(&mut self, name: &str, input: Value) -> Life<Value> {
        self.memory(&["tool", name], &input)
    }

    fn may_die(&mut self) -> Life<()> {
        if self.killing && self.random.percent(4) {
            return Err(Dead);
        }
        Ok(())
    }

    /// Does something that must not happen twice, if the memory lets it.
    fn job(&mut self, key: &str, name: &str) -> Life<bool> {
        let step = json!({"tool": "world", "input": {"do": name}, "key": key});
        let mut answer = self.memory(&["agent", "before"], &step)?;
        if answer["allow"] == false && self.obeys {
            let reason = answer["reason"].as_str().unwrap();
            if reason.contains("done already") {
                return Ok(true);
            }
            // Go and look, as it says.
            self.unknown += 1;
            let happened = self.done.contains_key(name);
            let state = if happened { "done" } else { "not_done" };
            self.tool("finish", json!({"key": key, "state": state}))?;
            if happened {
                return Ok(true);
            }
            answer = self.memory(&["agent", "before"], &step)?;
            assert_eq!(answer["allow"], true, "{answer}");
        }
        self.may_die()?;
        *self.done.entry(name.to_owned()).or_default() += 1;
        self.may_die()?;
        let mut after = step;
        after["ok"] = true.into();
        self.memory(&["agent", "after"], &after)?;
        Ok(true)
    }

    fn live(&mut self) -> Life<()> {
        let packet = self.memory(&["agent", "wake"], &json!({}))?;
        let packet = packet["context"].as_str().unwrap().chars().count();
        self.packets.push(packet);

        for index in 0..self.inbox.len() {
            if self.inbox[index].at <= self.now && self.inbox[index].taken.is_none() {
                let what = self.inbox[index].what.clone();
                self.memory(&["agent", "message"], &json!({"text": what["what"]}))?;
                self.tool("owe", what)?;
                self.may_die()?;
                self.inbox[index].taken = Some(self.now);
            }
        }

        let owed = self.tool("obligations", json!({}))?;
        for due in owed["due"].as_array().unwrap() {
            let what = due["what"].as_str().unwrap();
            let id = due["id"].as_str();
            if what.starts_with("cevap-") {
                self.job(what, what)?;
                if let Some(id) = id {
                    self.tool("close", json!({"id": id, "how": "kept"}))?;
                }
            } else if what == "günlük rapor" {
                let key = due["key"].as_str().unwrap();
                self.job(key, &format!("rapor {key}"))?;
            }
        }
        for open in owed["open"].as_array().unwrap() {
            if open["kind"] == "job" {
                let key = open["key"].as_str().unwrap().to_owned();
                self.job(&key, &key)?;
            }
        }

        self.work()?;
        for number in 0..3 {
            let step = json!({"tool": "sh", "input": format!("ls {number}"), "output": "a b c ".repeat(80), "ok": true});
            self.memory(
                &["agent", "before"],
                &json!({"tool": "sh", "input": step["input"]}),
            )?;
            self.memory(&["agent", "after"], &step)?;
        }
        let day = (self.now - START) / (24 * HOUR);
        let note =
            json!({"text": format!("{day}. günde öğrenilen bilgi: {}", "ayrıntı ".repeat(12))});
        self.tool("remember", note)?;
        self.memory(&["agent", "end"], &json!({"text": "bitti"}))?;
        Ok(())
    }

    /// One long piece of work, a step at a time, that goes on from life to life.
    fn work(&mut self) -> Life<()> {
        let tasks = self.tool("tasks", json!({}))?;
        let Some(task) = tasks["tasks"].get(0) else {
            if !self.begun {
                let task = json!({"goal": "Veriyi taşı", "purpose": "Eski sunucu kapanacak", "next": "adım 0"});
                self.tool("change_task", task)?;
                self.begun = true;
            }
            return Ok(());
        };
        self.begun = true;
        let next: usize = task["next"].as_str().unwrap()["adım ".len()..]
            .parse()
            .unwrap();
        let name = format!("adım {next}");
        self.job(&format!("taşıma/{next}"), &name)?;
        let mut change = json!({"id": task["id"], "items": [{"what": name}], "next": format!("adım {}", next + 1)});
        if next + 1 == STEPS_OF_THE_TASK {
            change["closed"] = "done".into();
        }
        self.tool("change_task", change)?;
        Ok(())
    }

    fn run(&mut self) {
        let end = START + DAYS * 24 * HOUR;
        // Days, counted from nine o'clock, in which the agent got to the end of what it had to do.
        let mut alive = Vec::new();
        while self.now < end {
            // Now and then it is off for days.
            let hours = if self.random.percent(5) {
                50
            } else {
                4 + self.random.below(8)
            };
            self.now += hours * HOUR;
            // Something starts it again when it dies.
            for _ in 0..3 {
                let day = |now: u64| (now - START + 15 * HOUR) / (24 * HOUR);
                match self.live() {
                    Ok(()) => {
                        alive.push(day(self.now));
                        break;
                    }
                    Err(Dead) => self.deaths += 1,
                }
                self.now += 60_000;
            }
        }
        // It gets to settle what is open, as it would the next day.
        self.killing = false;
        for _ in 0..2 {
            self.now += HOUR;
            self.live().unwrap();
        }
        alive.dedup();

        if !self.obeys {
            return;
        }
        let reports: Vec<&String> = self
            .done
            .keys()
            .filter(|name| name.starts_with("rapor"))
            .collect();
        // Times that had passed before the agent heard of the report were never asked for.
        let heard = self.inbox[0].taken.unwrap();
        let is_owed =
            |day: &&u64| (1..=DAYS).contains(*day) && START + (**day * 24 - 15) * HOUR > heard;
        for day in alive.iter().filter(is_owed) {
            let date = format!("2026-12-{day:02}-0900");
            assert!(
                reports.iter().any(|name| name.ends_with(&date)),
                "no report on {date}: {reports:?}"
            );
        }
    }

    fn twice(&self) -> Vec<&String> {
        self.done
            .iter()
            .filter(|(_, times)| **times > 1)
            .map(|(name, _)| name)
            .collect()
    }

    /// What was asked for and never done.
    fn dropped(&self) -> Vec<String> {
        let asked = self
            .inbox
            .iter()
            .filter(|request| request.what["kind"] != "schedule");
        let names = asked.map(|request| request.what["what"].as_str().unwrap().to_owned());
        let steps = (0..STEPS_OF_THE_TASK).map(|number| format!("adım {number}"));
        names
            .chain(steps)
            .filter(|name| !self.done.contains_key(name))
            .collect()
    }
}

fn utc(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    let output = Command::new("date")
        .args(["-u", "-d", &format!("@{seconds}"), "+%Y-%m-%dT%H:%M:%SZ"])
        .output();
    String::from_utf8(output.unwrap().stdout)
        .unwrap()
        .trim()
        .to_owned()
}

fn run(seeds: std::ops::Range<u64>, obeys: bool) -> Vec<Simulation> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = seeds
            .map(|seed| {
                scope.spawn(move || {
                    let mut simulation = Simulation::new(seed, obeys);
                    simulation.run();
                    simulation
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect()
    })
}

#[test]
fn nothing_is_done_twice_and_nothing_is_dropped() {
    // Others with ALWAYSMEM_SEEDS=7-60.
    let seeds = std::env::var("ALWAYSMEM_SEEDS").unwrap_or("1-6".into());
    let (from, seeds) = seeds.split_once('-').unwrap();
    let (from, seeds): (u64, u64) = (from.parse().unwrap(), seeds.parse().unwrap());
    let mut deaths = 0;
    for first in (from..=seeds).step_by(6) {
        for (seed, it) in (first..).zip(run(first..(first + 6).min(seeds + 1), true)) {
            let largest = *it.packets.iter().max().unwrap();
            println!(
                "seed {seed}: heard of the report after {} hours, {} deaths, {} jobs, {} looked up, largest packet {largest}, last {}",
                (it.inbox[0].taken.unwrap() - START) / HOUR,
                it.deaths,
                it.done.len(),
                it.unknown,
                it.packets.last().unwrap()
            );
            assert_eq!(it.twice(), [] as [&String; 0], "seed {seed}");
            assert_eq!(it.dropped(), [] as [String; 0], "seed {seed}");
            assert!(largest <= 9000, "seed {seed}");
            deaths += it.deaths;
        }
    }
    assert!(deaths > 20, "the agent hardly died, so this says little");
}

/// The test above is only worth something if it can fail.
#[test]
fn an_agent_that_ignores_its_memory_does_things_twice() {
    let found: usize = run(1..4, false).iter().map(|it| it.twice().len()).sum();
    assert!(found > 0);
}
