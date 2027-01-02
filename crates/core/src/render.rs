//! Markdown files for people. They are made from the log, and never read back.
//!
//! The agent can open them too, so nothing goes in that it isn't given otherwise: no assumptions,
//! nothing private, nothing withdrawn, nothing that belongs to one person.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::clock::{day, local, until};
use crate::content::folder;
use crate::error::Result;
use crate::event::Author;
use crate::notes::{self, Note, NoteKind, Scope};
use crate::obligations::{self, Obligation, ObligationKind};
use crate::people::Listener;
use crate::preferences::hash;
use crate::store::Store;
use crate::tasks::{self, Outcome, Status, StoredTask};
use crate::trace::cut;
use crate::view;

const FOLDER: &str = "gorunum";
const FILES: [&str; 3] = ["MEMORY.md", "gorevler.md", "notlar.md"];
const CHANGES: &str = "('note', 'forget', 'report', 'task', 'obligation', 'job', 'suggestion', 'preferences', 'import')";

impl Store {
    /// Brings the files up to date, if anything in them has changed. Tells what the user should know.
    pub fn refresh(&mut self) -> Result<Vec<String>> {
        let (last, projects) = self.read(|db| {
            let last: u64 = db
                .prepare_cached(&format!(
                    "SELECT coalesce(max(id), 0) FROM event WHERE kind IN {CHANGES}"
                ))?
                .query_row([], |row| row.get(0))?;
            let done: Option<u64> = view::meta(db, "rendered")?;
            if done == Some(last) {
                return Ok((last, None));
            }
            // After a rebuild nobody knows what the files say, so all of them are looked at.
            let mut statement = db.prepare_cached(&format!(
                "SELECT DISTINCT project FROM event WHERE kind IN {CHANGES} AND id > ?1"
            ))?;
            let rows = statement.query_map([done.unwrap_or(0)], |row| row.get(0))?;
            let projects: Vec<Option<String>> = rows.collect::<rusqlite::Result<_>>()?;
            Ok((last, Some((projects, done.is_none()))))
        })?;
        let Some((projects, everything)) = projects else {
            return Ok(Vec::new());
        };
        let mut told = Vec::new();
        let mut current = Vec::new();
        for project in projects {
            let folder = self.directory.join(FOLDER).join(name(project.as_deref()));
            // The agent can read them whoever it is talking with.
            let texts = self.listening(Listener::Person(None), |store| {
                store.texts(project.as_deref())
            })?;
            for (file, text) in FILES.iter().zip(texts) {
                told.extend(put(&folder.join(file), text)?);
            }
            current.push(folder);
        }
        if everything {
            // Of these projects nothing is left.
            for folder in folders(&self.directory.join(FOLDER))? {
                if !current.contains(&folder) {
                    for file in FILES {
                        told.extend(put(&folder.join(file), None)?);
                    }
                    let _ = fs::remove_dir(&folder); // It stays if the user keeps files there.
                }
            }
        }
        view::set_meta(self.write()?.db(), "rendered", last)?;
        Ok(told)
    }

    /// The three files, or `None` for one that has nothing to say.
    fn texts(&mut self, project: Option<&str>) -> Result<[Option<String>; 3]> {
        let now = self.now();
        let (mut notes, mut tasks, mut open) = self.read(|db| {
            let scope = Scope::Project(project);
            Ok((
                notes::latest(db, scope, now, usize::MAX)?,
                tasks::open(db, scope)?,
                obligations::all(db, scope, true)?,
            ))
        })?;
        notes.retain(|note| note.project.as_deref() == project && !note.private);
        tasks.retain(|task| task.project.as_deref() == project && !task.private);
        open.retain(|each| each.project.as_deref() == project && !each.private);
        let suggestions = match project {
            None => self.suggestions()?,
            Some(_) => Vec::new(),
        };
        if notes.is_empty() && tasks.is_empty() && open.is_empty() && suggestions.is_empty() {
            return Ok([None, None, None]);
        }

        let title = project.unwrap_or("Bütün projeler");
        let mut index = format!("# {title}: bellek\n");
        let mut entry = |heading: &str, file: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                let _ = write!(index, "\n## {heading}\n\n");
                for line in lines {
                    let _ = writeln!(index, "- {}", line.replace("{file}", file));
                }
            }
        };
        let line = |id: String, text: &str| format!("[{id}]({{file}}) {}", cut(text, 100));
        entry(
            "Açık görevler",
            FILES[1],
            tasks
                .iter()
                .map(|task| line(task.id.to_string(), &task.task.goal))
                .collect(),
        );
        entry(
            "Yükümlülükler",
            FILES[1],
            open.iter()
                .map(|each| line(each.id.to_string(), &each.what.what))
                .collect(),
        );
        entry(
            "Notlar",
            FILES[2],
            notes
                .iter()
                .map(|note| line(note.id.to_string(), &note.text))
                .collect(),
        );
        entry(
            "Ajanın tercih önerileri",
            "",
            suggestions
                .iter()
                .map(|(id, text)| format!("{id} {}", cut(text, 300)))
                .collect(),
        );

        let work = (!tasks.is_empty() || !open.is_empty()).then(|| {
            let mut text = format!("# {title}: görevler ve yükümlülükler\n");
            tasks.iter().for_each(|task| write_task(&mut text, task));
            if !open.is_empty() {
                text.push_str("\n## Yükümlülükler\n\n");
                open.iter()
                    .for_each(|each| write_obligation(&mut text, each));
            }
            text
        });
        let notes = (!notes.is_empty()).then(|| {
            let mut text = format!("# {title}: notlar\n");
            notes.iter().for_each(|note| write_note(&mut text, note));
            text
        });
        Ok([Some(index), work, notes])
    }
}

