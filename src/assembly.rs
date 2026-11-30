use crate::model::{micrometres, valid_name};
pub(crate) use crate::motion::JointInput;
use crate::motion::{self, CollisionBody};
use crate::parameters::Parameters;
use crate::preview::{self, Mesh};
use crate::solid::ParameterGeometry;
use crate::storage::{self, Model};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MAX_NESTED_DEPTH: usize = 32;
const MAX_EXPANDED_ITEMS: usize = 512;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AssemblyInput {
    name: String,
    items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) joints: Vec<JointInput>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pose: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) checks: BTreeMap<String, crate::checks::Sequence>,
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

pub(crate) struct PreparedCollision {
    bodies: Vec<CollisionBody>,
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Transform {
    pub(crate) axes: [[f64; 3]; 3],
    #[serde(rename = "translation_mm")]
    pub(crate) translation: [f64; 3],
}

struct ReferenceTraversal {
    active: BTreeSet<String>,
    remaining: usize,
}

struct CollisionTraversal<'a> {
    project: &'a Path,
    parameters: &'a Parameters,
    references: ReferenceTraversal,
    bodies: Vec<CollisionBody>,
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

        let mut joint_ids = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for joint in &mut input.joints {
            joint.validate()?;
            validate_joint_target(&input.items, joint)?;
            if !joint_ids.insert(joint.id.as_str()) {
                return Err(format!("Duplicate joint ID '{}'", joint.id));
            }
            if !targets.insert(joint.item.as_str()) {
                return Err(format!("Item '{}' already has a joint", joint.item));
            }
        }
        validate_pose(&input.joints, &input.pose)?;
        crate::checks::validate(&input)?;
        Ok(Self { input })
    }

    pub(crate) fn set_joint(&mut self, mut joint: JointInput) -> Result<(), String> {
        joint.validate()?;
        validate_joint_target(&self.input.items, &joint)?;
        let target_in_use = self
            .input
            .joints
            .iter()
            .any(|other| other.id != joint.id && other.item == joint.item);
        if target_in_use {
            return Err(format!("Item '{}' already has a joint", joint.item));
        }

        let position = self.input.pose.get(&joint.id).copied().unwrap_or_default();
        joint.validate_position(position)?;
        if let Some(index) = self
            .input
            .joints
            .iter()
            .position(|existing| existing.id == joint.id)
        {
            let original = std::mem::replace(&mut self.input.joints[index], joint);
            if let Err(error) = crate::checks::validate(&self.input) {
                self.input.joints[index] = original;
                return Err(error);
            }
        } else {
            self.input.joints.push(joint);
        }
        Ok(())
    }

    pub(crate) fn set_pose(&mut self, pose: BTreeMap<String, f64>) -> Result<(), String> {
        validate_pose(&self.input.joints, &pose)?;
        for (id, position) in pose {
            if position == 0.0 {
                self.input.pose.remove(&id);
            } else {
                self.input.pose.insert(id, position);
            }
        }
        Ok(())
    }

    pub(crate) fn check_assembly_clearance(
        &self,
        project: &Path,
        parameters: &Parameters,
        pose: &BTreeMap<String, f64>,
    ) -> Result<Value, String> {
        validate_pose(&self.input.joints, pose)?;
        self.prepare_collision(project, parameters)?
            .check_clearance(self, pose)
    }

    pub(crate) fn check_motion(
        &self,
        project: &Path,
        parameters: &Parameters,
        joint: &str,
        pose: &BTreeMap<String, f64>,
    ) -> Result<Value, String> {
        self.joint(joint)?;
        validate_pose(&self.input.joints, pose)?;
        self.prepare_collision(project, parameters)?
            .check_motion(self, joint, pose)
    }

    pub(crate) fn joint(&self, id: &str) -> Result<&JointInput, String> {
        self.input
            .joints
            .iter()
            .find(|joint| joint.id == id)
            .ok_or_else(|| format!("Unknown joint '{id}'"))
    }

    pub(crate) fn pose_with(
        &self,
        pose: &BTreeMap<String, f64>,
    ) -> Result<BTreeMap<String, f64>, String> {
        validate_pose(&self.input.joints, pose)?;
        let mut merged = self.pose_values();
        merged.extend(pose.iter().map(|(id, &position)| (id.clone(), position)));
        Ok(merged)
    }

    fn pose_values(&self) -> BTreeMap<String, f64> {
        self.input
            .joints
            .iter()
            .map(|joint| {
                let position = self.input.pose.get(&joint.id).copied().unwrap_or_default();
                (joint.id.clone(), position)
            })
            .collect()
    }

    pub(crate) fn prepare_collision(
        &self,
        project: &Path,
        parameters: &Parameters,
    ) -> Result<PreparedCollision, String> {
        let mut traversal = CollisionTraversal {
            project,
            parameters,
            references: ReferenceTraversal::new(),
            bodies: Vec::new(),
        };
        self.collect_collision_bodies(&BTreeMap::new(), "", Transform::IDENTITY, &mut traversal)?;
        Ok(PreparedCollision {
            bodies: traversal.bodies,
        })
    }

    fn collect_collision_bodies(
        &self,
        pose: &BTreeMap<String, f64>,
        prefix: &str,
        parent: Transform,
        traversal: &mut CollisionTraversal<'_>,
    ) -> Result<(), String> {
        for item in &self.input.items {
            let id = item.qualified_id(prefix);
            let transform = parent.compose(self.posed_item_transform(item, pose));
            let key = traversal.references.enter(&item.session)?;
            match item.source(traversal.project, traversal.parameters)? {
                Model::Assembly(assembly) => assembly.collect_collision_bodies(
                    &assembly.input.pose,
                    &id,
                    transform,
                    traversal,
                )?,
                Model::Part(part) => traversal
                    .bodies
                    .extend(CollisionBody::part(&id, &part, transform)?),
                Model::Solid(solid) => {
                    traversal.bodies.push(CollisionBody::solid(
                        &id,
                        &solid.input.name,
                        solid.manifold(),
                        transform,
                    )?);
                }
            }
            traversal.references.active.remove(&key);
        }
        Ok(())
    }

    fn posed_item_transform(&self, item: &Item, pose: &BTreeMap<String, f64>) -> Transform {
        let baseline = item.transform();
        let Some(joint) = self.input.joints.iter().find(|joint| joint.item == item.id) else {
            return baseline;
        };
        let position = pose.get(&joint.id).copied().unwrap_or_default();
        joint.transform(position).compose(baseline)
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
        if !self.input.joints.is_empty() {
            result["joints"] = json!(self.input.joints);
            result["pose"] = json!(self.pose_values());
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
            let id = item.qualified_id(prefix);
            let transform = parent.compose(self.posed_item_transform(item, &self.input.pose));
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

impl PreparedCollision {
    pub(crate) fn check_clearance(
        &self,
        assembly: &Assembly,
        pose: &BTreeMap<String, f64>,
    ) -> Result<Value, String> {
        let pose = assembly.pose_with(pose)?;
        let bodies = self.placed_bodies(assembly, &pose)?;
        motion::check_clearance(&bodies)
    }

    pub(crate) fn check_motion(
        &self,
        assembly: &Assembly,
        joint: &str,
        pose: &BTreeMap<String, f64>,
    ) -> Result<Value, String> {
        let joint = assembly.joint(joint)?;
        let pose = assembly.pose_with(pose)?;
        let bodies = self.placed_bodies(assembly, &pose)?;
        motion::check_motion(joint, pose[&joint.id], &bodies)
    }

    fn placed_bodies(
        &self,
        assembly: &Assembly,
        pose: &BTreeMap<String, f64>,
    ) -> Result<Vec<CollisionBody>, String> {
        let transforms: Vec<_> = assembly
            .input
            .joints
            .iter()
            .filter_map(|joint| {
                let position = pose[&joint.id];
                (position != 0.0).then(|| (joint.item.as_str(), joint.transform(position)))
            })
            .collect();
        self.bodies
            .iter()
            .map(|body| {
                let transform = transforms.iter().find(|(item, _)| body.belongs_to(item));
                match transform {
                    Some((_, transform)) => body.placed(*transform),
                    None => Ok(body.clone()),
                }
            })
            .collect()
    }
}

impl Item {
    fn qualified_id(&self, prefix: &str) -> String {
        if prefix.is_empty() {
            return self.id.clone();
        }
        format!("{prefix}/{}", self.id)
    }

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
    pub(crate) const IDENTITY: Self = Self {
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0; 3],
    };

    fn compose(self, child: Self) -> Self {
        let axes = child.axes.map(|axis| self.rotate(axis));
        let translation = self.apply(child.translation);
        Self { axes, translation }
    }

    pub(crate) fn rotate(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|axis| {
            self.axes[0][axis] * x + self.axes[1][axis] * y + self.axes[2][axis] * z
        })
    }

    pub(crate) fn apply(self, point: [f64; 3]) -> [f64; 3] {
        let rotated = self.rotate(point);
        std::array::from_fn(|axis| rotated[axis] + self.translation[axis])
    }
}

