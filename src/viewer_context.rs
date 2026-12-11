use crate::{cli, library, storage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const LIVE_SECONDS: u64 = 120;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Publish {
        id: String,
        context: Value,
    },
    Save {
        id: String,
        #[serde(default)]
        name: String,
        context: Value,
    },
    Delete {
        id: String,
    },
    Unpublish {
        id: String,
    },
}

#[derive(Deserialize, Serialize)]
struct Capture {
    id: String,
    updated_unix_seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    context: Value,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn directory(project: &Path, saved: bool) -> PathBuf {
    if saved {
        return project.join(".cad/viewer-snapshots");
    }
    let key = Sha256::digest(project.as_os_str().as_encoded_bytes());
    std::env::temp_dir()
        .join("atk-cad-viewer")
        .join(format!("{key:x}"))
}

fn file(directory: &Path, id: &str) -> Result<PathBuf, String> {
    if id.len() != 36
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    {
        return Err("Expected a viewer capture UUID".into());
    }
    Ok(directory.join(format!("{id}.json")))
}

fn read(path: &Path) -> Result<Capture, String> {
    let bytes = fs::read(path).map_err(|error| format!("Read viewer capture: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("Invalid viewer capture: {error}"))
}

pub(crate) fn prune_live(project: &Path) {
    let Ok(entries) = fs::read_dir(directory(project, false)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|value| value.to_str()),
            Some("json" | "tmp")
        ) {
            continue;
        }
        let age = entry.metadata().and_then(|metadata| metadata.modified());
        if age
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|elapsed| elapsed.as_secs() > 24 * 60 * 60)
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) fn update(project: &Path, request: Request) -> Result<Value, String> {
    let (id, name, context) = match request {
        Request::Publish { id, context } => (id, None, context),
        Request::Save { id, name, context } => {
            let name = name.trim();
            if name.chars().count() > 80 || name.chars().any(char::is_control) {
                return Err("Snapshot name must have at most 80 printable characters".into());
            }
            let name = if name.is_empty() {
                next_snapshot_name(project)?
            } else {
                name.to_owned()
            };
            (id, Some(name), context)
        }
        Request::Delete { id } => {
            let path = file(&directory(project, true), &id)?;
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(format!("Delete viewer snapshot: {error}")),
            }
            return Ok(json!({"id":id}));
        }
        Request::Unpublish { id } => {
            let path = file(&directory(project, false), &id)?;
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(format!("Remove live viewer capture: {error}")),
            }
            return Ok(json!({"id":id}));
        }
    };
    let session = context["session"]
        .as_str()
        .ok_or("Viewer context requires a model session")?;
    let model = storage::session_dir(project, session)?;
    if !model.join("part.json").is_file() {
        return Err("Viewer context requires a saved model".into());
    }
    if !context["camera"].is_object() || !context["revision"].is_string() {
        return Err("Viewer context requires a camera and model revision".into());
    }

    let saved = name.is_some();
    let directory = directory(project, saved);
    let path = file(&directory, &id)?;
    fs::create_dir_all(&directory)
        .map_err(|error| format!("Create viewer context directory: {error}"))?;
    let capture = Capture {
        id,
        updated_unix_seconds: now(),
        name,
        context,
    };
    let bytes = serde_json::to_vec_pretty(&capture).map_err(|error| error.to_string())?;
    cli::replace_bytes(&path, &bytes)?;
    Ok(json!({"id":capture.id,"name":capture.name}))
}

fn next_snapshot_name(project: &Path) -> Result<String, String> {
    let saved = list(project, true)?;
    let next = saved
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            item["name"]
                .as_str()?
                .strip_prefix("Snapshot ")?
                .parse::<u32>()
                .ok()
        })
        .max()
        .unwrap_or_default()
        .saturating_add(1);
    Ok(format!("Snapshot {next}"))
}

pub(crate) fn list(project: &Path, saved: bool) -> Result<Value, String> {
    let directory = directory(project, saved);
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(json!([])),
        Err(error) => return Err(format!("List viewer captures: {error}")),
    };
    let mut captures = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let Ok(capture) = read(&path) else { continue };
        if !saved && now().saturating_sub(capture.updated_unix_seconds) > LIVE_SECONDS {
            continue;
        }
        captures.push(capture);
    }
    captures.sort_by(|left, right| {
        right
            .updated_unix_seconds
            .cmp(&left.updated_unix_seconds)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(json!(
        captures
            .iter()
            .map(|capture| json!({
                "id":capture.id,
                "name":capture.name,
                "session":capture.context["session"],
                "mode":capture.context["mode"],
                "last_interaction_unix_ms":capture.context["last_interaction_unix_ms"],
                "updated_unix_seconds":capture.updated_unix_seconds,
            }))
            .collect::<Vec<_>>()
    ))
}

pub(crate) fn get(project: &Path, id: Option<&str>, saved: bool) -> Result<Value, String> {
    let captures;
    let id = if let Some(id) = id {
        id
    } else {
        captures = list(project, saved)?;
        match captures.as_array().map(Vec::as_slice) {
            Some([capture]) => capture["id"].as_str().ok_or("Capture has no ID")?,
            Some([]) => return Err("No viewer captures are available".into()),
            _ => {
                return Err(
                    "Multiple viewer captures are available. List them and specify an ID".into(),
                );
            }
        }
    };
    let capture = read(&file(&directory(project, saved), id)?)?;
    if !saved && now().saturating_sub(capture.updated_unix_seconds) > LIVE_SECONDS {
        return Err("Viewer context has expired".into());
    }
    let session = capture.context["session"]
        .as_str()
        .ok_or("Capture has no model session")?;
    let revision = format!("{:016x}", library::read_revision(project, session));
    let stamp = format!("{:016x}", crate::server::view_stamp(project, session));
    let stale = capture.context["revision"].as_str() != Some(revision.as_str())
        || capture.context["view_revision"].as_str() != Some(stamp.as_str());
    let mut result = json!(capture);
    result["stale"] = json!(stale);
    Ok(result)
}
