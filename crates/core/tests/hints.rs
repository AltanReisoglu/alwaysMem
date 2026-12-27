//! For every rule a run that goes round in circles, and one that looks like it and is fine.

mod common;

use alwaysmem_core::{Author, Count, Hints, Moment, NewNote, NoteKind, Ref, Rule, Scope};
use common::*;
use serde_json::{Value, json};

impl Fixture {
    fn moment(&mut self, moment: Moment, value: Value) -> String {
        self.store.moment(moment, input(value)).unwrap().context
    }

    /// Runs a command, and gives what the agent hears before and after it.
    fn run(&mut self, session: &str, command: &str, output: &str, ok: bool) -> String {
        let step = json!({"session": session, "tool": "Bash", "input": {"command": command}});
        let mut heard = self.moment(Moment::Before, step.clone());
        let mut after = step;
        after["output"] = output.into();
        after["ok"] = ok.into();
        heard.push_str(&self.moment(Moment::After, after));
        self.pass(1_000);
        heard
    }

    fn edit(&mut self, path: &str, text: &str) -> String {
        let step = json!({"session": "a", "tool": "Edit", "harmless": true, "writes": [path], "ok": true,
            "input": {"path": path, "text": text}, "output": "done"});
        self.moment(Moment::After, step)
    }

    fn wake(&mut self, session: &str, source: &str) -> String {
        let wake = json!({"session": session, "source": source});
        self.moment(Moment::Wake, wake)
    }

    /// Steps that have nothing to do with the others.
    fn other_steps(&mut self, count: usize) {
        for number in 0..count {
            let path = format!(
                "cat src/{}.rs",
                self.now.load(std::sync::atomic::Ordering::SeqCst)
            );
            assert_eq!(self.run("a", &path, &format!("satır {number}"), true), "");
        }
    }
}

const REFUSED: &str = "curl: (7) Failed to connect to localhost port 5433: Connection refused";

#[test]
fn the_same_step_fails_again() {
    let mut it = Fixture::new();
    assert_eq!(it.run("a", "curl localhost:5433", REFUSED, false), "");
    assert_eq!(it.run("a", "cat config.toml", "port = 5433", true), "");
    // The memory is opened anew for every step in real life, and the counting has to go on.
    it.reopen();
    let heard = it.run("a", "curl  localhost:5433", REFUSED, false);
    assert!(
        heard.contains("failed 2 times in the same way")
            && heard.contains("(k-2)")
            && heard.contains("refused"),
        "{heard}"
    );
    // It isn't said again and again.
    for _ in 0..9 {
        assert_eq!(it.run("a", "curl localhost:5433", REFUSED, false), "");
    }
    let heard = it.run("a", "curl localhost:5433", REFUSED, false);
    assert!(heard.contains("failed 12 times"), "{heard}");
}

#[test]
fn trying_again_after_a_change_is_fine() {
    let mut it = Fixture::new();
    let failed =
        |number: usize| format!("test sum ... FAILED\nassertion failed: left {number}, right 4");
    for number in 0..6 {
        assert_eq!(it.run("a", "cargo test", &failed(number), false), "");
        assert_eq!(it.edit("src/lib.rs", &number.to_string()), "");
    }
    // A command can change something too.
    assert_eq!(it.run("a", "curl localhost:5433", REFUSED, false), "");
    assert_eq!(it.run("a", "./start-server.sh", "started", true), "");
    assert_eq!(it.run("a", "curl localhost:5433", REFUSED, false), "");
    // The user asked for it.
    it.moment(
        Moment::Message,
        json!({"session": "a", "text": "bir daha dene"}),
    );
    assert_eq!(
        it.run("a", "wget other", "Host not found: other", false),
        ""
    );
}

#[test]
fn waiting_is_fine() {
    let mut it = Fixture::new();
    for _ in 0..10 {
        assert_eq!(
            it.run("a", "sleep 30; gh run view 7", "in progress", true),
            ""
        );
        let poll =
            json!({"tool": "job_poll", "input": {"id": 7}, "output": "in progress", "ok": false});
        assert_eq!(it.moment(Moment::After, poll), "");
    }
}

