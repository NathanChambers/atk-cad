use crate::{library, parameters::Parameters, storage};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn snapshot(project: &Path, session: &str) -> Result<Value, String> {
    let path = storage::session_dir(project, session)?.join("part.json");
    let revision = library::read_revision(project, session);
    let parameters = Parameters::load(project)?;
    let storage::Model::Assembly(assembly) =
        storage::load_model_with_parameters(&path, &parameters)?
    else {
        return Err("External analysis requires a saved assembly".into());
    };
    let preview = assembly.preview(project, &parameters);
    let items = preview["assembly_items"]
        .as_array()
        .ok_or("Missing assembly placements")?;
    let mut placements = Vec::with_capacity(items.len());
    for item in items {
        if item["mesh"].is_null() {
            return Err(format!(
                "Cannot snapshot unresolved placement {}",
                item["id"]
            ));
        }
        let mut placement = json!({
            "id": item["id"], "session": item["session"], "label": item["label"],
            "transform": item["transform"], "parameter_overrides": item["parameter_overrides"]
        });
        if let Some(axis) = item.get("datum_axis") {
            placement["datum_axis"] = axis.clone();
        }
        if let Some(parameters) = item.get("datum_parameters") {
            placement["datum_parameters"] = parameters.clone();
        }
        placements.push(placement);
    }
    if library::read_revision(project, session) != revision {
        return Err("Assembly changed while taking an analysis snapshot".into());
    }
    Ok(json!({
        "schema_version":1,"session":session,"revision":format!("{revision:016x}"),
        "units":{"length":"mm","angle":"deg"},
        "parameters":parameters.values(),"placements":placements,
        "joints":preview["joints"],"pose":preview["pose"]
    }))
}
