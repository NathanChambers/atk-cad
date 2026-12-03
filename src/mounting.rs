use crate::assembly::{Assembly, Transform};
use crate::parameters::Parameters;
use crate::part_spec::{self, MountingDatum};
use crate::storage::{load_asset_document_from, session_dir};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MountPlacement {
    id: String,
    session: String,
    label: Option<String>,
    source_datum: String,
    target_item: String,
    target_datum: String,
    rotation_deg: [f64; 3],
    alignment: Option<Alignment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Alignment {
    Same,
    Opposed,
}

#[derive(Serialize)]
pub(crate) struct PlacementReport {
    id: String,
    session: String,
    source_datum: String,
    target_item: String,
    target_datum: String,
    rotation_deg: [f64; 3],
    translation_mm: [f64; 3],
    target_origin_mm: [f64; 3],
    source_origin_mm: [f64; 3],
    origin_error_mm: f64,
}

pub(crate) fn place(
    assembly: Assembly,
    project: &Path,
    placement: MountPlacement,
) -> Result<(Assembly, PlacementReport), String> {
    if placement
        .rotation_deg
        .iter()
        .any(|angle| !angle.is_finite())
    {
        return Err("Mounting rotation angles must be finite".into());
    }

    let parameters = Parameters::load(project)?;
    let (target_session, target_transform) =
        assembly.mounting_target(&placement.target_item, &parameters)?;
    let source = load_datum(project, &placement.session, &placement.source_datum)?;
    let target = load_datum(project, target_session, &placement.target_datum)?;
    let rotation = Transform::from_euler(placement.rotation_deg, [0.0; 3]);
    let (source_origin, target_origin) = match (source, target) {
        (
            MountingDatum::Point { origin_mm: source },
            MountingDatum::Point { origin_mm: target },
        ) => {
            if placement.alignment.is_some() {
                return Err("Point datums do not have a direction alignment".into());
            }
            (source, target)
        }
        (
            MountingDatum::Axis {
                origin_mm: source,
                direction: source_vector,
            },
            MountingDatum::Axis {
                origin_mm: target,
                direction: target_vector,
            },
        )
        | (
            MountingDatum::Plane {
                origin_mm: source,
                normal: source_vector,
            },
            MountingDatum::Plane {
                origin_mm: target,
                normal: target_vector,
            },
        ) => {
            validate_alignment(
                rotation.rotate(source_vector),
                target_transform.rotate(target_vector),
                placement.alignment,
            )?;
            (source, target)
        }
        _ => return Err("Source and target mounting datums must have the same kind".into()),
    };

    let target_origin_mm = target_transform.apply(target_origin);
    let rotated_source = rotation.rotate(source_origin);
    let translation_mm = std::array::from_fn(|axis| {
        ((target_origin_mm[axis] - rotated_source[axis]) * 1000.0).round() / 1000.0
    });
    let transform = Transform::from_euler(placement.rotation_deg, translation_mm);
    let source_origin_mm = transform.apply(source_origin);
    let residual = std::array::from_fn(|axis| source_origin_mm[axis] - target_origin_mm[axis]);
    let assembly = assembly.append_mount(
        placement.id.clone(),
        placement.session.clone(),
        placement.label,
        placement.rotation_deg,
        translation_mm,
    )?;
    let report = PlacementReport {
        id: placement.id,
        session: placement.session,
        source_datum: placement.source_datum,
        target_item: placement.target_item,
        target_datum: placement.target_datum,
        rotation_deg: placement.rotation_deg,
        translation_mm,
        target_origin_mm,
        source_origin_mm,
        origin_error_mm: length(residual),
    };
    Ok((assembly, report))
}

fn load_datum(project: &Path, session: &str, id: &str) -> Result<MountingDatum, String> {
    let directory = session_dir(project, session)?;
    let asset = load_asset_document_from(&directory)?;
    if asset.assembly.is_some() {
        return Err(format!(
            "Mounting datum '{id}' requires a part or solid session, got '{session}'"
        ));
    }
    let document = part_spec::load_document(&directory)?
        .ok_or_else(|| format!("Session '{session}' has no part specification"))?;
    document
        .mounting_datum(id)
        .copied()
        .ok_or_else(|| format!("No mounting datum '{id}' in session '{session}'"))
}

fn validate_alignment(
    source: [f64; 3],
    target: [f64; 3],
    alignment: Option<Alignment>,
) -> Result<(), String> {
    let sign = if matches!(alignment, Some(Alignment::Opposed)) {
        -1.0
    } else {
        1.0
    };
    let source_length = length(source);
    let target_length = length(target);
    let residual = std::array::from_fn(|axis| {
        source[axis] / source_length - sign * target[axis] / target_length
    });
    let error = length(residual);
    if !error.is_finite() || error > 1e-6 {
        return Err(
            "Requested rotation does not align source and target mounting directions".into(),
        );
    }
    Ok(())
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}
