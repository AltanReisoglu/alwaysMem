//! Runs a command at most once, for scripts and for agents that only know a shell.

use std::process::{Command, ExitCode};

use alwaysmem_core::{Author, Begin, Context, JobState, Store, clock};

use crate::Result;

/// The status for a job that nobody knows the end of.
const UNKNOWN: u8 = 3;

pub fn run(
    store: &mut Store,
    context: &Context,
    key: &str,
    again: bool,
    command: &[String],
) -> Result<ExitCode> {
    let key = match store.begin(context, Author::Code, key, Some(&command.join(" ")), again)? {
        Begin::Go(key) => key,
        Begin::Done(job) => {
            eprintln!(
                "alwaysmem: {:?} was done already, at {}",
                job.key,
                clock::local(job.at)
            );
            return Ok(ExitCode::SUCCESS);
        }
        Begin::Unknown(job) => {
            eprintln!(
                "alwaysmem: {:?} began at {} and nobody knows what came of it. Find out whether it happened, and then \
                 run: alwaysmem job {:?} done, or not-done",
                job.key,
                clock::local(job.at),
                job.key
            );
            return Ok(ExitCode::from(UNKNOWN));
        }
    };
    let mut finish = |state| store.finish(context, Author::Code, &key, state, None);
    let (program, arguments) = command.split_first().ok_or("there is no command to run")?;
    match Command::new(program).args(arguments).status() {
        Ok(status) if status.success() => {
            finish(JobState::Done)?;
            Ok(ExitCode::SUCCESS)
        }
        Ok(status) => {
            // It may have got as far as doing it.
            finish(JobState::Unknown)?;
            eprintln!(
                "alwaysmem: the command failed ({status}), so nobody knows whether the job was done. Find out, and then \
                 run: alwaysmem job {key:?} done, or not-done"
            );
            let code = status.code().and_then(|code| u8::try_from(code).ok());
            Ok(ExitCode::from(code.unwrap_or(1)))
        }
        Err(error) => {
            finish(JobState::NotDone)?; // It never ran.
            Err(format!("{program}: {error}").into())
        }
    }
}
