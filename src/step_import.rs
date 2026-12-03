use crate::assembly::Transform;
use crate::model::{MAX_MM, micrometres, valid_name};
use manifold_rust::{
    manifold::Manifold,
    types::{Error, MeshGL64},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TRIANGLES: usize = 200_000;
const RESPONSE_PREFIX: &str = "ATK_STEP_MESH ";
const CONVERTER: &str = include_str!("step_import.py");
static NEXT_SNAPSHOT: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepUnitPolicy {
    StepContext,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportedStep {
    source: StepSource,
    rotation_deg: [f64; 3],
    translation_mm: [f64; 3],
    mesh: StepMesh,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StepSource {
    file_name: String,
    sha256: String,
    units: StepUnitPolicy,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StepMesh {
    vertices_mm: Vec<[f64; 3]>,
    triangles: Vec<[usize; 3]>,
}

struct Snapshot {
    directory: PathBuf,
    file: PathBuf,
}

pub(crate) fn recipe(
    source: &Path,
    name: &str,
    units: StepUnitPolicy,
    rotation_deg: [f64; 3],
    translation_mm: [f64; 3],
) -> Result<Value, String> {
    let name = valid_name(name)?;
    validate_orientation(rotation_deg, translation_mm)?;

    let extension = source.extension().and_then(|value| value.to_str());
    if !extension.is_some_and(|value| {
        value.eq_ignore_ascii_case("step") || value.eq_ignore_ascii_case("stp")
    }) {
        return Err("Supplier import requires a .step or .stp source".into());
    }
    let file_name = source
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("STEP source file name must be valid UTF-8")?
        .to_owned();
    let provider = std::env::var_os("ATK_CAD_PVPYTHON")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
        .ok_or(
            "Configure ATK_CAD_PVPYTHON with the absolute path to ParaView's pvpython executable",
        )?;
    let file = File::open(source).map_err(|error| format!("Open STEP source: {error}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Read STEP source: {error}"))?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err("STEP source exceeds the 64 MiB import limit".into());
    }
    if !bytes.starts_with(b"ISO-10303-21;") {
        return Err("STEP source must be an ISO-10303-21 exchange file".into());
    }

    let snapshot = Snapshot::new(&bytes)?;
    let output = Command::new(provider)
        .arg("-c")
        .arg(CONVERTER)
        .arg(&snapshot.file)
        .arg(MAX_TRIANGLES.to_string())
        .output()
        .map_err(|error| format!("Start STEP converter: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: String = stderr.trim().chars().take(500).collect();
        return Err(format!(
            "STEP converter failed ({}): {detail}",
            output.status
        ));
    }

    let stdout =
        String::from_utf8(output.stdout).map_err(|_| "STEP converter output is not UTF-8")?;
    let json = stdout
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix(RESPONSE_PREFIX))
        .ok_or("STEP converter returned no mesh")?;
    let mesh =
        serde_json::from_str(json).map_err(|error| format!("Read converted STEP mesh: {error}"))?;
    let source = StepSource {
        file_name,
        sha256: format!("{:x}", Sha256::digest(bytes)),
        units,
    };
    let imported = ImportedStep {
        source,
        rotation_deg,
        translation_mm,
        mesh,
    };
    let mut base = serde_json::to_value(imported).map_err(|error| error.to_string())?;
    base["shape"] = json!("imported_step");
    Ok(json!({"name":name,"base":base,"operations":[]}))
}

impl ImportedStep {
    pub(crate) fn evaluate(&self) -> Result<Manifold, String> {
        validate_orientation(self.rotation_deg, self.translation_mm)?;
        let mesh = &self.mesh;
        if mesh.triangles.is_empty()
            || mesh.triangles.len() > MAX_TRIANGLES
            || mesh.vertices_mm.is_empty()
            || mesh.vertices_mm.len() > 3 * mesh.triangles.len()
        {
            return Err("STEP tessellation is empty or exceeds the mesh size limit".into());
        }

        let transform = Transform::from_euler(self.rotation_deg, self.translation_mm);
        let mut vertices = Vec::with_capacity(3 * mesh.vertices_mm.len());
        for &point in &mesh.vertices_mm {
            let point = transform.apply(point);
            for coordinate in point {
                if !coordinate.is_finite() || coordinate.abs() > MAX_MM {
                    return Err("Transformed STEP mesh points must be within ±100000 mm".into());
                }
                vertices.push(coordinate);
            }
        }
        let mut triangles = Vec::with_capacity(3 * mesh.triangles.len());
        for &[a, b, c] in &mesh.triangles {
            if a == b || b == c || a == c || a.max(b).max(c) >= mesh.vertices_mm.len() {
                return Err("STEP tessellation contains an invalid triangle".into());
            }
            triangles.extend([a as u64, b as u64, c as u64]);
        }
        let mesh = MeshGL64 {
            num_prop: 3,
            vert_properties: vertices,
            tri_verts: triangles,
            ..Default::default()
        };
        let shape = Manifold::from_mesh_gl64(&mesh);
        if shape.status() != Error::NoError || shape.volume() <= 0.0 || shape.decompose().len() != 1
        {
            return Err(
                "STEP tessellation must form one watertight, outward-oriented solid".into(),
            );
        }
        Ok(shape)
    }
}

impl Snapshot {
    fn new(bytes: &[u8]) -> Result<Self, String> {
        loop {
            let sequence = NEXT_SNAPSHOT.fetch_add(1, Ordering::Relaxed);
            let directory = std::env::temp_dir()
                .join(format!("atk-cad-step-{}-{sequence}", std::process::id()));
            match fs::create_dir(&directory) {
                Ok(()) => {
                    let snapshot = Self {
                        file: directory.join("source.step"),
                        directory,
                    };
                    fs::write(&snapshot.file, bytes)
                        .map_err(|error| format!("Write STEP snapshot: {error}"))?;
                    return Ok(snapshot);
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("Stage STEP snapshot: {error}")),
            }
        }
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.directory);
    }
}

fn validate_orientation(rotation_deg: [f64; 3], translation_mm: [f64; 3]) -> Result<(), String> {
    if rotation_deg.iter().any(|angle| !angle.is_finite()) {
        return Err("STEP orientation must use finite rotation angles".into());
    }
    for coordinate in translation_mm {
        micrometres(coordinate)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_mesh_preserves_orientation_and_requires_closed_faces() {
        let mut part = ImportedStep {
            source: StepSource {
                file_name: "test.step".to_owned(),
                sha256: "0".repeat(64),
                units: StepUnitPolicy::StepContext,
            },
            rotation_deg: [0.0, 0.0, 90.0],
            translation_mm: [5.0, 6.0, 7.0],
            mesh: StepMesh {
                vertices_mm: vec![[0., 0., 0.], [2., 0., 0.], [0., 3., 0.], [0., 0., 4.]],
                triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
            },
        };
        let shape = part.evaluate().unwrap();
        let bounds = shape.bounding_box();
        assert_eq!([bounds.min.x, bounds.min.y, bounds.min.z], [2.0, 6.0, 7.0]);
        assert_eq!([bounds.max.x, bounds.max.y, bounds.max.z], [5.0, 8.0, 11.0]);
        assert!((shape.volume() - 4.0).abs() < 1e-12);

        part.mesh.triangles.pop();
        assert!(matches!(part.evaluate(), Err(error) if error.contains("watertight")));
        part.mesh.triangles.push([1, 2, 4]);
        assert!(matches!(part.evaluate(), Err(error) if error.contains("invalid triangle")));
    }
}