fn validate_joint_target(items: &[Item], joint: &JointInput) -> Result<(), String> {
    if !items.iter().any(|item| item.id == joint.item) {
        return Err(format!(
            "Joint '{}' targets unknown direct assembly item '{}'",
            joint.id, joint.item
        ));
    }
    Ok(())
}

fn validate_pose(joints: &[JointInput], pose: &BTreeMap<String, f64>) -> Result<(), String> {
    for (id, &position) in pose {
        let joint = joints
            .iter()
            .find(|joint| joint.id == *id)
            .ok_or_else(|| format!("Unknown joint '{id}'"))?;
        joint.validate_position(position)?;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn preview_and_clearance_include_nested_leaves_and_other_preview_joints() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project =
            std::env::temp_dir().join(format!("atk-cad-joints-{}-{stamp}", std::process::id()));
        let profile = json!({"version":1,"part":{"name":"Profile","height_mm":1,"profile_mm":[[0,0],[1,0],[1,1],[0,1]]}});
        let blocker = json!({"version":3,"solid":{"name":"Block","base":{"shape":"box","min_mm":[0,0,0],"max_mm":[1,1,1]},"operations":[]}});
        let branch = json!({"version":4,"assembly":{"name":"Nested","items":[{"id":"sheet","session":"profile"}]}});
        for (session, document) in [
            ("profile", profile),
            ("blocker", blocker),
            ("branch", branch),
        ] {
            let directory = storage::session_dir(&project, session).unwrap();
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("part.json"), document.to_string()).unwrap();
        }

        let input = serde_json::from_value(json!({"name":"Main","items":[
            {"id":"moving","session":"branch"},{"id":"blocker","session":"blocker","translation_mm":[5,0,0]}
        ]})).unwrap();
        let mut assembly = Assembly::new(input).unwrap();
        let slide = serde_json::from_value(json!({"id":"slide","item":"moving","kind":"prismatic",
            "origin_mm":[0,0,0],"axis":[2,0,0],"limits":[0,10],"step":0.5}))
        .unwrap();
        let block = serde_json::from_value(
            json!({"id":"move-block","item":"blocker","kind":"prismatic",
            "origin_mm":[0,0,0],"axis":[0,1,0],"limits":[0,3],"step":0.5}),
        )
        .unwrap();
        assembly.set_joint(slide).unwrap();
        assembly.set_joint(block).unwrap();
        assembly
            .set_pose(BTreeMap::from([("slide".into(), 2.0)]))
            .unwrap();
        let parameters = Parameters::default();
        let preview = assembly.preview(&project, &parameters);
        assert_eq!(preview["pose"]["slide"], 2.0);
        assert_eq!(preview["pose"]["move-block"], 0.0);
        assert_eq!(preview["joints"][0]["axis"], json!([1.0, 0.0, 0.0]));
        assert_eq!(preview["assembly_items"][0]["id"], "moving/sheet");
        assert_eq!(
            preview["assembly_items"][0]["transform"]["translation_mm"],
            json!([2.0, 0.0, 0.0])
        );

        let saved = assembly.inspect();
        let obstructed = assembly
            .check_motion(&project, &parameters, "slide", &BTreeMap::new())
            .unwrap();
        assert!((obstructed["max"].as_f64().unwrap() - 4.0).abs() < 0.001);
        let current = BTreeMap::from([("move-block".into(), 2.0)]);
        let clear = assembly
            .check_motion(&project, &parameters, "slide", &current)
            .unwrap();
        assert_eq!(clear["max"], 10.0);
        assert_eq!(assembly.inspect(), saved);

        let invalid = BTreeMap::from([("slide".into(), 1.0), ("no-joint".into(), 2.0)]);
        assert!(assembly.set_pose(invalid).is_err());
        assert_eq!(assembly.inspect(), saved);

        for session in ["profile", "blocker", "branch"] {
            let directory = storage::session_dir(&project, session).unwrap();
            fs::remove_file(directory.join("part.json")).unwrap();
            fs::remove_dir(directory).unwrap();
        }
        fs::remove_dir(project.join(".cad")).unwrap();
        fs::remove_dir(project).unwrap();
    }
}
