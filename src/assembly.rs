use crate::model::{micrometres, valid_name};
use crate::parameters::Parameters;
use crate::preview::{self, Mesh};
use crate::solid::ParameterGeometry;
use crate::storage::{self, Model};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

const MAX_NESTED_DEPTH: usize = 32;
const MAX_EXPANDED_ITEMS: usize = 512;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AssemblyInput {
    name: String,
    items: Vec<Item>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default)]
    translation_mm: [f64; 3],
    #[serde(default)]
    rotation_deg: [f64; 3],
}

pub(crate) struct Assembly {
    pub(crate) input: AssemblyInput,
}

#[derive(Clone, Copy, Serialize)]
struct Transform {
    axes: [[f64; 3]; 3],
    #[serde(rename = "translation_mm")]
    translation: [f64; 3],
}

struct ReferenceTraversal {
    active: BTreeSet<String>,
    remaining: usize,
}

#[derive(Clone, Serialize)]
struct ItemSummary {
    id: String,
    label: String,
    session: String,
    origin_mm: [f64; 3],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    parameter_dependencies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct PreviewLeaf {
    #[serde(flatten)]
    item: ItemSummary,
    mesh: Option<Mesh>,
    transform: Transform,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    parameter_geometry: Vec<ParameterGeometry>,
}

struct LeafGeometry {
    mesh: Mesh,
    parameter_geometry: Vec<ParameterGeometry>,
}

#[derive(Serialize)]
struct PreviewNode {
    #[serde(flatten)]
    item: ItemSummary,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<Vec<Self>>,
}

impl AssemblyInput {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn catalog_items(&self) -> impl Iterator<Item = (&str, &str, Option<&str>)> {
        self.items.iter().map(|item| {
            (
                item.id.as_str(),
                item.session.as_str(),
                item.label.as_deref(),
            )
        })
    }
}

impl Assembly {
    pub(crate) fn new(mut input: AssemblyInput) -> Result<Self, String> {
        input.name = valid_name(&input.name)?;
        if !(1..=32).contains(&input.items.len()) {
            return Err("An assembly requires between 1 and 32 items".into());
        }

        let mut ids = BTreeSet::new();
        for item in &mut input.items {
            if !storage::valid_session_id(&item.id) {
                return Err(format!("Invalid assembly item ID '{}'", item.id));
            }

            if !ids.insert(item.id.as_str()) {
                return Err(format!("Duplicate assembly item ID '{}'", item.id));
            }

            if !storage::valid_session_id(&item.session) {
                return Err(format!("Invalid source session '{}'", item.session));
            }

            if let Some(label) = &mut item.label {
                *label = valid_name(label)?;
            }

            for coordinate in item.translation_mm {
                micrometres(coordinate)?;
            }
            if !item.rotation_deg.iter().all(|angle| angle.is_finite()) {
                return Err("Assembly rotation angles must be finite".into());
            }
        }

        Ok(Self { input })
    }

    pub(crate) fn validate_references(
        &self,
        project: &Path,
        directory: &Path,
    ) -> Result<(), String> {
        let target = directory
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("session-"))
            .unwrap_or_default();
        let mut traversal = ReferenceTraversal::new();
        traversal.active.insert(target.to_ascii_lowercase());
        let parameters = Parameters::load(project)?;
        self.validate_items(project, &parameters, &mut traversal)
    }

    fn validate_items(
        &self,
        project: &Path,
        parameters: &Parameters,
        traversal: &mut ReferenceTraversal,
    ) -> Result<(), String> {
        for item in &self.input.items {
            let key = traversal.enter(&item.session)?;
            if let Model::Assembly(assembly) = item.source(project, parameters)? {
                assembly.validate_items(project, parameters, traversal)?;
            }
            traversal.active.remove(&key);
        }

        Ok(())
    }

    pub(crate) fn inspect(&self) -> Value {
        json!({"assembly":self.input,"item_count":self.input.items.len()})
    }