fn write_note(text: &mut String, note: &Note) {
    let kind = match note.kind {
        NoteKind::Fact => "",
        NoteKind::Decision => " · karar",
        NoteKind::Constraint => " · kısıt",
    };
    // A long note would make a bad heading.
    let short = note.text.chars().count() <= 100 && !note.text.contains('\n');
    if short {
        let _ = write!(text, "\n### {}{kind} · {}\n\n", note.id, note.text);
    } else {
        let _ = write!(text, "\n### {}{kind}\n\n{}\n\n", note.id, note.text);
    }
    let _ = write!(text, "- Geçerli: {}'dan beri", day(note.updated_at));
    if let Some(end) = note.until {
        // Nobody writes the file again on that day.
        let _ = write!(text, ", son geçerli gün: {}", until(end));
    }
    if let Some(condition) = &note.condition {
        let _ = write!(text, ", {condition}");
    }
    if let Some(when) = &note.when {
        let _ = write!(text, "\n- Şundan önce hatırlatılır: `{when}`");
    }
    let by = match note.by {
        Author::User => "kullanıcı",
        Author::Agent => "ajan",
        Author::Tool => "araç",
        Author::Watcher => "bellek ajanı",
        Author::Code => "alwaysMem",
    };
    let _ = write!(text, "\n- Yazan: {by}\n");
    if note.outside {
        text.push_str("- **Dışarıdan, doğrulanmadı:** bunu bir web sayfası, e-posta veya başka bir araç söylüyor\n");
    }
    match (&note.reason, note.kind) {
        (Some(reason), _) => {
            let _ = writeln!(text, "- Neden: {reason}");
        }
        (None, NoteKind::Decision) => text.push_str("- Neden: yazılmamış\n"),
        _ => {}
    }
    let list = |refs: &[crate::Ref]| {
        let refs: Vec<String> = refs.iter().map(|each| each.to_string()).collect();
        refs.join(", ")
    };
    if !note.sources.is_empty() {
        let _ = writeln!(text, "- Kaynak: {}", list(&note.sources));
    }
    if let Some(old) = note.replaces {
        let _ = writeln!(text, "- Yerini aldığı: {old}");
    }
    if !note.tags.is_empty() {
        let _ = writeln!(text, "- Etiketler: {}", note.tags.join(", "));
    }
    for problem in &note.reports {
        let _ = writeln!(text, "- **Yanlış diye bildirildi:** {problem}");
    }
}

