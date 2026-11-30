use crate::assembly::{Assembly, AssemblyInput};
use crate::model::{Part, PartInput};
use crate::solid::{SolidInput, SolidModel};
use serde::Deserialize;
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

const OUTLINE_VERSION: u32 = 1;
const COMPONENT_VERSION: u32 = 2;
pub(crate) const SOLID_VERSION: u32 = 3;
pub(crate) const ASSEMBLY_VERSION: u32 = 4;

pub(crate) fn document_version(part: &Part) -> u32 {
    if part.holes().is_empty() && part.solid_count() == 1 {
        OUTLINE_VERSION
    } else {
        COMPONENT_VERSION
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    part: PartInput,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolidDocument {
    version: u32,
    solid: SolidInput,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssemblyDocument {
    version: u32,
    assembly: AssemblyInput,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedDocument {
    Part(Document),
    Solid(SolidDocument),
    Assembly(AssemblyDocument),
}

pub(crate) enum Model {
    Part(Part),
    Solid(Box<SolidModel>),
    Assembly(Assembly),
}

pub(crate) struct AssetDocument {
    pub(crate) name: String,
    pub(crate) assembly: Option<AssemblyInput>,
    pub(crate) revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderAssignment {
    folder: Option<String>,
}

pub(crate) fn valid_session_id(session: &str) -> bool {
    (1..=64).contains(&session.len())
        && session
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub(crate) fn session_dir(project: &Path, session: &str) -> Result<PathBuf, String> {
    if !valid_session_id(session) {
        return Err("Session must have 1 to 64 letters, numbers, underscores or hyphens".into());
    }

    Ok(project.join(".cad").join(format!("session-{session}")))
}

pub(crate) fn list_sessions(project: &Path) -> Vec<String> {
    list_saved_sessions(&project.join(".cad"))
}

pub(crate) fn list_saved_sessions(directory: &Path) -> Vec<String> {
    let mut sessions: Vec<_> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_prefix("session-")?;
            let is_saved = valid_session_id(id) && entry.path().join("part.json").is_file();
            is_saved.then(|| id.to_owned())
        })
        .collect();

    sessions.sort();
    sessions
}

pub(crate) fn folder_document(directory: &Path) -> PathBuf {
    directory.join("folder.json")
}

pub(crate) fn normalize_folder(path: &str) -> Result<Option<String>, String> {
    let path = path.trim();
    if path.is_empty() {
        return Ok(None);
    }

    let segments: Vec<_> = path.split('/').map(str::trim).collect();
    if segments.len() > 12 || path.chars().count() > 240 {
        return Err("Folder paths support up to 12 names and 240 characters".into());
    }

    for name in &segments {
        if matches!(*name, "" | "." | "..")
            || name.contains('\\')
            || name.chars().any(char::is_control)
        {
            return Err("Use a relative folder path with names separated by /".into());
        }
    }
    Ok(Some(segments.join("/")))
}

pub(crate) fn read_folder(directory: &Path) -> Result<Option<String>, String> {
    let content = match fs::read_to_string(folder_document(directory)) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Read folder assignment: {error}")),
    };
    let assignment: FolderAssignment = serde_json::from_str(&content)
        .map_err(|error| format!("Read folder assignment JSON: {error}"))?;
    normalize_folder(assignment.folder.as_deref().unwrap_or_default())
}

pub(crate) fn open_project(project: &Path) -> Result<PathBuf, String> {
    let project = project
        .canonicalize()
        .map_err(|error| format!("Open project directory: {error}"))?;
    if !project.is_dir() {
        return Err("Project must be an existing directory".into());
    }
    Ok(project)
}

pub(crate) fn load_part(path: &Path) -> Result<Part, String> {
    match load_model(path)? {
        Model::Part(part) => Ok(part),
        Model::Solid(_) | Model::Assembly(_) => {
            Err("Element queries require a profile-based part".into())
        }
    }
}

pub(crate) fn load_model(path: &Path) -> Result<Model, String> {
    let input = read_document(path)?;
    match parse_document(&input)? {
        SavedDocument::Part(document)
            if matches!(document.version, OUTLINE_VERSION | COMPONENT_VERSION) =>
        {
            Part::new(document.part).map(Model::Part)
        }
        SavedDocument::Solid(document) if document.version == SOLID_VERSION => {
            SolidModel::new(document.solid).map(|solid| Model::Solid(Box::new(solid)))
        }
        SavedDocument::Assembly(document) if document.version == ASSEMBLY_VERSION => {
            Assembly::new(document.assembly).map(Model::Assembly)
        }
        SavedDocument::Part(document) => Err(format!(
            "Unsupported part document version {}",
            document.version
        )),
        SavedDocument::Solid(document) => Err(format!(
            "Unsupported solid document version {}",
            document.version
        )),
        SavedDocument::Assembly(document) => Err(format!(
            "Unsupported assembly document version {}",
            document.version
        )),
    }
}

pub(crate) fn load_asset_document(project: &Path, session: &str) -> Result<AssetDocument, String> {
    let directory = session_dir(project, session)?;
    load_asset_document_from(&directory)
}

pub(crate) fn load_asset_document_from(directory: &Path) -> Result<AssetDocument, String> {
    let input = read_document(&directory.join("part.json"))?;
    let mut hasher = DefaultHasher::new();
    input.hash(&mut hasher);
    let revision = hasher.finish();
    let (name, assembly) = match parse_document(&input)? {
        SavedDocument::Part(document)
            if matches!(document.version, OUTLINE_VERSION | COMPONENT_VERSION) =>
        {
            (document.part.name, None)
        }
        SavedDocument::Solid(document) if document.version == SOLID_VERSION => {
            (document.solid.name, None)
        }
        SavedDocument::Assembly(document) if document.version == ASSEMBLY_VERSION => {
            (document.assembly.name().to_owned(), Some(document.assembly))
        }
        _ => return Err("Unsupported saved model version".into()),
    };

    Ok(AssetDocument {
        name,
        assembly,
        revision,
    })
}

fn read_document(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| {
        format!(
            "Read saved part: {error}. Use set_part, set_solid, or set_assembly to create a model."
        )
    })
}

fn parse_document(input: &str) -> Result<SavedDocument, String> {
    serde_json::from_str(input).map_err(|error| format!("Read saved part JSON: {error}"))
}
