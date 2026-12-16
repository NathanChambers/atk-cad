use crate::assembly::Assembly;
use crate::storage;
use serde_json::{Value, json};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

pub(crate) fn lock(project: &Path) -> Result<File, String> {
    let cad = project.join(".cad");
    fs::create_dir_all(&cad).map_err(|error| format!("Open CAD workspace directory: {error}"))?;
    lock_directory(&cad, false)
}

pub(crate) fn lock_active(project: &Path, directory: &Path) -> Result<File, String> {
    let cad = checked_directory(&project.join(".cad"), project)?;
    let lock = lock_directory(&cad, false)?;
    checked_directory(directory, &cad)?;
    Ok(lock)
}

pub(crate) fn lock_session(project: &Path, directory: &Path) -> Result<(File, File), String> {
    let cad = project.join(".cad");
    fs::create_dir_all(&cad).map_err(|error| error.to_string())?;
    let cad = checked_directory(&cad, project)?;
    let gate = lock_directory(&cad, true)?;
    let locks = cad.join("locks");
    fs::create_dir_all(&locks).map_err(|error| error.to_string())?;
    let locks = checked_directory(&locks, &cad)?;
    let mut name = directory.file_name().ok_or("Missing session name")?.to_owned();
    name.push(".lock");
    Ok((exclusive(&locks.join(name))?, gate))
}

pub(crate) fn lock_references(project: &Path) -> Result<File, String> {
    exclusive(&project.join(".cad/locks/references.lock"))
}

fn exclusive(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|error| format!("Open {}: {error}", path.display()))?;
    file.lock().map_err(|error| format!("Lock {}: {error}", path.display()))?;
    Ok(file)
}

fn lock_directory(cad: &Path, shared: bool) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(cad.join("workspace.lock"))
        .map_err(|error| format!("Open workspace lock: {error}"))?;
    let result = if shared { file.lock_shared() } else { file.lock() };
    result.map_err(|error| format!("Lock project workspaces: {error}"))?;
    Ok(file)
}

pub(crate) fn trash(project: &Path, directory: &Path) -> Result<Value, String> {
    let cad = checked_directory(&project.join(".cad"), project)?;
    let _lock = lock_directory(&cad, false)?;
    let directory = checked_directory(directory, &cad)
        .map_err(|error| format!("Open active workspace: {error}"))?;
    let session = session_name(&directory)?;
    let record = record(&directory, session)?;

    let mut used_in = Vec::new();
    for active in storage::list_sessions(project) {
        let Ok(document) = storage::load_asset_document(project, &active) else {
            continue;
        };
        let Some(assembly) = &document.assembly else {
            continue;
        };

        if assembly
            .catalog_items()
            .any(|(_, source, _)| same_session(source, session))
        {
            used_in.push(active);
        }
    }
    if !used_in.is_empty() {
        return Err(format!(
            "Workspace '{session}' is used by active assemblies: {}",
            used_in.join(", ")
        ));
    }

    let trash = cad.join("trash");
    match fs::create_dir(&trash) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(error) => return Err(format!("Create Trash: {error}")),
    }
    let trash = checked_directory(&trash, &cad)?;
    let destination = trash.join(format!("session-{session}"));
    require_absent(&destination, session, "already exists in Trash")?;
    fs::rename(&directory, &destination)
        .map_err(|error| format!("Move workspace '{session}' to Trash: {error}"))?;
    Ok(record)
}

pub(crate) fn restore(project: &Path, directory: &Path) -> Result<Value, String> {
    let cad = checked_directory(&project.join(".cad"), project)?;
    let _lock = lock_directory(&cad, false)?;
    let session = session_name(directory)?;
    let trash = checked_directory(&cad.join("trash"), &cad)
        .map_err(|error| format!("Open Trash: {error}"))?;
    let source = checked_directory(&trash.join(format!("session-{session}")), &trash)
        .map_err(|error| format!("Open trashed workspace: {error}"))?;
    let session = session_name(&source)?;
    let destination = cad.join(format!("session-{session}"));
    require_absent(&destination, session, "already exists in active workspaces")?;

    let document = storage::load_asset_document_from(&source)?;
    let record = describe(&source, session, &document);
    if let Some(input) = document.assembly {
        let assembly = Assembly::new(input)?;
        assembly
            .validate_references(project, &destination)
            .map_err(|error| format!("Restore workspace '{session}': {error}"))?;
    } else {
        let path = source.join("part.json");
        if storage::load_parametric_recipe(&path)?.is_some() {
            storage::load_model(&path)
                .map_err(|error| format!("Restore workspace '{session}': {error}"))?;
        }
    }

    fs::rename(&source, &destination)
        .map_err(|error| format!("Restore workspace '{session}': {error}"))?;
    Ok(record)
}

pub(crate) fn list_trash(project: &Path) -> Vec<Value> {
    let cad = project.join(".cad");
    let Ok(cad) = checked_directory(&cad, project) else {
        return Vec::new();
    };
    let Ok(trash) = checked_directory(&cad.join("trash"), &cad) else {
        return Vec::new();
    };

    let mut entries = Vec::new();
    for session in storage::list_saved_sessions(&trash) {
        let candidate = trash.join(format!("session-{session}"));
        if let Ok(directory) = checked_directory(&candidate, &trash)
            && let Ok(record) = record(&directory, &session)
        {
            entries.push(record);
        }
    }
    entries
}

fn record(directory: &Path, session: &str) -> Result<Value, String> {
    let document = storage::load_asset_document_from(directory)?;
    Ok(describe(directory, session, &document))
}

fn describe(directory: &Path, session: &str, document: &storage::AssetDocument) -> Value {
    let kind = if document.assembly.is_some() {
        "assembly"
    } else {
        "part"
    };
    let folder = storage::read_folder(directory).unwrap_or_default();
    json!({"session":session,"name":document.name,"kind":kind,"folder":folder})
}

fn same_session(first: &str, second: &str) -> bool {
    if cfg!(windows) {
        return first.eq_ignore_ascii_case(second);
    }
    first == second
}

fn session_name(directory: &Path) -> Result<&str, String> {
    let name = directory.file_name().and_then(|part| part.to_str());
    name.and_then(|part| part.strip_prefix("session-"))
        .filter(|name| storage::valid_session_id(name))
        .ok_or_else(|| "Invalid workspace directory".into())
}

fn require_absent(path: &Path, session: &str, conflict: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!("Workspace '{session}' {conflict}")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Inspect workspace '{session}': {error}")),
    }
}

fn checked_directory(path: &Path, parent: &Path) -> Result<PathBuf, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("Read directory {}: {error}", path.display()))?;
    if !metadata.is_dir() || redirected(&metadata) {
        return Err(format!(
            "Expected an ordinary workspace directory at {}",
            path.display()
        ));
    }

    let resolved = fs::canonicalize(path)
        .map_err(|error| format!("Resolve directory {}: {error}", path.display()))?;
    if resolved.parent() != Some(parent) {
        return Err(format!(
            "Workspace directory must stay under {}",
            parent.display()
        ));
    }

    Ok(resolved)
}

#[cfg(windows)]
fn redirected(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn redirected(metadata: &Metadata) -> bool {
    metadata.file_type().is_symlink()
}