fn write_task(text: &mut String, stored: &StoredTask) {
    let task = &stored.task;
    let _ = write!(
        text,
        "\n## {} · {}\n\n- Amaç: {}\n- Sıradaki: {}\n- Son değişiklik: {}\n",
        stored.id,
        task.goal,
        task.purpose,
        task.next,
        local(stored.updated_at)
    );
    let mut list = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            let _ = write!(text, "\n**{title}:**\n\n");
            for line in lines {
                let _ = writeln!(text, "- {line}");
            }
        }
    };
    let source =
        |source: &Option<crate::Ref>| source.map(|id| format!(" ({id})")).unwrap_or_default();
    list("Şartlar", task.requirements.clone());
    let items = task.items.iter().filter_map(|item| {
        let status = match item.status {
            Status::Seen => "görüldü",
            Status::Done => "yapıldı",
            Status::Verified => "doğrulandı",
            Status::Assumed => return None,
        };
        Some(format!("{}: {status}{}", item.what, source(&item.source)))
    });
    list("Bitenler", items.collect());
    let tried = task.tried.iter().map(|attempt| {
        let how = match attempt.outcome {
            Outcome::Failed => "olmadı",
            Outcome::Impossible => "olamaz",
        };
        format!(
            "{}: {how}, çünkü {}{}",
            attempt.what,
            attempt.why,
            source(&attempt.source)
        )
    });
    list("Denenip olmayanlar", tried.collect());
    let settings = task
        .settings
        .iter()
        .map(|(name, value)| format!("`{name}={value}`"));
    list("Ayarlar", settings.collect());
    list("Açık sorular", task.questions.clone());
    list("Öneriler, karar değil", task.proposals.clone());
}

fn write_obligation(text: &mut String, obligation: &Obligation) {
    let what = &obligation.what;
    let kind = match what.kind {
        ObligationKind::Promise => "söz",
        ObligationKind::Schedule => "takvim",
        ObligationKind::Waiting => "beklenen",
        ObligationKind::Job => "dış iş",
    };
    let _ = write!(text, "- {} · {kind} · {}", obligation.id, what.what);
    if let Some(added) = &what.added {
        let _ = write!(text, " (ajanın eklediği: {added})");
    }
    if let Some(person) = &what.person {
        let _ = write!(text, ", kişi: {person}");
    }
    if let Some(schedule) = &what.schedule {
        let zone = schedule.zone.as_deref().unwrap_or("UTC");
        let _ = write!(text, ", saat {} ({zone})", schedule.at);
    }
    if let Some(due) = &what.due {
        let _ = write!(text, ", zamanı {due}");
    }
    text.push('\n');
}

/// The name of the folder, with a bit of the hash, since two projects can have the same name.
fn name(project: Option<&str>) -> String {
    let Some(project) = project else {
        return "genel".to_owned();
    };
    let last = project
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let clean = |c: char| {
        if c.is_alphanumeric() || "-_".contains(c) {
            c
        } else {
            '_'
        }
    };
    let short: String = last.chars().map(clean).take(60).collect();
    format!("{short}-{}", &hash(project)[..6])
}

fn head(body: &str) -> String {
    format!(
        "<!-- alwaysmem {}: bu dosya üretildi, buradan düzeltilmez. \
         Düzeltmek için `alwaysmem update`, silmek için `alwaysmem erase`. -->\n",
        hash(body)
    )
}

fn is_ours(text: &str) -> bool {
    text.split_once('\n')
        .is_some_and(|(first, body)| head(body).trim_end() == first)
}

/// Replaces or removes a file that we made. One that somebody changed is put aside first.
fn put(path: &Path, body: Option<String>) -> Result<Option<String>> {
    let new = body.map(|body| head(&body) + &body);
    let old = match fs::read(path) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if old == new {
        return Ok(None);
    }
    let mut told = None;
    if let Some(old) = old {
        if is_ours(&old) {
            if new.is_none() {
                fs::remove_file(path)?;
            }
        } else {
            let aside = (1..)
                .map(|number| path.with_extension(format!("elle-{number}.md")))
                .find(|path| !path.exists())
                .expect("there are enough numbers");
            fs::rename(path, &aside)?;
            told = Some(format!(
                "{} was changed by hand, which memory doesn't read. Your version is in {}",
                path.display(),
                aside.display()
            ));
        }
    }
    if let Some(new) = new {
        let parent = path.parent().expect("the files are in a folder");
        folder(parent)?;
        let unfinished = path.with_extension("new");
        fs::write(&unfinished, new)?;
        fs::rename(&unfinished, path)?;
    }
    Ok(told)
}

fn folders(path: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            found.push(path);
        }
    }
    Ok(found)
}

/// Files in our folder that the user wrote: the preferences, and whatever was put aside.
pub(crate) fn files_of_the_user(store: &Store) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    if store.preferences_path().exists() {
        found.push(store.preferences_path());
    }
    for folder in folders(&store.directory.join(FOLDER))? {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_file() && !FILES.iter().any(|file| path.ends_with(file)) {
                found.push(path);
            }
        }
    }
    Ok(found)
}
