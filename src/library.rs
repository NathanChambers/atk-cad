use crate::parameters::Parameters;
use crate::preview;
use crate::storage::{self, AssetDocument, Model};
use crate::thumbnail;
use crate::workspace;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

const THUMBNAIL_CAPACITY: usize = 64;

#[derive(Serialize)]
struct Usage<'a> {
    session: &'a str,
    name: &'a str,
    item: &'a str,
    label: &'a str,
}

#[derive(Default)]
pub(crate) struct ThumbnailCache {
    entries: VecDeque<(String, u64, Arc<[u8]>)>,
}

pub(crate) fn catalog(project: &Path) -> Value {
    let sessions = storage::list_sessions(project);
    let mut documents = BTreeMap::new();
    for session in sessions {
        if let Ok(document) = storage::load_asset_document(project, &session) {
            documents.insert(session_key(&session), (session, document));
        }
    }

    let mut usage: BTreeMap<String, Vec<Usage<'_>>> = BTreeMap::new();
    for (session, document) in documents.values() {
        let Some(assembly) = &document.assembly else {
            continue;
        };

        for (item, source, label) in assembly.catalog_items() {
            let key = session_key(source);
            let Some((_, source_document)) = documents.get(&key) else {
                continue;
            };

            let direct_use = Usage {
                session,
                name: &document.name,
                item,
                label: label.unwrap_or(&source_document.name),
            };
            usage.entry(key).or_default().push(direct_use);
        }
    }

    let mut assets = Vec::with_capacity(documents.len());
    for (key, (session, document)) in &documents {
        let revision = dependency_revision(session, |id| {
            documents
                .get(id)
                .map(|(_, document)| dependency_input(document))
        });
        let kind = if document.assembly.is_some() {
            "assembly"
        } else {
            "part"
        };
        let uses = usage.get(key).map(Vec::as_slice).unwrap_or_default();
        let folder = storage::session_dir(project, session)
            .and_then(|directory| storage::read_folder(&directory))
            .unwrap_or_default();
        assets.push(json!({
            "session":session,"name":document.name,"kind":kind,"folder":folder,
            "thumbnail":format!("/api/thumbnail?session={session}&revision={revision:016x}"),
            "used_in":uses,
        }));
    }

    json!({"assets":assets,"trash":workspace::list_trash(project)})
}

pub(crate) fn folders(project: &Path) -> Result<Value, String> {
    let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut unfiled = Vec::new();
    for session in storage::list_sessions(project) {
        let directory = storage::session_dir(project, &session)?;
        if let Some(folder) = storage::read_folder(&directory)? {
            folders.entry(folder).or_default().push(session);
        } else {
            unfiled.push(session);
        }
    }
    let folders: Vec<_> = folders
        .into_iter()
        .map(|(path, sessions)| json!({"path":path,"sessions":sessions}))
        .collect();
    Ok(json!({"folders":folders,"unfiled":unfiled}))
}

impl ThumbnailCache {
    pub(crate) fn get(&mut self, project: &Path, session: &str) -> Result<Arc<[u8]>, String> {
        let directory = storage::session_dir(project, session)?;
        let key = session_key(session);
        let revision = read_revision(project, session);
        if let Some(index) = self
            .entries
            .iter()
            .position(|(id, stamp, _)| *id == key && *stamp == revision)
        {
            let entry = self.entries.remove(index).unwrap();
            let png = Arc::clone(&entry.2);
            self.entries.push_back(entry);
            return Ok(png);
        }

        // Keep one derived image per session. The prefix invalidates it when the
        // model, a dependency, or the renderer changes.
        let mut project_key = DefaultHasher::new();
        project.hash(&mut project_key);
        let cache = std::env::temp_dir()
            .join("atk-cad-thumbnails-v1")
            .join(format!("{:016x}", project_key.finish()));
        let file = cache.join(format!("{key}.cache"));
        let stamp = revision.to_le_bytes();
        if let Ok(bytes) = fs::read(&file)
            && let Some(bytes) = bytes.strip_prefix(&stamp)
            && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        {
            let png: Arc<[u8]> = Arc::from(bytes);
            self.remember(key, revision, Arc::clone(&png));
            return Ok(png);
        }

        let parameters = Parameters::load(project)?;
        let model = storage::load_model_with_parameters(&directory.join("part.json"), &parameters)?;
        let meshes = match model {
            Model::Part(part) => vec![preview::geometry(&part)?],
            Model::Solid(solid) => vec![solid.mesh().preview()],
            Model::Assembly(assembly) => assembly.preview_meshes(project, &parameters),
        };
        let bytes = thumbnail::render(&meshes)?;
        let png = Arc::from(bytes);

        if read_revision(project, session) == revision {
            self.remember(key.clone(), revision, Arc::clone(&png));
            if fs::create_dir_all(&cache).is_ok() {
                let temporary = cache.join(format!("{key}.{}.tmp", std::process::id()));
                if fs::write(&temporary, [stamp.as_slice(), &png].concat()).is_ok() {
                    let _ = fs::rename(&temporary, &file);
                }
                let _ = fs::remove_file(temporary);
            }
        }

        Ok(png)
    }

    fn remember(&mut self, key: String, revision: u64, png: Arc<[u8]>) {
        self.entries.retain(|(id, _, _)| *id != key);
        if self.entries.len() == THUMBNAIL_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back((key, revision, png));
    }
}

pub(crate) fn read_revision(project: &Path, session: &str) -> u64 {
    dependency_revision(session, |id| {
        let document = storage::load_asset_document(project, id).ok()?;
        Some(dependency_input(&document))
    })
}

fn dependency_input(document: &AssetDocument) -> (u64, Vec<String>) {
    let sources = document.assembly.as_ref().map(|assembly| {
        assembly
            .catalog_items()
            .map(|(_, session, _)| session.to_owned())
            .collect()
    });
    (document.revision, sources.unwrap_or_default())
}

fn dependency_revision(
    session: &str,
    mut read: impl FnMut(&str) -> Option<(u64, Vec<String>)>,
) -> u64 {
    let mut visited = BTreeSet::new();
    let mut pending = vec![session.to_owned()];
    let mut hasher = DefaultHasher::new();
    while let Some(id) = pending.pop() {
        let key = session_key(&id);
        if !visited.insert(key.clone()) {
            continue;
        }

        key.hash(&mut hasher);
        let document = read(&key);
        document
            .as_ref()
            .map(|(revision, _)| revision)
            .hash(&mut hasher);
        if let Some((_, mut sources)) = document {
            pending.append(&mut sources);
        }
    }

    hasher.finish()
}

fn session_key(session: &str) -> String {
    if cfg!(windows) {
        return session.to_ascii_lowercase();
    }

    session.to_owned()
}