    pub(crate) fn preview(&self, project: &Path, parameters: &Parameters) -> Value {
        let (items, tree) = self.resolve_preview(project, parameters);
        let mut lower = [f64::INFINITY; 3];
        let mut upper = [f64::NEG_INFINITY; 3];
        for mesh in items.iter().filter_map(|item| item.mesh.as_ref()) {
            for &point in &mesh.vertices {
                for axis in 0..3 {
                    lower[axis] = lower[axis].min(point[axis]);
                    upper[axis] = upper[axis].max(point[axis]);
                }
            }
        }

        let size_mm: [f64; 3] = if lower[0].is_finite() {
            std::array::from_fn(|axis| ((upper[axis] - lower[axis]) * 1e6).round() / 1e6)
        } else {
            [0.0; 3]
        };
        let mut result = json!({"name":self.input.name,"size_mm":size_mm,"assembly_items":items,"drawing_svg":null});
        if tree.iter().any(|node| node.children.is_some()) {
            result["assembly_tree"] = json!(tree);
        }

        result
    }

    pub(crate) fn preview_meshes(&self, project: &Path, parameters: &Parameters) -> Vec<Mesh> {
        let (items, _) = self.resolve_preview(project, parameters);
        items.into_iter().filter_map(|item| item.mesh).collect()
    }

    fn resolve_preview(
        &self,
        project: &Path,
        parameters: &Parameters,
    ) -> (Vec<PreviewLeaf>, Vec<PreviewNode>) {
        let mut traversal = ReferenceTraversal::new();
        let mut leaves = Vec::new();
        let tree = self.resolve_items(
            project,
            parameters,
            "",
            Transform::IDENTITY,
            &mut traversal,
            &mut leaves,
        );
        (leaves, tree)
    }

    fn resolve_items(
        &self,
        project: &Path,
        parameters: &Parameters,
        prefix: &str,
        parent: Transform,
        traversal: &mut ReferenceTraversal,
        leaves: &mut Vec<PreviewLeaf>,
    ) -> Vec<PreviewNode> {
        let mut nodes = Vec::with_capacity(self.input.items.len());
        for item in &self.input.items {
            let id = if prefix.is_empty() {
                item.id.clone()
            } else {
                format!("{prefix}/{}", item.id)
            };
            let transform = parent.compose(item.transform());
            let node = match traversal.enter(&item.session) {
                Ok(key) => {
                    let node = match item.source(project, parameters) {
                        Ok(Model::Assembly(assembly)) => {
                            let summary = item.summary(
                                id.clone(),
                                &assembly.input.name,
                                transform.translation,
                                None,
                                &[],
                            );
                            let children = assembly.resolve_items(
                                project, parameters, &id, transform, traversal, leaves,
                            );
                            PreviewNode {
                                item: summary,
                                kind: "assembly",
                                children: Some(children),
                            }
                        }
                        Ok(Model::Part(part)) => {
                            let preview = preview::geometry(&part).map(|mesh| LeafGeometry {
                                mesh,
                                parameter_geometry: Vec::new(),
                            });
                            item.leaf(id, part.name(), transform, preview, &[], leaves)
                        }
                        Ok(Model::Solid(solid)) => {
                            let mesh = solid.mesh().preview();
                            let parameter_geometry = solid.parameter_geometry(&mesh);
                            let preview = LeafGeometry {
                                mesh,
                                parameter_geometry,
                            };
                            item.leaf(
                                id,
                                &solid.input.name,
                                transform,
                                Ok(preview),
                                solid.parameter_dependencies(),
                                leaves,
                            )
                        }
                        Err(error) => {
                            item.leaf(id, &item.session, transform, Err(error), &[], leaves)
                        }
                    };
                    traversal.active.remove(&key);
                    node
                }
                Err(error) => item.leaf(id, &item.session, transform, Err(error), &[], leaves),
            };
            nodes.push(node);
        }

        nodes
    }
}

