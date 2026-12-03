use crate::assembly::{Assembly, AssemblyInput};
use crate::model::{Part, PartInput};
use crate::parameters::{self, Parameters};
use crate::solid::{BoxPlaneDependencies, SolidInput, SolidModel};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

const OUTLINE_VERSION: u32 = 1;
const COMPONENT_VERSION: u32 = 2;
pub(crate) const SOLID_VERSION: u32 = 3;
pub(crate) const ASSEMBLY_VERSION: u32 = 4;
pub(crate) const PARAMETRIC_SOLID_VERSION: u32 = 5;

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
    solid: Value,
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
    load_model_with_snapshot(path, None)
}

pub(crate) fn load_model_and_recipe(path: &Path) -> Result<(Model, Option<Value>), String> {
    let input = read_document(path)?;
    let saved = parse_document(&input)?;
    match saved {
        SavedDocument::Solid(document) if document.version == PARAMETRIC_SOLID_VERSION => {
            let model = parametric_solid_model(&document.solid, path, None)?;
            Ok((model, Some(document.solid)))
        }
        saved => model_from_document(saved, path, None).map(|model| (model, None)),
    }
}

pub(crate) fn load_model_with_parameters(
    path: &Path,
    parameters: &Parameters,
) -> Result<Model, String> {
    load_model_with_snapshot(path, Some(parameters))
}

pub(crate) fn load_saved_assembly(path: &Path) -> Result<Option<Assembly>, String> {
    let document = parse_document(&read_document(path)?)?;
    match document {
        SavedDocument::Assembly(document) if document.version == ASSEMBLY_VERSION => {
            Assembly::new(document.assembly).map(Some)
        }
        _ => Ok(None),
    }
}

pub(crate) fn load_instance(
    path: &Path,
    parameters: &Parameters,
    overrides: &std::collections::BTreeMap<String, f64>,
) -> Result<Model, String> {
    if overrides.is_empty() {
        return load_model_with_parameters(path, parameters);
    }

    let document = parse_document(&read_document(path)?)?;
    let SavedDocument::Solid(document) = document else {
        return Err("Parameter overrides require a parameterized source solid".into());
    };
    if document.version != PARAMETRIC_SOLID_VERSION {
        return Err("Parameter overrides require a parameterized source solid".into());
    }

    let scoped = parameters.with_overrides(overrides)?;
    let (_, dependencies) = parameters.resolve_with_names(&document.solid)?;
    for name in overrides.keys() {
        if !dependencies.contains(name) {
            return Err(format!("Source solid does not use parameter '{name}'"));
        }
    }

    parametric_solid_model(&document.solid, path, Some(&scoped))
}

fn load_model_with_snapshot(path: &Path, parameters: Option<&Parameters>) -> Result<Model, String> {
    let input = read_document(path)?;
    let document = parse_document(&input)?;
    model_from_document(document, path, parameters)
}

