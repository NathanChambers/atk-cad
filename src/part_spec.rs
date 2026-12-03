use crate::storage::valid_session_id;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PartSpec {
    #[serde(default)]
    representation: Representation,
    #[serde(skip_serializing_if = "Option::is_none")]
    material: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    process: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    supplier: Option<Supplier>,
    #[serde(default)]
    mounting_datums: BTreeMap<String, MountingDatum>,
    #[serde(default)]
    critical_dimensions: BTreeMap<String, CriticalDimension>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Representation {
    #[default]
    Modeled,
    Envelope,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Supplier {
    manufacturer: String,
    part_number: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum MountingDatum {
    Point {
        origin_mm: [f64; 3],
    },
    Axis {
        origin_mm: [f64; 3],
        direction: [f64; 3],
    },
    Plane {
        origin_mm: [f64; 3],
        normal: [f64; 3],
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CriticalDimension {
    nominal_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    limits_mm: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inspection: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpecDocument {
    version: u32,
    spec: PartSpec,
}

impl SpecDocument {
    pub(crate) fn mounting_datum(&self, id: &str) -> Option<&MountingDatum> {
        self.spec.mounting_datums.get(id)
    }

    pub(crate) fn report(&self, name: &str) -> Value {
        json!({"name":name,"spec":self.spec})
    }

    pub(crate) fn bom_details(&self) -> Value {
        let procurement = if self.spec.supplier.is_some() {
            "sourced"
        } else if self.spec.process.is_some() {
            "custom"
        } else {
            "unspecified"
        };
        json!({"procurement":procurement,"representation":self.spec.representation,
            "material":self.spec.material,"process":self.spec.process,"supplier":self.spec.supplier,
            "critical_dimensions":self.spec.critical_dimensions})
    }

    pub(crate) fn drawing_notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if matches!(self.spec.representation, Representation::Envelope) {
            notes.push("Geometry: supplier envelope only".to_owned());
        }
        if let Some(material) = &self.spec.material {
            notes.push(format!("Material: {material}"));
        }
        if let Some(process) = &self.spec.process {
            notes.push(format!("Process: {process}"));
        }
        if let Some(supplier) = &self.spec.supplier {
            let mut note = format!(
                "Supplier: {} · {}",
                supplier.manufacturer, supplier.part_number
            );
            if let Some(revision) = &supplier.revision {
                note.push_str(&format!(" · revision {revision}"));
            }
            notes.push(note);
        }
        for (id, dimension) in &self.spec.critical_dimensions {
            let mut note = format!("{id}: {} mm nominal", dimension.nominal_mm);
            if let Some([lower, upper]) = dimension.limits_mm {
                note.push_str(&format!(" · limits {lower} to {upper} mm"));
            }
            if let Some(fit) = &dimension.fit {
                note.push_str(&format!(" · fit {fit}"));
            }
            notes.push(note);
            if let Some(inspection) = &dimension.inspection {
                notes.push(format!("Inspect {id}: {inspection}"));
            }
        }
        notes
    }
}

impl PartSpec {
    pub(crate) fn into_document(self) -> Result<SpecDocument, String> {
        self.validate()?;
        Ok(SpecDocument {
            version: 1,
            spec: self,
        })
    }

    fn validate(&self) -> Result<(), String> {
        validate_optional_text("Material", self.material.as_deref())?;
        validate_optional_text("Process", self.process.as_deref())?;
        if let Some(supplier) = &self.supplier {
            validate_optional_text("Manufacturer", Some(&supplier.manufacturer))?;
            validate_optional_text("Part number", Some(&supplier.part_number))?;
            validate_optional_text("Supplier revision", supplier.revision.as_deref())?;
            validate_optional_text("Supplier source", supplier.source.as_deref())?;
        }

        for (id, datum) in &self.mounting_datums {
            validate_id("mounting datum", id)?;
            datum.validate(id)?;
        }

        for (id, dimension) in &self.critical_dimensions {
            validate_id("critical dimension", id)?;
            dimension.validate(id)?;
        }
        Ok(())
    }
}

impl MountingDatum {
    fn validate(&self, id: &str) -> Result<(), String> {
        let (origin, vector) = match self {
            Self::Point { origin_mm } => (origin_mm, None),
            Self::Axis {
                origin_mm,
                direction,
            } => (origin_mm, Some(direction)),
            Self::Plane { origin_mm, normal } => (origin_mm, Some(normal)),
        };
        if origin.iter().any(|coordinate| !coordinate.is_finite()) {
            return Err(format!("Mounting datum '{id}' requires a finite origin"));
        }

        if let Some(vector) = vector {
            let length = vector[0].hypot(vector[1]).hypot(vector[2]);
            if !length.is_finite() || length <= 1e-12 {
                return Err(format!(
                    "Mounting datum '{id}' requires a finite, nonzero vector"
                ));
            }
        }
        Ok(())
    }
}

impl CriticalDimension {
    fn validate(&self, id: &str) -> Result<(), String> {
        if !self.nominal_mm.is_finite() {
            return Err(format!(
                "Critical dimension '{id}' requires a finite nominal value"
            ));
        }

        if let Some([lower, upper]) = self.limits_mm {
            let valid = lower.is_finite()
                && upper.is_finite()
                && lower <= self.nominal_mm
                && self.nominal_mm <= upper;
            if !valid {
                return Err(format!(
                    "Critical dimension '{id}' requires limits containing its nominal value"
                ));
            }
        }

        validate_optional_text(&format!("Fit for '{id}'"), self.fit.as_deref())?;
        validate_optional_text(
            &format!("Inspection for '{id}'"),
            self.inspection.as_deref(),
        )
    }
}

pub(crate) fn document_path(directory: &Path) -> PathBuf {
    directory.join("part-spec.json")
}

pub(crate) fn report(directory: &Path, name: &str) -> Result<Value, String> {
    let document = load_document(directory)?;
    match document {
        Some(document) => Ok(document.report(name)),
        None => Ok(json!({"name":name,"spec":null})),
    }
}

pub(crate) fn load_document(directory: &Path) -> Result<Option<SpecDocument>, String> {
    let content = match fs::read_to_string(document_path(directory)) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(format!("Read part specification: {error}")),
    };
    let document: SpecDocument = serde_json::from_str(&content)
        .map_err(|error| format!("Read part specification JSON: {error}"))?;
    if document.version != 1 {
        return Err(format!(
            "Unsupported part specification version {}",
            document.version
        ));
    }

    document.spec.validate()?;
    Ok(Some(document))
}

fn validate_optional_text(field: &str, text: Option<&str>) -> Result<(), String> {
    if text.is_some_and(|text| text.trim().is_empty()) {
        return Err(format!("{field} must not be blank"));
    }
    Ok(())
}

fn validate_id(field: &str, id: &str) -> Result<(), String> {
    if !valid_session_id(id) {
        return Err(format!("Invalid {field} ID '{id}'"));
    }
    Ok(())
}
