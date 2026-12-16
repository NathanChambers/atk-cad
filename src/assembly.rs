use crate::datum::ResolvedDatum;
use crate::model::{micrometres, round_mm_to_model_grid, valid_name};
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

pub(crate) fn validate_parameterized_assemblies(
    project: &Path,
    parameters: &Parameters,
) -> Result<(), String> {
    for session in storage::list_sessions(project) {
        let path = storage::session_dir(project, &session)?.join("part.json");
        let Some(assembly) = storage::load_saved_assembly(&path)? else {
            continue;
        };
        for item in assembly
            .input
            .items
            .iter()
            .filter(|item| item.has_bindings())
        {
            let validate = || {
                item.transform(parameters)?;
                if !item.parameter_overrides.is_empty() || !item.datum_parameters.is_empty() {
                    item.source(project, parameters)?;
                }
                Ok::<(), String>(())
            };
            validate().map_err(|error| {
                format!(
                    "Parameter update would invalidate placement '{}' in '{session}': {error}",
                    item.id
                )
            })?;
        }
    }
    Ok(())
}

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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    parameter_overrides: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    datum_axis: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    datum_parameters: BTreeMap<String, String>,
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

type BomSourceKey = (String, Vec<(String, u64)>);

struct BomTraversal<'a> {
    project: &'a Path,
    parameters: &'a Parameters,
    selections: &'a [String],
    matched: BTreeSet<String>,
    references: ReferenceTraversal,
    rows: BTreeMap<BomSourceKey, BomRow>,
}

#[derive(Serialize)]
struct BomRow {
    session: String,
    name: String,
    parameter_overrides: BTreeMap<String, f64>,
    details: Value,
    quantity: usize,
    instances: Vec<BomInstance>,
}

#[derive(Serialize)]
struct BomInstance {
    placement: String,
    label: String,
}

struct CollisionTraversal<'a> {
    project: &'a Path,
    parameters: &'a Parameters,
    references: ReferenceTraversal,
    bodies: Vec<CollisionBody>,
    selection: Option<ClearanceSelection<'a>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClearanceScopes {
    left: Vec<String>,
    right: Vec<String>,
}

struct ClearanceSelection<'a> {
    scopes: &'a ClearanceScopes,
    matched: BTreeSet<String>,
}