#[test]
fn different_steps_end_in_the_same_error() {
    let mut it = Fixture::new();
    let error = |line: usize| {
        format!(
            "Traceback (most recent call last):\n  File \"a.py\", line {line}\nModuleNotFoundError: No module named 'yaml'"
        )
    };
    assert_eq!(it.run("a", "python a.py", &error(3), false), "");
    assert_eq!(it.edit("a.py", "import yaml"), "");
    assert_eq!(it.run("a", "python -u a.py", &error(5), false), "");
    assert_eq!(it.run("a", "pip list", "PyYAML 6.0", true), "");
    let heard = it.run("a", "python3 a.py --all", &error(9), false);
    assert!(
        heard.contains("come up 3 times: ModuleNotFoundError: No module named 'yaml'")
            && heard.contains("k-2"),
        "{heard}"
    );
    assert!(
        heard.contains("Edit: path: a.py text: import yaml")
            && heard.contains("Bash: python -u a.py (failed)"),
        "{heard}"
    );
}

#[test]
fn errors_that_come_together_are_told_once() {
    let mut it = Fixture::new();
    let both = "AssertionError: -1 != 1\nZeroDivisionError: division by zero";
    let mut heard = Vec::new();
    for number in 0..5 {
        heard.push(it.run("a", &format!("./run.sh {number}"), both, false));
        it.other_steps(4);
        // Now and then only one of them is there.
        let one = "ZeroDivisionError: division by zero";
        heard.push(it.run("a", &format!("./run.sh {number} --short"), one, false));
        it.other_steps(4);
    }
    let times: Vec<_> = heard.iter().filter(|text| !text.is_empty()).collect();
    assert_eq!(times.len(), 2, "{heard:?}");
    assert!(times[1].contains("come up 7 times"), "{heard:?}");
}

#[test]
fn getting_better_is_fine() {
    let mut it = Fixture::new();
    // The number of errors shrinks, and one of them stays until the end.
    for left in (1..=5).rev() {
        let errors: String = (0..left)
            .map(|number| {
                format!(
                    "error[E0308]: mismatched types in `part_{}`\n",
                    (b'a' + number) as char
                )
            })
            .collect();
        assert_eq!(it.run("a", "cargo check", &errors, false), "");
        assert_eq!(it.edit("src/lib.rs", &left.to_string()), "");
    }
    // These lines are in every failed run, and say nothing about it.
    for number in 0..5 {
        let output =
            format!("wrong value {number}\nerror: test failed\nsome tests failed\nExit code 1");
        assert_eq!(
            it.run("a", &format!("cargo test part_{number}"), &output, false),
            ""
        );
    }
    // These say that something failed and not what, or belong to every run of a part of the tests.
    for number in 0..5 {
        let output = format!(
            "{number} rows\n== [a_long_name.sql] FAIL\nName Stmts Miss Cover Missing\nERROR: Coverage failure: total of 24"
        );
        assert_eq!(it.run("a", "lint a_long_name.sql", &output, false), "");
        assert_eq!(it.edit("a_long_name.sql", &number.to_string()), "");
    }
    // The number that it is about moves.
    for number in 0..5 {
        let output = format!("expected position: 14\nactual position: {number}");
        assert_eq!(it.run("a", "python where.py", &output, false), "");
        assert_eq!(it.edit("where.py", &format!("+{number}")), "");
    }
    // A step that went well can speak of errors.
    for number in 0..5 {
        let output =
            format!("ValueError: is raised when the port is wrong {number}\nValueError: always");
        assert_eq!(
            it.run("a", &format!("cat docs/{number}.md"), &output, true),
            ""
        );
    }
}

#[test]
fn going_round_in_circles() {
    let mut it = Fixture::new();
    let mut heard = String::new();
    for _ in 0..3 {
        heard.push_str(&it.run("a", "git stash", "Saved", true));
        heard.push_str(&it.run("a", "make lint", "clean", true));
        heard.push_str(&it.run("a", "git stash pop", "Dropped", true));
    }
    assert!(
        heard.contains("The last 9 steps were the same 3 steps 3 times over")
            && heard.contains("from k-2 on"),
        "{heard}"
    );
    // It is the same circle wherever one enters it.
    assert_eq!(it.run("a", "git stash", "Saved", true), "");
    it.other_steps(12);
    for _ in 0..2 {
        assert_eq!(it.run("a", "git status", "clean", true), "");
    }
    let heard = it.run("a", "git status", "clean", true);
    assert!(
        heard.contains("the same result 3 times in a row"),
        "{heard}"
    );
}

