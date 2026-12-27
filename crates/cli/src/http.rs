//! The five moments and the tools over HTTP, for agents that can't start a program: those in a container, or in a
//! language where that is hard. It is the same JSON as with `alwaysmem agent` and `alwaysmem tool`.
//!
//! Whoever wants in has to know a key, which only the owner of the memory can read. By default nothing but this
//! computer gets to ask at all. It isn't encrypted.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use alwaysmem_core::{Context, Listener, Moment};
use axum::Router;
use axum::extract::rejection::{QueryRejection, StringRejection};
use axum::extract::{DefaultBodyLimit, Path as Name, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, mcp, read_json, tools};

const KEY: &str = "http.key";
/// In bytes. A step with a longer output has to cut it before.
const LONGEST_REQUEST: usize = 4 * 1024 * 1024;
/// A step can wait for the second agent for a few seconds, and others shouldn't have to wait for that.
const AT_ONCE: usize = 16;

struct Server {
    directory: PathBuf,
    key: String,
}

/// Who is asking, for a tool. The moments have this in their JSON.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Who {
    project: Option<String>,
    session: Option<String>,
    agent: Option<String>,
    person: Option<String>,
}

/// Serves until it is stopped.
pub fn serve(directory: &Path, address: IpAddr, port: u16) -> Result<()> {
    let key = key(directory)?;
    let server = Arc::new(Server {
        directory: directory.to_owned(),
        key,
    });
    let router = Router::new()
        .route("/agent/{moment}", post(agent))
        .route("/tool/{name}", post(tool))
        .route("/tools", get(|| async { Json(mcp::describe()) }))
        .layer(DefaultBodyLimit::max(LONGEST_REQUEST))
        .layer(middleware::from_fn_with_state(server.clone(), check))
        .with_state(server);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(AT_ONCE)
        .build()?
        .block_on(async {
            let listener = tokio::net::TcpListener::bind(SocketAddr::new(address, port)).await?;
            println!(
                "Listening on http://{}. The key is in {}.",
                listener.local_addr()?,
                directory.join(KEY).display()
            );
            if !address.is_loopback() {
                println!(
                    "Others can reach this address. It isn't encrypted, and whoever has the key can read and change \
                     everything in this memory."
                );
            }
            axum::serve(listener, router).await?;
            Ok(())
        })
}

/// The key of this memory. The first time, it is made up.
fn key(directory: &Path) -> Result<String> {
    let path = directory.join(KEY);
    match fs::read_to_string(&path) {
        Ok(key) if key.trim().len() >= 32 => return Ok(key.trim().to_owned()),
        Ok(_) => return Err(format!("{} has no key of 32 characters", path.display()).into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::create_dir_all(directory)?;
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let key: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    // Never half of it, and never for anybody else to read.
    let new = directory.join(format!("{KEY}.new"));
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?
        .write_all(key.as_bytes())?;
    fs::rename(&new, &path)?;
    Ok(key)
}

/// Lets nobody in without the key.
async fn check(State(server): State<Arc<Server>>, request: Request, next: Next) -> Response {
    let given = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if given.is_some_and(|given| is_same(given.trim(), &server.key)) {
        return next.run(request).await;
    }
    let problem = format!(
        "send the key: `Authorization: Bearer ...`. It is in {KEY}, in the folder of the memory"
    );
    refuse(StatusCode::UNAUTHORIZED, &problem)
}

/// Takes as long for a wrong key as for the right one.
fn is_same(one: &str, other: &str) -> bool {
    let pairs = one.bytes().zip(other.bytes());
    one.len() == other.len() && pairs.fold(0, |all, (one, other)| all | (one ^ other)) == 0
}

fn refuse(status: StatusCode, problem: &str) -> Response {
    (status, Json(json!({"error": problem}))).into_response()
}

/// The memory works with files, and may wait for the second agent. So every request gets a thread and a store.
async fn apart(work: impl FnOnce() -> Response + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(work).await {
        Ok(response) => response,
        Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "the memory broke down"),
    }
}

async fn agent(
    State(server): State<Arc<Server>>,
    Name(moment): Name<String>,
    body: std::result::Result<String, StringRejection>,
) -> Response {
    let moment = match moment.as_str() {
        "wake" => Moment::Wake,
        "message" => Moment::Message,
        "before" => Moment::Before,
        "after" => Moment::After,
        "end" => Moment::End,
        _ => {
            let problem = "the moments are wake, message, before, after and end";
            return refuse(StatusCode::NOT_FOUND, problem);
        }
    };
    let body = match body {
        Ok(body) => body,
        Err(error) => return refuse(error.status(), &error.body_text()),
    };
    apart(move || {
        let open = || crate::open(Some(server.directory.clone()));
        // As with the program, the answer says whether the agent may go on, even if something went wrong.
        let (answer, _) = crate::answer(open, None, None, moment, &body);
        Json(answer).into_response()
    })
    .await
}

async fn tool(
    State(server): State<Arc<Server>>,
    Name(name): Name<String>,
    who: std::result::Result<Query<Who>, QueryRejection>,
    body: std::result::Result<String, StringRejection>,
) -> Response {
    let (who, body) = match (who, body) {
        (Ok(Query(who)), Ok(body)) => (who, body),
        (Err(error), _) => return refuse(error.status(), &error.body_text()),
        (_, Err(error)) => return refuse(error.status(), &error.body_text()),
    };
    apart(move || {
        let call = || -> Result<Value> {
            let person = who.person.map(|person| person.trim().to_owned());
            let context = Context {
                project: who.project,
                session: who.session,
                agent: who.agent,
                person: person.filter(|person| !person.is_empty()),
                ..Context::default()
            };
            let mut store = crate::open(Some(server.directory.clone()))?;
            store.set_listener(Listener::Person(context.person.clone()));
            let mut data = tools::call(&mut store, &context, &name, read_json(&body)?)?.data;
            let told = store.refresh()?;
            if !told.is_empty() {
                data["told"] = json!(told);
            }
            Ok(data)
        };
        match call() {
            Ok(data) => Json(data).into_response(),
            Err(error) => refuse(StatusCode::BAD_REQUEST, &error.to_string()),
        }
    })
    .await
}
