use crate::{cli, external_analysis, library, storage, workspace};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const TOLERANCE: f64 = 1e-6;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema_version: u32,
    source: Source,
    solver: Solver,
    case: Case,
    geometry: Geometry,
    sweep: Series,
    metrics: BTreeMap<String, Series>,
    overlays: BTreeMap<String, OverlaySeries>,
    samples: Vec<Sample>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    session: String,
    revision: String,
    snapshot_schema_version: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Solver {
    name: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    label: String,
    notes: Option<String>,
    #[serde(default)]
    assumptions: Vec<Assumption>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assumption {
    label: String,
    value: f64,
    unit: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Geometry {
    frame: String,
    length_unit: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Series {
    label: String,
    unit: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum OverlayKind {
    Point,
    Axis,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OverlaySeries {
    label: String,
    kind: OverlayKind,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transform {
    axes: [[f64; 3]; 3],
    translation_mm: [f64; 3],
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Overlay {
    Point {
        position_mm: [f64; 3],
    },
    Axis {
        origin_mm: [f64; 3],
        direction: [f64; 3],
    },
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum Sample {
    Solved {
        value: f64,
        label: Option<String>,
        #[serde(default)]
        placements: BTreeMap<String, Transform>,
        #[serde(default)]
        metrics: BTreeMap<String, Option<f64>>,
        #[serde(default)]
        overlays: BTreeMap<String, Overlay>,
    },
    Failed {
        value: f64,
        label: Option<String>,
        diagnostic: String,
    },
}

pub(crate) fn register(
    project: &Path,
    session: &str,
    id: &str,
    document: Value,
) -> Result<Value, String> {
    let path = run_path(project, session, id)?;
    let data = serde_json::to_vec(&document).map_err(|error| error.to_string())?;
    if data.len() > MAX_BYTES {
        return Err("Kinematics bundle exceeds 8 MiB".into());
    }
    let bundle: Bundle = serde_json::from_slice(&data)
        .map_err(|error| format!("Invalid kinematics bundle: {error}"))?;
    if bundle.source.session != session {
        return Err("Kinematics source session does not match the target session".into());
    }

    let session_directory = storage::session_dir(project, session)?;
    let _lock = workspace::lock_active(project, &session_directory)?;
    if let Some(saved) = read_optional(&path)? {
        return identical_run(project, session, id, saved, document);
    }

    let snapshot = external_analysis::snapshot(project, session)?;
    if snapshot["revision"] != bundle.source.revision {
        return Err("Kinematics source revision is stale".into());
    }
    let placements = snapshot["placements"]
        .as_array()
        .ok_or("Missing snapshot placements")?;
    let placement_ids: BTreeSet<_> = placements
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    validate(&bundle, &placement_ids)?;

    let directory = path.parent().expect("run path has a parent");
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let revision = library::read_revision(project, session);
    if snapshot["revision"] != format!("{revision:016x}") {
        return Err("Kinematics source revision changed during registration".into());
    }
    cli::replace_bytes(&path, &data)?;

    Ok(details(id, document, snapshot["revision"].as_str()))
}

pub(crate) fn list(project: &Path, session: &str) -> Result<Value, String> {
    let directory = runs_dir(project, session)?;
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(json!({"runs":[]})),
        Err(error) => return Err(error.to_string()),
    };
    let mut runs = Vec::new();
    let revision = live_revision(project, session);
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_prefix("run-"))
            .and_then(|name| name.strip_suffix(".json"))
        else {
            continue;
        };
        if !storage::valid_session_id(id)
            || !entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_file()
        {
            continue;
        }
        let Some(bundle) = read_optional(&entry.path())? else {
            continue;
        };
        let sample_count = bundle["samples"].as_array().map_or(0, Vec::len);
        runs.push(json!({
            "id":id,"status":status(&bundle, revision.as_deref()),"source":bundle["source"],
            "solver":bundle["solver"],"case":bundle["case"],"sample_count":sample_count
        }));
    }
    runs.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    Ok(json!({"runs":runs}))
}

pub(crate) fn inspect(project: &Path, session: &str, id: &str) -> Result<Value, String> {
    let path = run_path(project, session, id)?;
    let bundle = read_optional(&path)?.ok_or_else(|| format!("No saved kinematics run {id}"))?;
    Ok(details(
        id,
        bundle,
        live_revision(project, session).as_deref(),
    ))
}

fn identical_run(
    project: &Path,
    session: &str,
    id: &str,
    saved: Value,
    document: Value,
) -> Result<Value, String> {
    if saved != document {
        return Err(format!(
            "Kinematics run {id} already contains a different result"
        ));
    }
    Ok(details(
        id,
        saved,
        live_revision(project, session).as_deref(),
    ))
}

fn run_path(project: &Path, session: &str, id: &str) -> Result<PathBuf, String> {
    if !storage::valid_session_id(id) {
        return Err(
            "Kinematics ID must have 1 to 64 letters, numbers, underscores or hyphens".into(),
        );
    }
    Ok(runs_dir(project, session)?.join(format!("run-{id}.json")))
}

fn runs_dir(project: &Path, session: &str) -> Result<PathBuf, String> {
    Ok(storage::session_dir(project, session)?.join("kinematics"))
}

fn read_optional(path: &Path) -> Result<Option<Value>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut data = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| error.to_string())?;
    if data.len() > MAX_BYTES {
        return Err("Saved kinematics bundle exceeds 8 MiB".into());
    }
    serde_json::from_slice(&data)
        .map(Some)
        .map_err(|error| format!("Invalid saved kinematics bundle: {error}"))
}

fn live_revision(project: &Path, session: &str) -> Option<String> {
    let snapshot = external_analysis::snapshot(project, session).ok()?;
    snapshot["revision"].as_str().map(str::to_owned)
}

fn status(bundle: &Value, revision: Option<&str>) -> &'static str {
    match revision {
        Some(revision) if bundle["source"]["revision"] == revision => "current",
        Some(_) => "stale",
        None => "source_unavailable",
    }
}

fn details(id: &str, bundle: Value, revision: Option<&str>) -> Value {
    json!({"id":id,"status":status(&bundle, revision),"bundle":bundle})
}

fn validate(bundle: &Bundle, placement_ids: &BTreeSet<&str>) -> Result<(), String> {
    if bundle.schema_version != 1 || bundle.source.snapshot_schema_version != 1 {
        return Err("Unsupported kinematics bundle or snapshot schema version".into());
    }
    if bundle.geometry.frame != "assembly" || bundle.geometry.length_unit != "mm" {
        return Err("Kinematics geometry requires the assembly frame and millimetres".into());
    }
    if !(1..=2000).contains(&bundle.samples.len())
        || bundle.metrics.len() > 64
        || bundle.overlays.len() > 64
    {
        return Err("Kinematics requires 1 to 2000 samples and at most 64 metric and 64 overlay definitions".into());
    }
    for label in [
        &bundle.solver.name,
        &bundle.solver.version,
        &bundle.case.id,
        &bundle.case.label,
    ] {
        validate_text(label, 128)?;
    }
    if let Some(notes) = &bundle.case.notes {
        validate_text(notes, 2048)?;
    }
    validate_series(&bundle.sweep)?;
    for assumption in &bundle.case.assumptions {
        validate_text(&assumption.label, 128)?;
        validate_text(&assumption.unit, 128)?;
        validate_number(assumption.value)?;
    }
    for (id, series) in &bundle.metrics {
        validate_series_id(id)?;
        validate_series(series)?;
    }
    for (id, overlay) in &bundle.overlays {
        validate_series_id(id)?;
        validate_text(&overlay.label, 128)?;
    }
    for (index, sample) in bundle.samples.iter().enumerate() {
        validate_sample(sample, bundle, placement_ids)
            .map_err(|error| format!("Kinematics sample {}: {error}", index + 1))?;
    }
    Ok(())
}

fn validate_sample(
    sample: &Sample,
    bundle: &Bundle,
    placement_ids: &BTreeSet<&str>,
) -> Result<(), String> {
    let (value, label) = match sample {
        Sample::Solved { value, label, .. } | Sample::Failed { value, label, .. } => {
            (*value, label)
        }
    };
    validate_number(value)?;
    if let Some(label) = label {
        validate_text(label, 128)?;
    }
    let Sample::Solved {
        placements,
        metrics,
        overlays,
        ..
    } = sample
    else {
        let Sample::Failed { diagnostic, .. } = sample else {
            unreachable!()
        };
        return validate_text(diagnostic, 2048);
    };
    for (id, transform) in placements {
        if !placement_ids.contains(id.as_str()) {
            return Err(format!("Unknown placement {id}"));
        }
        validate_vector(transform.translation_mm)?;
        if !valid_basis(transform.axes) {
            return Err(format!(
                "Placement {id} requires right-handed orthonormal axes"
            ));
        }
    }
    for (id, value) in metrics {
        if !bundle.metrics.contains_key(id) {
            return Err(format!("Undeclared metric {id}"));
        }
        if let Some(value) = value {
            validate_number(*value)?;
        }
    }
    for (id, overlay) in overlays {
        let definition = bundle
            .overlays
            .get(id)
            .ok_or_else(|| format!("Undeclared overlay {id}"))?;
        match overlay {
            Overlay::Point { position_mm } if definition.kind == OverlayKind::Point => {
                validate_vector(*position_mm)?
            }
            Overlay::Axis {
                origin_mm,
                direction,
            } if definition.kind == OverlayKind::Axis => {
                validate_vector(*origin_mm)?;
                if !unit_vector(*direction) {
                    return Err(format!("Overlay {id} requires a unit direction"));
                }
            }
            _ => return Err(format!("Overlay {id} does not match its declared kind")),
        }
    }
    Ok(())
}

fn validate_series(series: &Series) -> Result<(), String> {
    validate_text(&series.label, 128)?;
    validate_text(&series.unit, 128)
}

fn validate_series_id(id: &str) -> Result<(), String> {
    if !storage::valid_session_id(id) {
        return Err(format!("Invalid kinematics series ID {id:?}"));
    }
    Ok(())
}

fn validate_text(value: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > max {
        return Err(format!(
            "Kinematics text must be nonempty and at most {max} UTF-8 bytes"
        ));
    }
    Ok(())
}

fn validate_number(value: f64) -> Result<(), String> {
    if !value.is_finite() {
        return Err("Kinematics values must be finite".into());
    }
    Ok(())
}

fn validate_vector(vector: [f64; 3]) -> Result<(), String> {
    for value in vector {
        validate_number(value)?;
    }
    Ok(())
}

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.into_iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum()
}

fn unit_vector(vector: [f64; 3]) -> bool {
    (dot(vector, vector).sqrt() - 1.0).abs() <= TOLERANCE
}

fn valid_basis([x, y, z]: [[f64; 3]; 3]) -> bool {
    let cross = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    [x, y, z].into_iter().all(unit_vector)
        && dot(x, y).abs() <= TOLERANCE
        && dot(x, z).abs() <= TOLERANCE
        && dot(y, z).abs() <= TOLERANCE
        && (dot(cross, z) - 1.0).abs() <= TOLERANCE
}