#[test]
fn doing_the_same_with_other_results_is_fine() {
    let mut it = Fixture::new();
    for number in 0..12 {
        assert_eq!(
            it.run("a", "./next-page.sh", &format!("page {number}"), true),
            ""
        );
        assert_eq!(
            it.run("a", "wc -l out.txt", &format!("{}", number * 100), true),
            ""
        );
    }
}

#[test]
fn a_program_that_was_never_here() {
    let mut it = Fixture::new();
    it.wake("a", "startup");
    let missing = "/bin/bash: line 1: pdftotext: command not found";
    assert_eq!(it.run("a", "pdftotext a.pdf | head", missing, true), "");
    // In the same run it is still in the context.
    assert_eq!(it.run("a", "pdftotext b.pdf", missing, false), "");
    it.wake("b", "startup");
    let heard = it.run("b", "cd docs && pdftotext c.pdf", missing, false);
    assert!(
        heard.contains("`pdftotext` was not found") && heard.contains("k-5, 2026-12-01 09:00"),
        "{heard}"
    );
    // Once is enough, until the agent may have lost it.
    it.other_steps(12);
    assert_eq!(it.run("b", "pdftotext d.pdf", missing, false), "");
    it.wake("b", "compact");
    assert!(
        it.run("b", "pdftotext d.pdf", missing, false)
            .contains("not found")
    );

    it.run("b", "sudo apt-get install poppler-utils", "done", true);
    it.wake("c", "startup");
    assert_eq!(it.run("c", "pdftotext d.pdf", "text", true), "");
}

#[test]
fn a_step_that_never_worked_here() {
    let mut it = Fixture::new();
    it.wake("a", "startup");
    for _ in 0..2 {
        it.run(
            "a",
            "npm run lint",
            "npm ERR! Missing script: \"lint\"",
            false,
        );
    }
    it.wake("b", "startup");
    let heard = it.run(
        "b",
        "npm run lint",
        "npm ERR! Missing script: \"lint\"",
        false,
    );
    assert!(
        heard.contains("failed all 2 times") && heard.contains("Missing script"),
        "{heard}"
    );
    // Something has changed since, so it may work now.
    it.edit("package.json", "lint");
    it.wake("c", "startup");
    assert_eq!(
        it.run(
            "c",
            "npm run lint",
            "npm ERR! Missing script: \"lint\"",
            false
        ),
        ""
    );
}

#[test]
fn nothing_new_between_the_cuts() {
    let mut it = Fixture::new();
    let long = |text: &str| format!("{text} ").repeat(30);
    let mut packets = Vec::new();
    for cut in 0..5 {
        // A timer says the same each time.
        it.moment(Moment::Message, json!({"session": "a", "text": "devam et"}));
        it.run("a", "cat plan.md", &long("plan"), true);
        it.run("a", &format!("grep -c todo {cut}.md"), "0", true);
        packets.push(it.wake("a", "compact"));
    }
    let stuck: Vec<bool> = packets
        .iter()
        .map(|packet| packet.contains("cut 3 times in a row"))
        .collect();
    assert_eq!(stuck, [false, false, false, true, false], "{packets:?}");

    // One new result, and it starts over.
    it.run("a", "cat other.md", &long("other"), true);
    for cut in 0..4 {
        let packet = it.wake("a", "compact");
        assert!(!packet.contains("times in a row"), "{cut}: {packet}");
        it.run("a", "cat plan.md", &long("plan"), true);
    }
    let packet = it.wake("a", "compact");
    assert!(!packet.contains("times in a row"), "{packet}");
}