impl Item {
    fn source(&self, project: &Path, parameters: &Parameters) -> Result<Model, String> {
        let path = storage::session_dir(project, &self.session)?.join("part.json");
        storage::load_model_with_parameters(&path, parameters)
            .map_err(|error| format!("Source '{}': {error}", self.session))
    }

    fn summary(
        &self,
        id: String,
        name: &str,
        origin_mm: [f64; 3],
        error: Option<String>,
        parameter_dependencies: &[String],
    ) -> ItemSummary {
        ItemSummary {
            id,
            label: self.label.as_deref().unwrap_or(name).to_owned(),
            session: self.session.clone(),
            origin_mm,
            error,
            parameter_dependencies: parameter_dependencies.to_vec(),
        }
    }

    fn leaf(
        &self,
        id: String,
        name: &str,
        transform: Transform,
        preview: Result<LeafGeometry, String>,
        parameter_dependencies: &[String],
        leaves: &mut Vec<PreviewLeaf>,
    ) -> PreviewNode {
        let (mesh, parameter_geometry, error) = match preview {
            Ok(mut preview) => {
                for point in &mut preview.mesh.vertices {
                    *point = transform.apply(*point);
                }
                for geometry in &mut preview.parameter_geometry {
                    geometry.transform(|point| transform.apply(point));
                }
                (Some(preview.mesh), preview.parameter_geometry, None)
            }
            Err(error) => (None, Vec::new(), Some(error)),
        };

        let item = self.summary(
            id,
            name,
            transform.translation,
            error,
            parameter_dependencies,
        );
        leaves.push(PreviewLeaf {
            item: item.clone(),
            mesh,
            transform,
            parameter_geometry,
        });
        PreviewNode {
            item,
            kind: "part",
            children: None,
        }
    }

    fn transform(&self) -> Transform {
        let [(sx, cx), (sy, cy), (sz, cz)] = self.rotation_deg.map(|angle| {
            let (sin, cos) = angle.rem_euclid(360.0).to_radians().sin_cos();
            ((sin * 1e15).round() / 1e15, (cos * 1e15).round() / 1e15)
        });
        let axes = Transform::IDENTITY.axes.map(|[x, y, z]| {
            let [y, z] = [cx * y - sx * z, sx * y + cx * z];
            let [x, z] = [cy * x + sy * z, -sy * x + cy * z];
            [cz * x - sz * y, sz * x + cz * y, z]
        });

        Transform {
            axes,
            translation: self.translation_mm,
        }
    }
}

impl Transform {
    const IDENTITY: Self = Self {
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0; 3],
    };

    fn compose(self, child: Self) -> Self {
        let axes = child.axes.map(|axis| self.rotate(axis));
        let translation = self.apply(child.translation);
        Self { axes, translation }
    }

    fn rotate(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|axis| {
            self.axes[0][axis] * x + self.axes[1][axis] * y + self.axes[2][axis] * z
        })
    }

    fn apply(self, point: [f64; 3]) -> [f64; 3] {
        let rotated = self.rotate(point);
        std::array::from_fn(|axis| rotated[axis] + self.translation[axis])
    }
}

impl ReferenceTraversal {
    fn new() -> Self {
        Self {
            active: BTreeSet::new(),
            remaining: MAX_EXPANDED_ITEMS,
        }
    }

    fn enter(&mut self, session: &str) -> Result<String, String> {
        let key = session.to_ascii_lowercase();
        if self.active.contains(&key) {
            return Err(format!("Assembly cycle through source '{session}'"));
        }

        if self.active.len() >= MAX_NESTED_DEPTH {
            return Err(format!("Assembly exceeds {MAX_NESTED_DEPTH} nested levels"));
        }

        if self.remaining == 0 {
            return Err(format!(
                "Assembly exceeds {MAX_EXPANDED_ITEMS} expanded items"
            ));
        }

        self.remaining -= 1;
        self.active.insert(key.clone());
        Ok(key)
    }
}
