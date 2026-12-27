//! Translates the hooks of Claude Code into the five moments that every agent has.
//!
//! Whatever goes wrong here, the agent has to go on. So this never fails: it tells the user instead.

use alwaysmem_core::{Input, Moment, Store};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, project_at, watch};

/// A subagent has a small job, and gets a small packet.
const ROOM_OF_A_SUBAGENT: usize = 3_000;

/// Tools that do nothing outside of the project. Those that aren't here may do a job that must not happen twice.
/// Other agents have hooks of the same form, with tools such as `web_fetch`.
const HARMLESS: &[&str] = &[
    "agent",
    "edit",
    "glob",
    "grep",
    "ls",
    "multiedit",
    "notebookedit",
    "read",
    "task",
    "todowrite",
    "toolsearch",
    "webfetch",
    "websearch",
    "write",
];

#[derive(Deserialize)]
struct Event {
    hook_event_name: String,
    session_id: Option<String>,
    agent_id: Option<String>,
    cwd: Option<String>,
    source: Option<String>,
    prompt: Option<String>,
    tool_name: Option<String>,
    #[serde(default)]
    tool_input: Value,
    #[serde(default)]
    tool_response: Value,
    tool_use_id: Option<String>,
    error: Option<String>,
    last_assistant_message: Option<String>,
}

/// Gives what to print, or `None` if there is nothing to say.
pub fn answer(
    open: impl FnOnce() -> Result<Store>,
    project: Option<String>,
    person: Option<String>,
    input: &str,
) -> Option<String> {
    match try_answer(open, project, person, input) {
        Ok(answer) => answer.map(|answer| answer.to_string()),
        Err(error) => Some(
            json!({"systemMessage": format!("alwaysmem: the memory isn't working, so this goes on without it: {error}")})
                .to_string(),
        ),
    }
}

fn try_answer(
    open: impl FnOnce() -> Result<Store>,
    project: Option<String>,
    person: Option<String>,
    input: &str,
) -> Result<Option<Value>> {
    let event: Event = serde_json::from_str(input)?;
    let name = event.hook_event_name;
    let mut input = Input {
        project: project.or_else(|| project_at(event.cwd.map(Into::into))),
        session: event.session_id,
        agent: event.agent_id,
        person,
        ..Input::default()
    };
    let moment = match name.as_str() {
        "SessionStart" => {
            input.source = event.source;
            Moment::Wake
        }
        "SubagentStart" => {
            input.source = Some("subagent".to_owned());
            input.room = Some(ROOM_OF_A_SUBAGENT);
            Moment::Wake
        }
        "UserPromptSubmit" => {
            input.text = event.prompt;
            Moment::Message
        }
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => {
            let tool = event.tool_name.unwrap_or_default();
            if tool.contains("alwaysmem__") {
                return Ok(None); // The memory doesn't need to remember itself.
            }
            let is_over = name != "PreToolUse";
            input = Input {
                project: input.project,
                session: input.session,
                agent: input.agent,
                person: input.person,
                call: event.tool_use_id,
                ..tool_step(&tool, &event.tool_input, is_over)
            };
            if is_over {
                input.ok = Some(name == "PostToolUse");
                input.output = match event.error {
                    Some(error) => Value::from(error),
                    None => event.tool_response,
                };
            }
            if name == "PreToolUse" {
                Moment::Before
            } else {
                Moment::After
            }
        }
        // The context is about to be cut. What was in it is worth writing down before.
        "PreCompact" => {
            input.source = Some("compact".to_owned());
            Moment::End
        }
        "Stop" | "SubagentStop" => {
            input.text = event.last_assistant_message;
            Moment::End
        }
        _ => return Ok(None),
    };

    let mut store = open()?;
    // Without the second agent, the memory still works.
    let trouble = watch::attend(&mut store).err();
    let answer = store.moment(moment, input)?;
    let mut output = json!({});
    if matches!(moment, Moment::Wake | Moment::End) {
        let mut told = store.refresh()?;
        told.extend(trouble.map(|error| format!("the second agent isn't there: {error}")));
        if !told.is_empty() {
            output["systemMessage"] = format!("alwaysmem: {}", told.join("\n")).into();
        }
    }
    if let Some(reason) = answer.reason.filter(|_| !answer.allow) {
        output["hookSpecificOutput"] = json!({"hookEventName": name, "permissionDecision": "deny",
            "permissionDecisionReason": reason});
    } else if !answer.context.is_empty() {
        output["hookSpecificOutput"] =
            json!({"hookEventName": name, "additionalContext": answer.context});
    }
    let is_empty = output.as_object().is_none_or(|fields| fields.is_empty());
    Ok((!is_empty).then_some(output))
}

/// What a tool of Claude Code does, before it runs or once it is over.
pub fn tool_step(tool: &str, input: &Value, is_over: bool) -> Input {
    let name = tool.to_lowercase().replace('_', "");
    let name = name.as_str();
    let mut step = Input {
        // What a subagent did in the end can be anything.
        harmless: HARMLESS.contains(&name) && !(is_over && matches!(name, "agent" | "task")),
        tool: Some(tool.to_owned()),
        input: input.clone(),
        ..Input::default()
    };
    let path = ["file_path", "notebook_path"]
        .iter()
        .find_map(|field| input[field].as_str())
        .map(str::to_owned);
    match name {
        "read" => step.reads.extend(path),
        "write" | "edit" | "multiedit" | "notebookedit" => step.writes.extend(path),
        _ => {}
    }
    step
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_tool_in_any_spelling() {
        let input = json!({"file_path": "/proje/a.rs"});
        for (tool, reads, writes) in [
            ("Read", 1, 0),
            ("read", 1, 0),
            ("MultiEdit", 0, 1),
            ("multi_edit", 0, 1),
            ("web_fetch", 0, 0),
        ] {
            let step = tool_step(tool, &input, false);
            assert!(step.harmless, "{tool}");
            assert_eq!((step.reads.len(), step.writes.len()), (reads, writes));
        }
        assert!(!tool_step("bash", &json!({"command": "ls"}), false).harmless);
    }
}
