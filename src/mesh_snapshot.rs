use crate::{assembly::Transform, library, parameters::Parameters, part_spec, preview, storage};
use serde_json::{Value, json};
use std::path::Path;

/// Return the same world-space tessellation used by the viewer. Never drop an
/// unresolved child: the consumer cannot infer an absent assembly member.
pub(crate) fn snapshot(project: &Path, session: &str) -> Result<Value, String> {
    let revision = library::read_revision(project, session);
    let path = storage::session_dir(project, session)?.join("part.json");
    let parameters = Parameters::load(project)?;
    let model = storage::load_model_with_parameters(&path, &parameters)?;
    let single = |mesh: preview::Mesh| {
        json!({"assembly_items":[{
            "id":session,"session":session,"label":session,
            "transform":Transform::IDENTITY,"mesh":mesh
        }]})
    };
    let mut view = match model {
        storage::Model::Assembly(a) => a.preview(project, &parameters),
        storage::Model::Part(p) => single(preview::geometry(&p)?),
        storage::Model::Solid(s) => single(s.mesh().preview()),
    };
    let mut parts = view["assembly_items"].take();
    let items = parts
        .as_array_mut()
        .filter(|a| !a.is_empty())
        .ok_or("No geometry to hand off")?;
    for leaf in items {
        let id = leaf["session"].as_str().ok_or("Missing source session")?;
        if leaf["mesh"]["triangles"]
            .as_array()
            .is_none_or(Vec::is_empty)
        {
            return Err(format!(
                "Unresolved or empty placement {}: {}",
                leaf["id"], leaf["error"]
            ));
        }
        let dir = storage::session_dir(project, id)?;
        let spec = part_spec::report(&dir, id)?["spec"].take();
        leaf["spec"] = spec;
        if let Some(mesh) = leaf["mesh"].as_object_mut() {
            mesh.remove("edges");
        }
        if let Some(obj) = leaf.as_object_mut() {
            obj.remove("parameter_geometry");
        }
    }
    if revision != library::read_revision(project, session) {
        return Err("Model changed while resolving mesh geometry".into());
    }
    Ok(json!({
        "schema_version":1,"session":session,"revision":format!("{revision:016x}"),
        "units":"mm","vertices_frame":"world","parts":parts,
        "joints":view["joints"],"pose":view["pose"],"datum_contexts":view["datum_contexts"],
        "warnings":[
            "Static tessellation. Assembly constraints, joints, checks, construction history and parameter links are not live in Mesh.",
            "Manufacturing specifications and mounting datums are metadata, not shaders or a rig. Validate tessellation and fit before use."
        ]
    }))
}