#[test]
fn what_is_said_is_in_the_log() {
    let mut it = Fixture::new();
    it.store.set_hints(Hints {
        hide_one_in: 1,
        ..Hints::default()
    });
    for _ in 0..3 {
        assert_eq!(
            it.run("a", "curl localhost:5433", REFUSED, false),
            "",
            "it is kept back"
        );
    }
    let log = std::fs::read_to_string(it.path("events/000001.jsonl")).unwrap();
    let hints: Vec<Value> = log
        .lines()
        .filter_map(|line| {
            serde_json::from_str::<Value>(line)
                .unwrap()
                .get("hint")
                .cloned()
        })
        .collect();
    assert_eq!(
        hints,
        [json!({"rule": "same_step", "times": 2, "about": ["k-2"], "held": true})]
    );

    // Rules can be switched off.
    it.store.set_hints(Hints {
        hide_one_in: 0,
        skip: vec![Rule::SameStep],
    });
    for number in 0..15 {
        let output = format!("{number} no such file: {}", "x".repeat(number));
        assert_eq!(it.run("b", "cat x", &output, false), "");
        let heard = it.run("b", "cat y", "no such file: y", false);
        assert!(!heard.contains("in the same way"), "{heard}");
    }
}

#[test]
fn what_was_forgotten_isnt_said() {
    let mut it = Fixture::new();
    it.wake("a", "startup");
    for _ in 0..2 {
        it.run(
            "a",
            "./call.sh",
            "failed: Zeynep Kaya does not answer",
            false,
        );
    }
    let id = add(&mut it.store, "Zeynep Kaya does not answer");
    it.store.forget(id, alwaysmem_core::Author::User).unwrap();
    it.wake("b", "startup");
    let step = json!({"session": "b", "tool": "Bash", "input": {"command": "./call.sh"}});
    assert_eq!(it.moment(Moment::Before, step), "");
    assert!(
        it.store
            .history("call", Scope::Everything, 9)
            .unwrap()
            .iter()
            .all(|step| step.id != Ref::Event(3))
    );
}

#[test]
fn what_came_of_the_hints() {
    let mut it = Fixture::new();
    assert_eq!(it.store.effects().unwrap(), []);
    let count = |all, followed, went_on| Count {
        all,
        followed,
        went_on,
    };
    // In one session the agent goes on as before, and in the other it does something else.
    for session in ["a", "b"] {
        let command = format!("curl localhost:5433/{session}");
        it.run(session, &command, REFUSED, false);
        let heard = it.run(session, &command, REFUSED, false);
        assert!(heard.contains("failed 2 times"), "{heard}");
    }
    it.run("a", "ls", "a.rs", true);
    it.run("a", "curl localhost:5433/a", REFUSED, false);
    it.run("b", "systemctl start db", "started", true);
    it.run("b", "curl localhost:5433/b", "hello", true);

    // The third one is kept from the agent, and nothing comes after it.
    it.store.set_hints(Hints {
        hide_one_in: 1,
        ..Hints::default()
    });
    it.run("c", "curl localhost:5433/c", REFUSED, false);
    it.run("c", "curl localhost:5433/c", REFUSED, false);

    let effects = it.store.effects().unwrap();
    let find = |rule| effects.iter().find(|effect| effect.rule == rule).unwrap();
    let same = find(Rule::SameStep);
    assert_eq!((same.told, same.held), (count(2, 2, 1), count(1, 0, 0)));
    // It is the same after the view was built again.
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(it.path(&format!("view.sqlite{end}")));
    }
    assert_eq!(it.store.effects().unwrap(), effects);
}

#[test]
fn whether_an_error_or_a_rule_changed_anything() {
    let mut it = Fixture::new();
    let error = "ValueError: no such port: 5433";
    for command in ["./a.sh", "./b.sh", "./c.sh"] {
        it.run("a", command, error, false);
    }
    it.run("a", "./d.sh", error, false);
    let rule = NewNote {
        kind: NoteKind::Constraint,
        when: Some("git push".to_owned()),
        ..note("Önce testleri çalıştır.")
    };
    it.store.add(&project(), Author::User, rule).unwrap();
    for (session, first) in [("b", "cargo test"), ("c", "git push")] {
        let push = json!({"session": session, "tool": "Bash", "input": {"command": "git push"}});
        let answer = it.store.moment(Moment::Before, input(push)).unwrap();
        assert!(!answer.allow);
        it.pass(2_000);
        it.run(session, first, "ok", true);
    }
    let effects = it.store.effects().unwrap();
    let told = |rule| {
        effects
            .iter()
            .find(|effect| effect.rule == rule)
            .unwrap()
            .told
    };
    let same = told(Rule::SameError);
    assert_eq!((same.all, same.went_on), (1, 1));
    let rule = told(Rule::Constraint);
    assert_eq!((rule.all, rule.followed, rule.went_on), (2, 2, 1));
}
