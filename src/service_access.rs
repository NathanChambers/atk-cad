use crate::assembly::{Assembly, Transform};
use crate::motion::{self, CollisionBody};
use crate::parameters::Parameters;
use crate::storage::valid_session_id;
use manifold_rust::{
    linalg::{Vec3, cross, dot, length},
    manifold::Manifold,
    types::{Error, OpType},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServiceAccessInput {
    moving: Vec<String>,
    obstacles: Vec<String>,
    translation_mm: [f64; 3],
    #[serde(default)]
    pose: BTreeMap<String, f64>,
    #[serde(default)]
    pose_cases: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(default)]
    initial_contacts: Vec<InitialContact>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InitialContact {
    id: String,
    moving: String,
    obstacle: String,
    region_mm: ContactRegion,
    max_volume_mm3: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContactRegion {
    min: [f64; 3],
    max: [f64; 3],
}

impl ServiceAccessInput {
    pub(crate) fn check(
        self,
        assembly: &Assembly,
        project: &Path,
        parameters: &Parameters,
    ) -> Result<Value, String> {
        let travel = vector(self.translation_mm);
        let distance = length(travel);
        if !distance.is_finite() || !(0.001..=100_000.0).contains(&distance) {
            return Err("Service translation length must be between 0.001 and 100000 mm".into());
        }

        if self.pose_cases.len() > 32 || self.pose_cases.keys().any(|name| !valid_session_id(name))
        {
            return Err("Service access accepts at most 32 pose cases with valid IDs".into());
        }

        let mut contact_ids = BTreeSet::new();
        let mut contact_pairs = BTreeSet::new();
        let mut contact_regions = Vec::new();
        for contact in &self.initial_contacts {
            let pair = (&contact.moving, &contact.obstacle);
            if !valid_session_id(&contact.id)
                || !contact_ids.insert(&contact.id)
                || !contact_pairs.insert(pair)
            {
                return Err(format!(
                    "Invalid or duplicate service contact '{}'",
                    contact.id
                ));
            }
            contact_regions.push(contact.region()?);
        }

        let explicit_pose = assembly.pose_with(&self.pose)?;
        let check = |pose| {
            self.check_pose(
                assembly,
                project,
                parameters,
                pose,
                travel,
                &contact_regions,
            )
        };
        if self.pose_cases.is_empty() {
            return check(explicit_pose);
        }

        let mut cases = BTreeMap::new();
        for (id, overrides) in &self.pose_cases {
            let mut pose = explicit_pose.clone();
            pose.extend(
                overrides
                    .iter()
                    .map(|(joint, &value)| (joint.clone(), value)),
            );
            let result = assembly
                .pose_with(&pose)
                .and_then(check)
                .map_err(|error| format!("Service pose case '{id}': {error}"))?;
            cases.insert(id, result);
        }
        let clear = cases.values().all(|case| case["clear"] == true);
        Ok(json!({"clear":clear,"method":"continuous_translation","cases":cases}))
    }

    fn check_pose(
        &self,
        assembly: &Assembly,
        project: &Path,
        parameters: &Parameters,
        pose: BTreeMap<String, f64>,
        travel: Vec3,
        contact_regions: &[Manifold],
    ) -> Result<Value, String> {
        let bodies = assembly.service_access_bodies(
            project,
            parameters,
            &pose,
            self.moving.clone(),
            self.obstacles.clone(),
        )?;
        let (mut start, obstacles_bodies): (Vec<_>, Vec<_>) = bodies
            .into_iter()
            .partition(|body| self.moving.iter().any(|path| body.belongs_to(path)));
        let moving_paths: BTreeSet<_> = start
            .iter()
            .map(|body| body.geometry().0.to_owned())
            .collect();
        let mut swept = Vec::with_capacity(start.len() + obstacles_bodies.len());
        for body in &start {
            let (placement, name, shape) = body.geometry();
            let envelope = sweep(shape, travel, length(travel)).map_err(|error| {
                format!("Service access moving placement '{placement}' ({name}): {error}")
            })?;
            swept.push(CollisionBody::solid(
                placement,
                name,
                &envelope,
                Transform::IDENTITY,
            )?);
        }

        let moving_count = start.len();
        start.extend(obstacles_bodies.iter().cloned());
        swept.extend(obstacles_bodies);
        let mut initial =
            motion::check_cross_clearance(&start, |path| moving_paths.contains(path))?;
        let mut path = motion::check_cross_clearance(&swept, |path| moving_paths.contains(path))?;
        let mut contacts = Vec::with_capacity(self.initial_contacts.len());
        for (contact, region) in self.initial_contacts.iter().zip(contact_regions) {
            let moving_index = unique_body_index(&start[..moving_count], &contact.moving)?;
            let obstacle_index =
                unique_body_index(&start[moving_count..], &contact.obstacle)? + moving_count;
            contacts.push(contact.apply(
                &start[moving_index],
                &swept[moving_index],
                &start[obstacle_index],
                region,
                &mut initial,
                &mut path,
            )?);
        }
        let clear = path["interference"] == false;
        let mut result = json!({
            "clear":clear,"method":"continuous_translation","pose":pose,"translation_mm":self.translation_mm,
            "moving":self.moving,"obstacles":self.obstacles,"initial":initial,"sweep":path,
        });
        if !contacts.is_empty() {
            result["initial_contacts"] = json!(contacts);
        }
        Ok(result)
    }
}

impl InitialContact {
    fn region(&self) -> Result<Manifold, String> {
        let coordinates = self.region_mm.min.into_iter().chain(self.region_mm.max);
        if !coordinates
            .into_iter()
            .all(|value| value.is_finite() && value.abs() <= 100_000.0)
        {
            return Err(format!(
                "Contact '{}' region must be within ±100000 mm",
                self.id
            ));
        }

        let size = vector(self.region_mm.max) - vector(self.region_mm.min);
        if size.x <= 0.0 || size.y <= 0.0 || size.z <= 0.0 {
            return Err(format!(
                "Contact '{}' requires strictly increasing region bounds",
                self.id
            ));
        }
        if !self.max_volume_mm3.is_finite() || self.max_volume_mm3 <= 0.0 {
            return Err(format!(
                "Contact '{}' requires a positive maximum volume",
                self.id
            ));
        }
        Ok(Manifold::cube(size, false).translate(vector(self.region_mm.min)))
    }

    fn apply(
        &self,
        start: &CollisionBody,
        swept: &CollisionBody,
        obstacle: &CollisionBody,
        region: &Manifold,
        initial: &mut Value,
        path: &mut Value,
    ) -> Result<Value, String> {
        let (initial_id, initial_name, initial_shape) = start.geometry();
        let (_, _, obstacle_shape) = obstacle.geometry();
        let overlap = initial_shape
            .intersection(obstacle_shape)
            .intersection(region);
        let volume = overlap.volume();
        if overlap.status() != Error::NoError {
            return Err(format!(
                "Could not evaluate contact '{}': {:?}",
                self.id,
                overlap.status()
            ));
        }

        let tolerance = initial["tolerance_mm3"].as_f64().unwrap_or_default();
        let status = if volume <= tolerance {
            "not_present"
        } else if volume > self.max_volume_mm3 {
            "exceeds_limit"
        } else {
            for (body, report) in [(start, initial), (swept, path)] {
                let residual = body.geometry().2.difference(&overlap);
                if residual.status() != Error::NoError {
                    return Err(format!(
                        "Could not isolate contact '{}': {:?}",
                        self.id,
                        residual.status()
                    ));
                }
                let mut replacement = Vec::new();
                if !residual.is_empty() {
                    let adjusted = CollisionBody::solid(
                        initial_id,
                        initial_name,
                        &residual,
                        Transform::IDENTITY,
                    )?;
                    let pair = motion::check_cross_clearance(
                        &[adjusted, obstacle.clone()],
                        |placement| placement == initial_id,
                    )?;
                    replacement.extend(pair["collisions"].as_array().unwrap().iter().cloned());
                }
                let collisions = report["collisions"].as_array_mut().unwrap();
                collisions.retain(|record| {
                    record["moving"] != self.moving || record["stationary"] != self.obstacle
                });
                collisions.extend(replacement);
                report["interference"] = json!(!collisions.is_empty());
            }
            "allowed"
        };
        Ok(json!({
            "id":self.id,"moving":self.moving,"obstacle":self.obstacle,
            "status":status,"initial_contact_volume_mm3":volume,"max_volume_mm3":self.max_volume_mm3,
            "region_mm":{"min":self.region_mm.min,"max":self.region_mm.max},
        }))
    }
}

fn unique_body_index(bodies: &[CollisionBody], path: &str) -> Result<usize, String> {
    let mut matches = bodies
        .iter()
        .enumerate()
        .filter(|(_, body)| body.geometry().0 == path);
    let Some((index, _)) = matches.next() else {
        return Err(format!(
            "Contact placement '{path}' must be a selected leaf in the specified scope"
        ));
    };
    if matches.next().is_some() {
        return Err(format!(
            "Contact placement '{path}' must identify a single body"
        ));
    }
    Ok(index)
}

fn sweep(shape: &Manifold, travel: Vec3, distance: f64) -> Result<Manifold, String> {
    let mesh = shape.get_mesh_gl64(-1);
    let mut pieces = vec![shape.clone()];
    for triangle in 0..mesh.num_tri() {
        let [a, b, c] = mesh
            .get_tri_verts(triangle)
            .map(|index| vector(mesh.get_vert_pos(index as usize)));
        let normal = cross(b - a, c - a);
        // A swept point outside the start solid exits a forward-facing triangle
        // when traced backwards along the translation.
        if dot(normal, travel) <= length(normal) * distance * 1e-12 {
            continue;
        }
        let prism = Manifold::hull(&[a, b, c, a + travel, b + travel, c + travel]);
        if prism.status() != Error::NoError || prism.is_empty() {
            return Err(format!(
                "Could not sweep a forward-facing triangle ({:?})",
                prism.status()
            ));
        }
        pieces.push(prism);
    }
    if pieces.len() == 1 {
        return Err("Moving solid has no sweepable forward-facing triangles".into());
    }

    let envelope = Manifold::batch_boolean(&pieces, OpType::Add);
    if envelope.status() != Error::NoError {
        return Err(format!(
            "Could not build swept envelope ({:?})",
            envelope.status()
        ));
    }
    Ok(envelope)
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}