fn model_from_document(
    document: SavedDocument,
    path: &Path,
    parameters: Option<&Parameters>,
) -> Result<Model, String> {
    match document {
        SavedDocument::Part(document)
            if matches!(document.version, OUTLINE_VERSION | COMPONENT_VERSION) =>
        {
            Part::new(document.part).map(Model::Part)
        }
        SavedDocument::Solid(document) if document.version == SOLID_VERSION => {
            solid_model(document.solid)
        }
        SavedDocument::Solid(document) if document.version == PARAMETRIC_SOLID_VERSION => {
            parametric_solid_model(&document.solid, path, parameters)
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

fn solid_input(value: Value) -> Result<SolidInput, String> {
    serde_json::from_value(value).map_err(|error| format!("Read saved solid definition: {error}"))
}

fn solid_model(numeric: Value) -> Result<Model, String> {
    let input = solid_input(numeric)?;
    SolidModel::new(input).map(|solid| Model::Solid(Box::new(solid)))
}

fn parametric_solid_model(
    recipe: &Value,
    path: &Path,
    parameters: Option<&Parameters>,
) -> Result<Model, String> {
    let loaded;
    let parameters = match parameters {
        Some(parameters) => parameters,
        None => {
            let project = project_for_model(path)?;
            loaded = Parameters::load(project)?;
            &loaded
        }
    };
    let (numeric, names) = parameters.resolve_with_names(recipe)?;
    let planes = box_plane_dependencies(recipe, parameters)?;
    let input = solid_input(numeric)?;
    let model =
        SolidModel::with_parameter_dependencies(input, names.into_iter().collect(), planes)?;
    Ok(Model::Solid(Box::new(model)))
}

fn box_plane_dependencies(
    recipe: &Value,
    parameters: &Parameters,
) -> Result<BoxPlaneDependencies, String> {
    let mut planes = BoxPlaneDependencies::default();
    let base = &recipe["base"];
    if base["shape"] != "box" {
        return Ok(planes);
    }

    for (side, name) in ["min_mm", "max_mm"].into_iter().enumerate() {
        for axis in 0..3 {
            let coordinate = &base[name][axis];
            if parameters::contains_expressions(coordinate) {
                let (_, names) = parameters.resolve_with_names(coordinate)?;
                planes[side][axis].direct = coordinate["param"].as_str().map(str::to_owned);
                planes[side][axis].names = names;
            }
        }
    }
    Ok(planes)
}

pub(crate) fn load_parametric_recipe(path: &Path) -> Result<Option<Value>, String> {
    let input = read_document(path)?;
    if let SavedDocument::Solid(document) = parse_document(&input)?
        && document.version == PARAMETRIC_SOLID_VERSION
    {
        return Ok(Some(document.solid));
    }
    Ok(None)
}

pub(crate) fn load_saved_solid_recipe(path: &Path) -> Result<Option<Value>, String> {
    let input = read_document(path)?;
    match parse_document(&input)? {
        SavedDocument::Solid(document)
            if matches!(document.version, SOLID_VERSION | PARAMETRIC_SOLID_VERSION) =>
        {
            Ok(Some(document.solid))
        }
        _ => Ok(None),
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
    let (name, assembly) = match parse_document(&input)? {
        SavedDocument::Part(document)
            if matches!(document.version, OUTLINE_VERSION | COMPONENT_VERSION) =>
        {
            (document.part.name, None)
        }
        SavedDocument::Solid(document) if document.version == SOLID_VERSION => {
            (solid_input(document.solid)?.name, None)
        }
        SavedDocument::Solid(document) if document.version == PARAMETRIC_SOLID_VERSION => {
            let project = project_for_model(directory)?;
            let stamp = fs::read(parameters::document_path(project)).ok();
            stamp.hash(&mut hasher);
            let name = document.solid["name"]
                .as_str()
                .ok_or("Parametric solid has no saved name")?;
            (name.to_owned(), None)
        }
        SavedDocument::Assembly(document) if document.version == ASSEMBLY_VERSION => {
            (document.assembly.name().to_owned(), Some(document.assembly))
        }
        _ => return Err("Unsupported saved model version".into()),
    };

    Ok(AssetDocument {
        name,
        assembly,
        revision: hasher.finish(),
    })
}

fn project_for_model(path: &Path) -> Result<&Path, String> {
    path.ancestors()
        .find(|directory| {
            directory
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(".cad"))
        })
        .and_then(Path::parent)
        .ok_or_else(|| "Parametric solid must be stored inside a project's .cad directory".into())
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parametric_models_resolve_from_snapshot_and_invalidate_catalog_revision() {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project = std::env::temp_dir().join(format!(
            "atk-cad-parameters-storage-{}-{timestamp}",
            std::process::id()
        ));
        let directory = session_dir(&project, "fixture").unwrap();
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("part.json");
        let recipe = json!({"name":"Fixture","base":{"shape":"box","min_mm":[0,0,0],
            "max_mm":[{"param":"width_mm"},2,3]},"operations":[]});
        let authored = json!({"version":PARAMETRIC_SOLID_VERSION,"solid":recipe});
        fs::write(&path, authored.to_string()).unwrap();

        let pending = Parameters::new(json!({"width_mm":9})).unwrap();
        let width = |model: Model| {
            let Model::Solid(solid) = model else {
                unreachable!()
            };
            solid.inspect()["size_mm"][0].clone()
        };
        assert!(matches!(load_model(&path), Err(error) if error.contains("Unknown parameter")));
        assert_eq!(
            width(load_model_with_parameters(&path, &pending).unwrap()),
            9.0
        );
        assert_eq!(load_parametric_recipe(&path).unwrap(), Some(recipe.clone()));
        let original = load_asset_document(&project, "fixture").unwrap();

        let params_path = parameters::document_path(&project);
        fs::write(
            &params_path,
            json!({"version":1,"parameters":{"width_mm":12}}).to_string(),
        )
        .unwrap();
        let (model, loaded_recipe) = load_model_and_recipe(&path).unwrap();
        assert_eq!(width(model), 12.0);
        assert_eq!(loaded_recipe, Some(recipe));
        let current = load_asset_document(&project, "fixture").unwrap();
        assert_eq!(current.name, "Fixture");
        assert_ne!(original.revision, current.revision);
        assert_eq!(
            width(load_model_with_parameters(&path, &pending).unwrap()),
            9.0
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), authored.to_string());

        fs::remove_file(&path).unwrap();
        fs::remove_file(&params_path).unwrap();
        fs::remove_dir(&directory).unwrap();
        fs::remove_dir(project.join(".cad")).unwrap();
        fs::remove_dir(&project).unwrap();
    }
}