fn path_contains(branch: &str, path: &str) -> bool {
    branch == path
        || path
            .strip_prefix(branch)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

impl ClearanceScopes {
    fn paths(&self) -> impl Iterator<Item = &String> {
        self.left.iter().chain(&self.right)
    }

    fn includes_left(&self, path: &str) -> bool {
        self.left.iter().any(|branch| path_contains(branch, path))
    }

    fn includes_right(&self, path: &str) -> bool {
        self.right.iter().any(|branch| path_contains(branch, path))
    }
}

#[derive(Clone, Serialize)]
struct ItemSummary {
    id: String,
    label: String,
    session: String,
    origin_mm: [f64; 3],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    parameter_dependencies: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    parameter_overrides: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    datum_axis: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    datum_parameters: BTreeMap<String, String>,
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

#[derive(Clone)]
struct LeafGeometry {
    mesh: Mesh,
    parameter_geometry: Vec<ParameterGeometry>,
}

type PreviewSourceKey = (String, Vec<(String, u64)>);

struct PreviewSource {
    name: String,
    geometry: LeafGeometry,
    dependencies: Vec<String>,
}

struct PreviewTraversal {
    references: ReferenceTraversal,
    leaves: Vec<PreviewLeaf>,
    sources: BTreeMap<PreviewSourceKey, PreviewSource>,
    datum_contexts: BTreeMap<String, Transform>,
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
    pub(crate) fn bill_of_materials(
        &self,
        project: &Path,
        placements: &[String],
    ) -> Result<Value, String> {
        let parameters = Parameters::load(project)?;
        let mut traversal = BomTraversal {
            project,
            parameters: &parameters,
            selections: placements,
            matched: BTreeSet::new(),
            references: ReferenceTraversal::new(),
            rows: BTreeMap::new(),
        };
        self.collect_bom("", &mut traversal)?;
        if let Some(path) = placements
            .iter()
            .find(|path| !traversal.matched.contains(*path))
        {
            return Err(format!("Unknown bill of materials placement '{path}'"));
        }

        let rows = traversal.rows.into_values().collect::<Vec<_>>();
        Ok(json!({"assembly":self.name,"placements":placements,"rows":rows}))
    }

    fn collect_bom(&self, prefix: &str, traversal: &mut BomTraversal<'_>) -> Result<(), String> {
        for item in &self.items {
            let path = item.qualified_id(prefix);
            let included = traversal.selections.is_empty()
                || traversal
                    .selections
                    .iter()
                    .any(|selected| path_contains(selected, &path));
            let contains_selection = traversal
                .selections
                .iter()
                .any(|selected| path_contains(&path, selected));
            if !included && !contains_selection {
                continue;
            }
            if traversal.selections.contains(&path) {
                traversal.matched.insert(path.clone());
            }

            let key = traversal.references.enter(&item.session)?;
            let directory = storage::session_dir(traversal.project, &item.session)?;
            let document = storage::load_asset_document_from(&directory)
                .map_err(|error| format!("Placement '{path}': {error}"))?;
            if let Some(assembly) = document.assembly {
                assembly.collect_bom(&path, traversal)?;
            } else if included {
                let overrides = item.resolved_overrides(traversal.parameters)?;
                let variant = overrides
                    .iter()
                    .map(|(name, value)| (name.clone(), value.to_bits()))
                    .collect();
                let key = (item.session.clone(), variant);
                let row = match traversal.rows.entry(key) {
                    std::collections::btree_map::Entry::Occupied(row) => row.into_mut(),
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        let details = crate::part_spec::load_document(&directory)?
                            .map(|spec| spec.bom_details())
                            .unwrap_or_else(|| json!({"procurement":"unspecified"}));
                        slot.insert(BomRow {
                            session: item.session.clone(),
                            name: document.name.clone(),
                            parameter_overrides: overrides,
                            details,
                            quantity: 0,
                            instances: Vec::new(),
                        })
                    }
                };
                let label = item.label.as_deref().unwrap_or(&document.name);
                row.instances.push(BomInstance {
                    placement: path,
                    label: label.to_owned(),
                });
                row.quantity = row.instances.len();
            }
            traversal.references.active.remove(&key);
        }
        Ok(())
    }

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
    pub(crate) fn mounting_target(
        &self,
        id: &str,
        parameters: &Parameters,
    ) -> Result<(&str, Transform), String> {
        let item = self
            .input
            .items
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("No direct target assembly item '{id}'"))?;
        Ok((
            &item.session,
            self.posed_item_transform(item, &self.input.pose, parameters)?,
        ))
    }

    pub(crate) fn append_mount(
        self,
        id: String,
        session: String,
        label: Option<String>,
        rotation_deg: [f64; 3],
        translation_mm: [f64; 3],
    ) -> Result<Self, String> {
        let mut input = self.input;
        input.items.push(Item {
            id,
            session,
            label,
            translation_mm,
            rotation_deg,
            parameter_overrides: BTreeMap::new(),
            datum_axis: None,
            datum_parameters: BTreeMap::new(),
        });
        Self::new(input)
    }

    pub(crate) fn tube_cut_list(
        &self,
        project: &Path,
        parameters: &Parameters,
    ) -> Result<Vec<Value>, String> {
        let mut pieces = Vec::new();
        let mut references = ReferenceTraversal::new();
        self.collect_tube_pieces(project, parameters, "", &mut references, &mut pieces)?;
        Ok(pieces)
    }

    fn collect_tube_pieces(
        &self,
        project: &Path,
        parameters: &Parameters,
        prefix: &str,
        references: &mut ReferenceTraversal,
        pieces: &mut Vec<Value>,
    ) -> Result<(), String> {
        for item in &self.input.items {
            let path = item.qualified_id(prefix);
            let key = references.enter(&item.session)?;
            match item
                .source(project, parameters)
                .map_err(|error| format!("Placement '{path}': {error}"))?
            {
                Model::Assembly(assembly) => {
                    assembly.collect_tube_pieces(project, parameters, &path, references, pieces)?
                }
                Model::Solid(solid) => {
                    if let Some(mut entry) = solid.tube_cut_entry()? {
                        entry["placement"] = json!(path);
                        entry["session"] = json!(item.session);
                        pieces.push(entry);
                    }
                }
                Model::Part(_) => {}
            }
            references.active.remove(&key);
        }
        Ok(())
    }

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
            let datum_ids = item.datum_axis.iter().chain(item.datum_parameters.values());
            for id in datum_ids {
                if !storage::valid_session_id(id) {
                    return Err(format!(
                        "Placement '{}': invalid datum axis ID '{id}'",
                        item.id
                    ));
                }
            }
            for name in item.datum_parameters.keys() {
                if item.parameter_overrides.contains_key(name) {
                    return Err(format!(
                        "Placement '{}': parameter '{name}' has both a numeric override and a datum binding",
                        item.id
                    ));
                }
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

    pub(crate) fn surroundings(
        &self,
        project: &Path,
        parameters: &Parameters,
        placement: &str,
        radius: f64,
        mut within: Vec<String>,
        pose: &BTreeMap<String, f64>,
    ) -> Result<Value, String> {
        if !radius.is_finite() || radius < 0.0 {
            return Err("Expected nonnegative finite radius_mm".into());
        }
        let pose = self.pose_with(pose)?;
        let (_, frame) = self.posed_placement(project, parameters, placement, &pose)?;
        let prepared = if within.is_empty() {
            self.prepare_collision(project, parameters)?
        } else {
            within.push(placement.to_owned());
            let scopes = ClearanceScopes { left: within, right: Vec::new() };
            self.prepare_scoped_bodies(project, parameters, &scopes, "neighbourhood")?
        };
        let bodies = prepared.placed_bodies(self, &pose)?;
        motion::surroundings(&bodies, placement, radius, frame)
    }

    pub(crate) fn check_scoped_clearance(
        &self,
        project: &Path,
        parameters: &Parameters,
        pose: &BTreeMap<String, f64>,
        scopes: &ClearanceScopes,
    ) -> Result<Value, String> {
        if scopes.left.is_empty() || scopes.right.is_empty() {
            return Err("Clearance scopes require nonempty left and right placement paths".into());
        }
        let pose = self.pose_with(pose)?;
        let prepared =
            self.prepare_scoped_bodies(project, parameters, scopes, "clearance scope")?;
        let bodies = prepared.placed_bodies(self, &pose)?;
        motion::check_cross_clearance(&bodies, |path| scopes.includes_left(path))
    }

    pub(crate) fn section_bodies(
        &self,
        project: &Path,
        parameters: &Parameters,
        placements: Vec<String>,
        pose: &BTreeMap<String, f64>,
    ) -> Result<Vec<CollisionBody>, String> {
        if placements.is_empty() {
            return Err("Assembly section requires at least one placement path".into());
        }

        let pose = self.pose_with(pose)?;
        let scopes = ClearanceScopes {
            left: placements,
            right: Vec::new(),
        };
        let prepared = self.prepare_scoped_bodies(project, parameters, &scopes, "section")?;
        prepared.placed_bodies(self, &pose)
    }

    pub(crate) fn service_access_bodies(
        &self,
        project: &Path,
        parameters: &Parameters,
        pose: &BTreeMap<String, f64>,
        moving: Vec<String>,
        obstacles: Vec<String>,
    ) -> Result<Vec<CollisionBody>, String> {
        if moving.is_empty() || obstacles.is_empty() {
            return Err("Service access requires moving and obstacle placement paths".into());
        }

        let scopes = ClearanceScopes {
            left: moving,
            right: obstacles,
        };
        let prepared =
            self.prepare_scoped_bodies(project, parameters, &scopes, "service access")?;
        prepared.placed_bodies(self, pose)
    }

    fn prepare_scoped_bodies(
        &self,
        project: &Path,
        parameters: &Parameters,
        scopes: &ClearanceScopes,
        selection_name: &str,
    ) -> Result<PreparedCollision, String> {
        let mut traversal = CollisionTraversal {
            project,
            parameters,
            references: ReferenceTraversal::new(),
            bodies: Vec::new(),
            selection: Some(ClearanceSelection {
                scopes,
                matched: BTreeSet::new(),
            }),
        };
        self.collect_collision_bodies(&BTreeMap::new(), "", Transform::IDENTITY, &mut traversal)?;
        let selection = traversal.selection.unwrap();
        if let Some(path) = scopes
            .paths()
            .find(|path| !selection.matched.contains(*path))
        {
            return Err(format!("Unknown {selection_name} placement path '{path}'"));
        }

        Ok(PreparedCollision {
            bodies: traversal.bodies,
        })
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
            selection: None,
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
            if let Some(selection) = &mut traversal.selection {
                let scopes = selection.scopes;
                if !scopes
                    .paths()
                    .any(|path| path_contains(path, &id) || path_contains(&id, path))
                {
                    continue;
                }
                if scopes.paths().any(|path| *path == id) {
                    selection.matched.insert(id.clone());
                }
            }
            let transform =
                parent.compose(self.posed_item_transform(item, pose, traversal.parameters)?);
            let key = traversal.references.enter(&item.session)?;
            let source = item.source(traversal.project, traversal.parameters)?;
            if let Some(selection) = &traversal.selection
                && !matches!(source, Model::Assembly(_))
            {
                let scopes = selection.scopes;
                let left = scopes.includes_left(&id);
                let right = scopes.includes_right(&id);
                if left && right {
                    return Err(format!("Clearance scopes overlap at placement '{id}'"));
                }
                if !left && !right {
                    traversal.references.active.remove(&key);
                    continue;
                }
            }
            match source {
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

    fn posed_item_transform(
        &self,
        item: &Item,
        pose: &BTreeMap<String, f64>,
        parameters: &Parameters,
    ) -> Result<Transform, String> {
        let baseline = item.transform(parameters)?;
        let Some(joint) = self.input.joints.iter().find(|joint| joint.item == item.id) else {
            return Ok(baseline);
        };
        let position = pose.get(&joint.id).copied().unwrap_or_default();
        Ok(joint.transform(position).compose(baseline))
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
            item.transform(parameters)?;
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

    pub(crate) fn placement_source(
        &self,
        project: &Path,
        parameters: &Parameters,
        placement: &str,
    ) -> Result<Model, String> {
        let mut traversal = ReferenceTraversal::new();
        let mut path = placement.split('/');
        self.resolve_placement(
            project,
            parameters,
            &mut path,
            &mut traversal,
            None,
            Transform::IDENTITY,
        )
        .map(|(source, _)| source)
    }

    pub(crate) fn posed_placement(
        &self,
        project: &Path,
        parameters: &Parameters,
        placement: &str,
        pose: &BTreeMap<String, f64>,
    ) -> Result<(Model, Transform), String> {
        let mut traversal = ReferenceTraversal::new();
        let mut path = placement.split('/');
        self.resolve_placement(
            project,
            parameters,
            &mut path,
            &mut traversal,
            Some(pose),
            Transform::IDENTITY,
        )
    }

    fn resolve_placement(
        &self,
        project: &Path,
        parameters: &Parameters,
        path: &mut std::str::Split<'_, char>,
        traversal: &mut ReferenceTraversal,
        pose: Option<&BTreeMap<String, f64>>,
        parent: Transform,
    ) -> Result<(Model, Transform), String> {
        let id = path.next().ok_or("Missing placement ID")?;
        let item = self
            .input
            .items
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("Unknown placement '{id}'"))?;
        traversal.enter(&item.session)?;
        let source = item.source(project, parameters)?;
        let transform = match pose {
            Some(pose) => parent.compose(self.posed_item_transform(item, pose, parameters)?),
            None => parent,
        };
        match source {
            Model::Assembly(assembly) => {
                let nested_pose = pose.map(|_| &assembly.input.pose);
                assembly.resolve_placement(
                    project,
                    parameters,
                    path,
                    traversal,
                    nested_pose,
                    transform,
                )
            }
            _ if path.next().is_some() => Err(format!("Placement '{id}' has no children")),
            _ => Ok((source, transform)),
        }
    }

    pub(crate) fn preview(&self, project: &Path, parameters: &Parameters) -> Value {
        let (preview, tree) = self.resolve_preview(project, parameters);
        let items = preview.leaves;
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
        if !preview.datum_contexts.is_empty() {
            result["datum_contexts"] = json!(preview.datum_contexts);
        }
        if !self.input.joints.is_empty() {
            result["joints"] = json!(self.input.joints);
            result["pose"] = json!(self.pose_values());
        }

        result
    }

    pub(crate) fn preview_meshes(&self, project: &Path, parameters: &Parameters) -> Vec<Mesh> {
        let (preview, _) = self.resolve_preview(project, parameters);
        preview.leaves.into_iter().filter_map(|item| item.mesh).collect()
    }

    pub(crate) fn render_meshes(
        &self,
        project: &Path,
        parameters: &Parameters,
        placements: &[String],
    ) -> Result<Vec<(Mesh, bool)>, String> {
        let (preview, _) = self.resolve_preview(project, parameters);
        let items = preview.leaves;
        for path in placements {
            if !items.iter().any(|item| path_contains(path, &item.item.id)) {
                return Err(format!(
                    "Render placement '{path}' has no matching components"
                ));
            }
        }

        let mut meshes = Vec::new();
        for item in items {
            let visible = placements.is_empty()
                || placements
                    .iter()
                    .any(|path| path_contains(path, &item.item.id));
            if let Some(mesh) = item.mesh {
                meshes.push((mesh, visible));
            } else if visible {
                let reason = item.item.error.as_deref().unwrap_or("No geometry");
                return Err(format!(
                    "Cannot render placement '{}': {reason}",
                    item.item.id
                ));
            }
        }

        Ok(meshes)
    }

    fn resolve_preview(
        &self,
        project: &Path,
        parameters: &Parameters,
    ) -> (PreviewTraversal, Vec<PreviewNode>) {
        let mut traversal = PreviewTraversal {
            references: ReferenceTraversal::new(),
            leaves: Vec::new(),
            sources: BTreeMap::new(),
            datum_contexts: BTreeMap::new(),
        };
        let tree = self.resolve_items(project, parameters, "", Transform::IDENTITY, &mut traversal);
        (traversal, tree)
    }

    fn resolve_items(
        &self,
        project: &Path,
        parameters: &Parameters,
        prefix: &str,
        parent: Transform,
        traversal: &mut PreviewTraversal,
    ) -> Vec<PreviewNode> {
        let mut nodes = Vec::with_capacity(self.input.items.len());
        for item in &self.input.items {
            let id = item.qualified_id(prefix);
            if item.datum_axis.is_some() {
                traversal.datum_contexts.insert(id.clone(), parent);
            }
            let placement = (|| {
                let transform = self.posed_item_transform(item, &self.input.pose, parameters)?;
                let overrides = item.resolved_overrides(parameters)?;
                Ok::<_, String>((parent.compose(transform), overrides))
            })();
            let (transform, overrides) = match placement {
                Ok(placement) => placement,
                Err(error) => {
                    nodes.push(item.leaf(
                        id,
                        &item.session,
                        parent,
                        &item.parameter_overrides,
                        Err(error),
                        &[],
                        &mut traversal.leaves,
                    ));
                    continue;
                }
            };
            let node = match traversal.references.enter(&item.session) {
                Ok(key) => {
                    let source_key = (
                        item.session.clone(),
                        overrides
                            .iter()
                            .map(|(name, value)| (name.clone(), value.to_bits()))
                            .collect(),
                    );
                    if let Some(source) = traversal.sources.get(&source_key) {
                        nodes.push(item.leaf(
                            id,
                            &source.name,
                            transform,
                            &overrides,
                            Ok(source.geometry.clone()),
                            &source.dependencies,
                            &mut traversal.leaves,
                        ));
                        traversal.references.active.remove(&key);
                        continue;
                    }

                    let node = match item.source_with_overrides(project, parameters, &overrides) {
                        Ok(Model::Assembly(assembly)) => {
                            let summary = item.summary(
                                id.clone(),
                                &assembly.input.name,
                                transform.translation,
                                None,
                                &[],
                            );
                            let children = assembly
                                .resolve_items(project, parameters, &id, transform, traversal);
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
                            if let Ok(geometry) = &preview {
                                traversal.sources.insert(
                                    source_key,
                                    PreviewSource {
                                        name: part.name().to_owned(),
                                        geometry: geometry.clone(),
                                        dependencies: Vec::new(),
                                    },
                                );
                            }
                            item.leaf(
                                id,
                                part.name(),
                                transform,
                                &overrides,
                                preview,
                                &[],
                                &mut traversal.leaves,
                            )
                        }
                        Ok(Model::Solid(solid)) => {
                            let mesh = solid.mesh().preview();
                            let parameter_geometry = solid.parameter_geometry(&mesh);
                            let preview = LeafGeometry {
                                mesh,
                                parameter_geometry,
                            };
                            traversal.sources.insert(
                                source_key,
                                PreviewSource {
                                    name: solid.input.name.clone(),
                                    geometry: preview.clone(),
                                    dependencies: solid.parameter_dependencies().to_vec(),
                                },
                            );
                            item.leaf(
                                id,
                                &solid.input.name,
                                transform,
                                &overrides,
                                Ok(preview),
                                solid.parameter_dependencies(),
                                &mut traversal.leaves,
                            )
                        }
                        Err(error) => item.leaf(
                            id,
                            &item.session,
                            transform,
                            &overrides,
                            Err(error),
                            &[],
                            &mut traversal.leaves,
                        ),
                    };
                    traversal.references.active.remove(&key);
                    node
                }
                Err(error) => item.leaf(
                    id,
                    &item.session,
                    transform,
                    &overrides,
                    Err(error),
                    &[],
                    &mut traversal.leaves,
                ),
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
        let overrides = self.resolved_overrides(parameters)?;
        self.source_with_overrides(project, parameters, &overrides)
    }

    fn source_with_overrides(
        &self,
        project: &Path,
        parameters: &Parameters,
        overrides: &BTreeMap<String, f64>,
    ) -> Result<Model, String> {
        let path = storage::session_dir(project, &self.session)?.join("part.json");
        storage::load_instance(&path, parameters, overrides)
            .map_err(|error| format!("Source '{}': {error}", self.session))
    }

    fn has_bindings(&self) -> bool {
        self.datum_axis.is_some()
            || !self.datum_parameters.is_empty()
            || !self.parameter_overrides.is_empty()
    }

    fn resolved_axis(&self, parameters: &Parameters, id: &str) -> Result<(Transform, f64), String> {
        match parameters.datums().get(id) {
            Some(ResolvedDatum::Axis {
                origin_mm,
                basis,
                length_mm,
            }) => {
                let frame = Transform {
                    axes: *basis,
                    translation: *origin_mm,
                };
                Ok((frame, *length_mm))
            }
            Some(ResolvedDatum::Point { .. }) => Err(format!(
                "Placement '{}': datum '{id}' must be an axis",
                self.id
            )),
            None => Err(format!(
                "Placement '{}': unknown datum axis '{id}'",
                self.id
            )),
        }
    }

    fn resolved_overrides(&self, parameters: &Parameters) -> Result<BTreeMap<String, f64>, String> {
        let mut overrides = self.parameter_overrides.clone();
        for (name, id) in &self.datum_parameters {
            let (_, length_mm) = self.resolved_axis(parameters, id)?;
            let value = round_mm_to_model_grid(length_mm).map_err(|error| {
                format!(
                    "Placement '{}': datum '{id}' for parameter '{name}': {error}",
                    self.id
                )
            })?;
            overrides.insert(name.clone(), value);
        }
        Ok(overrides)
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
            parameter_overrides: self.parameter_overrides.clone(),
            datum_axis: self.datum_axis.clone(),
            datum_parameters: self.datum_parameters.clone(),
        }
    }

    fn leaf(
        &self,
        id: String,
        name: &str,
        transform: Transform,
        overrides: &BTreeMap<String, f64>,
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

        let mut item = self.summary(
            id,
            name,
            transform.translation,
            error,
            parameter_dependencies,
        );
        item.parameter_overrides = overrides.clone();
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

    fn transform(&self, parameters: &Parameters) -> Result<Transform, String> {
        let offset = Transform::from_euler(self.rotation_deg, self.translation_mm);
        let Some(id) = &self.datum_axis else {
            return Ok(offset);
        };
        let (frame, _) = self.resolved_axis(parameters, id)?;
        Ok(frame.compose(offset))
    }
}

impl Transform {
    pub(crate) fn from_euler(rotation_deg: [f64; 3], translation: [f64; 3]) -> Self {
        let [(sx, cx), (sy, cy), (sz, cz)] = rotation_deg.map(|angle| {
            let (sin, cos) = angle.rem_euclid(360.0).to_radians().sin_cos();
            ((sin * 1e15).round() / 1e15, (cos * 1e15).round() / 1e15)
        });
        let axes = Transform::IDENTITY.axes.map(|[x, y, z]| {
            let [y, z] = [cx * y - sx * z, sx * y + cx * z];
            let [x, z] = [cy * x + sy * z, -sy * x + cy * z];
            [cz * x - sz * y, sz * x + cz * y, z]
        });

        Self { axes, translation }
    }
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
    fn tube_placements_use_independent_lengths_in_preview_and_clearance() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project =
            std::env::temp_dir().join(format!("atk-cad-instances-{}-{stamp}", std::process::id()));
        let tube = json!({"version":5,"solid":{"name":"Tube",
            "base":{"shape":"cylinder","start_mm":[0,0,0],
                "end_mm":[{"param":"tube_end_mm"},0,0],"diameter_mm":10},
            "operations":[{"op":"subtract","tool":{"shape":"cylinder",
                "start_mm":[-1,0,0],"end_mm":[{"expr":["+",{"param":"tube_end_mm"},1]},0,0],
                "diameter_mm":8}}]}});
        let block = json!({"version":3,"solid":{"name":"Block","base":{"shape":"box",
            "min_mm":[25,-0.1,4.2],"max_mm":[26,16,4.4]},"operations":[]}});
        for (session, document) in [("tube", tube), ("block", block)] {
            let directory = storage::session_dir(&project, session).unwrap();
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("part.json"), document.to_string()).unwrap();
        }
        let parameters = Parameters::new(json!({"tube_length_mm":20,
            "tube_end_mm":{"expr":["+",{"param":"tube_length_mm"},1]}}))
        .unwrap();
        let input = serde_json::from_value(json!({"name":"Placement sizes","items":[
            {"id":"short","session":"tube"},
            {"id":"long","session":"tube","translation_mm":[0,12,0],
                "parameter_overrides":{"tube_length_mm":30}},
            {"id":"block","session":"block"}
        ]}))
        .unwrap();
        let assembly = Assembly::new(input).unwrap();
        let preview = assembly.preview(&project, &parameters);
        let max_x = |index: usize| {
            preview["assembly_items"][index]["mesh"]["vertices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|point| point[0].as_f64().unwrap())
                .fold(f64::NEG_INFINITY, f64::max)
        };
        assert_eq!(max_x(0), 21.0);
        assert_eq!(max_x(1), 31.0);
        assert_eq!(
            preview["assembly_items"][1]["parameter_overrides"]["tube_length_mm"],
            30.0
        );
        let Model::Solid(instance) = assembly
            .placement_source(&project, &parameters, "long")
            .unwrap()
        else {
            panic!("Expected an instance solid");
        };
        assert_eq!(instance.bounds_mm()[1][0], 31.0);
        assert!(
            assembly
                .placement_source(&project, &parameters, "long/missing")
                .is_err()
        );
        assert_eq!(parameters.lookup("tube_end_mm").unwrap(), 21.0);
        let clearance = assembly
            .check_assembly_clearance(&project, &parameters, &BTreeMap::new())
            .unwrap();
        let collisions = clearance["collisions"].as_array().unwrap();
        assert_eq!(collisions.len(), 1);
        assert_eq!(collisions[0]["moving"], "long");
        assert_eq!(collisions[0]["stationary"], "block");
        let scopes =
            serde_json::from_value(json!({"left":["block"],"right":["long","long"]})).unwrap();
        assert_eq!(
            assembly
                .check_scoped_clearance(&project, &parameters, &BTreeMap::new(), &scopes)
                .unwrap(),
            clearance
        );
        assert!(
            assembly.input.items[2]
                .source(&project, &parameters)
                .is_ok()
        );
        fs::remove_dir_all(&project).unwrap();
    }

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
        let pose = BTreeMap::from([("slide".into(), 5.0)]);
        let scopes =
            serde_json::from_value(json!({"left":["moving","moving/sheet"],"right":["blocker"]}))
                .unwrap();
        let expected = assembly
            .check_assembly_clearance(&project, &parameters, &pose)
            .unwrap();
        assert_eq!(expected["interference"], true);
        assert_eq!(
            assembly
                .check_scoped_clearance(&project, &parameters, &pose, &scopes)
                .unwrap(),
            expected
        );
        for (left, right, message) in [
            (
                "moving",
                "moving/sheet",
                "overlap at placement 'moving/sheet'",
            ),
            (
                "moving/missing",
                "blocker",
                "Unknown clearance scope placement path 'moving/missing'",
            ),
            (
                "moving/sheet/missing",
                "blocker",
                "Unknown clearance scope placement path 'moving/sheet/missing'",
            ),
        ] {
            let scopes = serde_json::from_value(json!({"left":[left],"right":[right]})).unwrap();
            assert!(
                assembly
                    .check_scoped_clearance(&project, &parameters, &pose, &scopes)
                    .unwrap_err()
                    .contains(message)
            );
        }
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
