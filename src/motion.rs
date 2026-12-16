use crate::assembly::Transform;
use crate::model::{Part, micrometres, mm};
use crate::storage;
use manifold_rust::{
    linalg::{Mat3x4, Vec2, Vec3, cross, dot},
    manifold::Manifold,
    types::{Box as Bounds, Error, Polygons},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

const MAX_SWEEP_STEPS: f64 = 4096.0;
const CONTACT_REFINEMENTS: i32 = 12;
const MIN_INTERFERENCE_MM3: f64 = 1e-7;
const INITIAL_SERIAL_SAMPLES: usize = 8;
const PARALLEL_PROBE_COUNT: usize = 64;
const MAX_SWEEP_WORKERS: usize = 4;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JointKind {
    Revolute,
    Prismatic,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JointInput {
    pub(crate) id: String,
    pub(crate) item: String,
    pub(crate) kind: JointKind,
    pub(crate) origin_mm: [f64; 3],
    pub(crate) axis: [f64; 3],
    pub(crate) limits: [f64; 2],
    pub(crate) step: f64,
}

#[derive(Clone)]
pub(crate) struct CollisionBody {
    item: String,
    name: String,
    shape: Arc<Manifold>,
    bounds: Bounds,
}

#[derive(Serialize)]
struct Interference<'a> {
    moving: &'a str,
    stationary: &'a str,
    moving_body: &'a str,
    stationary_body: &'a str,
    volume_mm3: f64,
    bounds_mm: IntersectionBounds,
}

#[derive(Serialize)]
struct IntersectionBounds {
    min: [f64; 3],
    max: [f64; 3],
}

#[derive(Serialize)]
struct Contact<'a> {
    position: f64,
    pairs: Vec<Interference<'a>>,
}

impl JointInput {
    pub(crate) fn validate(&mut self) -> Result<(), String> {
        if !storage::valid_session_id(&self.id) {
            return Err(format!("Invalid joint ID '{}'", self.id));
        }

        let [lower, upper] = self.limits;
        let span = upper - lower;
        if !span.is_finite() || span <= 0.0 || lower > 0.0 || upper < 0.0 {
            return Err(format!(
                "Joint '{}' limits must increase and include neutral 0",
                self.id
            ));
        }
        if matches!(self.kind, JointKind::Prismatic) && (lower < -100_000.0 || upper > 100_000.0) {
            return Err(format!(
                "Joint '{}' travel must stay within ±100000 mm",
                self.id
            ));
        }

        if !self.step.is_finite() || self.step <= 0.0 || span / self.step > MAX_SWEEP_STEPS {
            return Err(format!(
                "Joint '{}' requires a positive step with at most {MAX_SWEEP_STEPS} sweep steps",
                self.id
            ));
        }

        for coordinate in self.origin_mm {
            micrometres(coordinate)?;
        }
        let [x, y, z] = self.axis;
        let length = x.hypot(y).hypot(z);
        if !length.is_finite() || length == 0.0 {
            return Err(format!(
                "Joint '{}' requires a finite nonzero axis",
                self.id
            ));
        }
        self.axis = self.axis.map(|value| value / length);
        Ok(())
    }

    pub(crate) fn validate_position(&self, position: f64) -> Result<(), String> {
        let [lower, upper] = self.limits;
        if !position.is_finite() || position < lower || position > upper {
            return Err(format!(
                "Joint '{}' position must be within {lower}..{upper}",
                self.id
            ));
        }
        Ok(())
    }

    pub(crate) fn transform(&self, position: f64) -> Transform {
        if position == 0.0 {
            return Transform::IDENTITY;
        }

        if matches!(self.kind, JointKind::Prismatic) {
            let translation = self.axis.map(|axis| axis * position);
            return Transform {
                axes: Transform::IDENTITY.axes,
                translation,
            };
        }

        let axis = vector(self.axis);
        let angle = position.rem_euclid(360.0).to_radians();
        let (sin, cos) = angle.sin_cos();
        let axes = Transform::IDENTITY.axes.map(|direction| {
            let vector = vector(direction);
            let rotated =
                vector * cos + cross(axis, vector) * sin + axis * (dot(axis, vector) * (1.0 - cos));
            array(rotated)
        });
        let mut transform = Transform {
            axes,
            translation: [0.0; 3],
        };
        let rotated_origin = transform.rotate(self.origin_mm);
        transform.translation =
            std::array::from_fn(|axis| self.origin_mm[axis] - rotated_origin[axis]);
        transform
    }
}

impl CollisionBody {
    pub(crate) fn geometry(&self) -> (&str, &str, &Manifold) {
        (&self.item, &self.name, &self.shape)
    }

    pub(crate) fn section(&self, transform: &Mat3x4) -> Result<(&str, &str, Polygons), String> {
        let local = self.shape.transform(transform);
        let status = local.status();
        if status != Error::NoError {
            return Err(format!(
                "Could not section '{}' ({}): {status:?}",
                self.item, self.name
            ));
        }

        Ok((&self.item, &self.name, local.slice(0.0).to_polygons()))
    }

    pub(crate) fn solid(
        item: &str,
        name: &str,
        shape: &Manifold,
        transform: Transform,
    ) -> Result<Self, String> {
        let shape = shape.transform(&matrix(transform));
        let bounds = shape.bounding_box();
        if shape.status() != Error::NoError || !bounds.is_finite() {
            return Err(format!("Could not place collision body '{item}' ({name})"));
        }

        Ok(Self {
            item: item.into(),
            name: name.into(),
            shape: Arc::new(shape),
            bounds,
        })
    }

    pub(crate) fn part(item: &str, part: &Part, transform: Transform) -> Result<Vec<Self>, String> {
        let mut posed = Vec::new();
        for body in part.solids() {
            let rings: Polygons = body
                .profile_loops
                .iter()
                .map(|ring| ring.iter().map(|&[x, y]| Vec2::new(mm(x), mm(y))).collect())
                .collect();
            let [lower, upper] = body.z;
            let shape = Manifold::extrude(&rings, mm(upper - lower), 0, 0.0, Vec2::new(1.0, 1.0))
                .translate(Vec3::new(0.0, 0.0, mm(lower)));
            if shape.status() != Error::NoError || shape.volume() <= 0.0 {
                return Err(format!(
                    "Could not evaluate collision body '{item}' ({}): {:?}",
                    body.name,
                    shape.status()
                ));
            }

            let body = Self::solid(item, &body.name, &shape, transform)?;
            posed.push(body);
        }
        Ok(posed)
    }

    pub(crate) fn placed(&self, transform: Transform) -> Result<Self, String> {
        Self::solid(&self.item, &self.name, &self.shape, transform)
    }

    pub(crate) fn belongs_to(&self, branch: &str) -> bool {
        self.item == branch
            || self
                .item
                .strip_prefix(branch)
                .is_some_and(|suffix| suffix.starts_with('/'))
    }

    fn interference<'a>(
        &'a self,
        shape: &Manifold,
        bounds: &Bounds,
        other: &'a Self,
    ) -> Result<Option<Interference<'a>>, String> {
        if !bounds.does_overlap_box(&other.bounds) {
            return Ok(None);
        }

        let intersection = shape.intersection(&other.shape);
        let status = intersection.status();
        if status != Error::NoError {
            return Err(format!(
                "Could not intersect '{}' ({}) and '{}' ({}): {status:?}",
                self.item, self.name, other.item, other.name
            ));
        }

        let volume = intersection.volume();
        if volume <= MIN_INTERFERENCE_MM3 {
            return Ok(None);
        }

        let bounds = intersection.bounding_box();
        Ok(Some(Interference {
            moving: &self.item,
            stationary: &other.item,
            moving_body: &self.name,
            stationary_body: &other.name,
            volume_mm3: volume,
            bounds_mm: IntersectionBounds {
                min: array(bounds.min),
                max: array(bounds.max),
            },
        }))
    }
}

pub(crate) fn surroundings(
    bodies: &[CollisionBody],
    placement: &str,
    radius: f64,
    frame: Transform,
) -> Result<Value, String> {
    let targets: Vec<_> = bodies.iter().filter(|body| body.item == placement).collect();
    if targets.is_empty() {
        return Err(format!("Expected a solid leaf placement at '{placement}'"));
    }
    let mut neighbours = Vec::new();
    for other in bodies.iter().filter(|body| body.item != placement) {
        let mut gap = f64::INFINITY;
        let mut overlap = false;
        for target in &targets {
            let lower = (0..3).map(|i| {
                let a = target.bounds.min[i] - other.bounds.max[i];
                let b = other.bounds.min[i] - target.bounds.max[i];
                a.max(b).max(0.0).powi(2)
            }).sum::<f64>().sqrt();
            if lower > radius || lower > gap {
                continue;
            }
            if target.interference(&target.shape, &target.bounds, other)?.is_some() {
                overlap = true;
                gap = 0.0;
                break;
            }
            // min_gap returns the search bound on a miss. Widen past the requested
            // radius to distinguish an exact boundary match from a truncated result.
            let limit = radius + radius.max(1.0) * 1e-9;
            let mut search = (lower + 0.1).min(limit);
            loop {
                let distance = target.shape.min_gap(&other.shape, search);
                if distance < search * (1.0 - 1e-12) || search >= limit {
                    gap = gap.min(distance);
                    break;
                }
                search = (search * 4.0).min(limit);
            }
        }
        if gap <= radius {
            neighbours.push((gap, json!({
                "placement":other.item, "body":other.name, "minimum_gap_mm":gap,
                "interference":overlap, "bounds_mm":[array(other.bounds.min),array(other.bounds.max)]
            })));
        }
    }
    neighbours.sort_by(|a,b| a.0.total_cmp(&b.0));
    let rows: Vec<_> = neighbours.into_iter().map(|(_,row)| row).collect();
    Ok(json!({"placement":placement,"radius_mm":radius,"source_to_assembly":frame,
        "neighbours":rows,"tolerance_mm3":MIN_INTERFERENCE_MM3}))
}

pub(crate) fn check_clearance(bodies: &[CollisionBody]) -> Result<Value, String> {
    check_clearance_pairs(bodies, |_, _| true)
}

pub(crate) fn check_cross_clearance(
    bodies: &[CollisionBody],
    includes_left: impl Fn(&str) -> bool,
) -> Result<Value, String> {
    let left: Vec<_> = bodies
        .iter()
        .map(|body| includes_left(&body.item))
        .collect();
    check_clearance_pairs(bodies, |first, second| left[first] != left[second])
}

fn check_clearance_pairs(
    bodies: &[CollisionBody],
    includes: impl Fn(usize, usize) -> bool,
) -> Result<Value, String> {
    let mut collisions = Vec::new();
    for (index, first) in bodies.iter().enumerate() {
        for (other_index, second) in bodies.iter().enumerate().skip(index + 1) {
            if includes(index, other_index)
                && first.item != second.item
                && let Some(pair) = first.interference(&first.shape, &first.bounds, second)?
            {
                collisions.push(pair);
            }
        }
    }
    Ok(
        json!({"interference":!collisions.is_empty(),"collisions":collisions,"tolerance_mm3":MIN_INTERFERENCE_MM3}),
    )
}

pub(crate) fn check_motion(
    joint: &JointInput,
    position: f64,
    bodies: &[CollisionBody],
) -> Result<Value, String> {
    let (moving, stationary): (Vec<_>, Vec<_>) =
        bodies.iter().partition(|body| body.belongs_to(&joint.item));
    if moving.is_empty() {
        return Err(format!(
            "Joint '{}' has no moving collision bodies",
            joint.id
        ));
    }

    let workers = std::thread::available_parallelism()
        .map_or(1, |available| available.get().min(MAX_SWEEP_WORKERS));
    let mut samples = 1;
    let sample = |sample_position| {
        motion_interference(joint, sample_position - position, &moving, &stationary)
    };
    let start = sample(position)?;
    let start_contact = if start.is_empty() {
        None
    } else {
        Some(Contact {
            position,
            pairs: start,
        })
    };
    let precision = joint.step / 2.0_f64.powi(CONTACT_REFINEMENTS);
    let range = if start_contact.is_some() {
        [(position, None), (position, None)]
    } else if stationary.is_empty() {
        [(joint.limits[0], None), (joint.limits[1], None)]
    } else {
        let lower = sweep_until_contact(
            position,
            joint.limits[0],
            joint.step,
            &sample,
            workers,
            &mut samples,
        )?;
        let upper = sweep_until_contact(
            position,
            joint.limits[1],
            joint.step,
            &sample,
            workers,
            &mut samples,
        )?;
        [lower, upper]
    };
    let [(min, lower_contact), (max, upper_contact)] = range;
    let units = match joint.kind {
        JointKind::Revolute => "deg",
        JointKind::Prismatic => "mm",
    };
    Ok(
        json!({"joint":joint.id,"position":position,"min":min,"max":max,
        "step":joint.step,"units":units,"precision":precision,"samples":samples,
        "reachable":start_contact.is_none(),"start_contact":start_contact,
        "lower_contact":lower_contact,"upper_contact":upper_contact,
        "method":"sampled_solid_intersection","tolerance_mm3":MIN_INTERFERENCE_MM3}),
    )
}

fn motion_interference<'a>(
    joint: &JointInput,
    delta: f64,
    moving: &[&'a CollisionBody],
    stationary: &[&'a CollisionBody],
) -> Result<Vec<Interference<'a>>, String> {
    let placement = joint.transform(delta);
    let transform = matrix(placement);
    let mut pairs = Vec::new();
    for body in moving {
        let bounds = transformed_bounds(body.bounds, placement);
        let candidates: Vec<_> = stationary
            .iter()
            .filter(|obstacle| bounds.does_overlap_box(&obstacle.bounds))
            .collect();
        if candidates.is_empty() {
            continue;
        }

        let shape = body.shape.transform(&transform);
        let bounds = shape.bounding_box();
        for obstacle in candidates {
            if let Some(pair) = body.interference(&shape, &bounds, obstacle)? {
                pairs.push(pair);
            }
        }
    }
    Ok(pairs)
}

fn transformed_bounds(bounds: Bounds, placement: Transform) -> Bounds {
    let center = placement.apply(array(bounds.center()));
    let half_size = array(bounds.size() * 0.5);
    // Each local extent contributes to all world axes under rotation.
    let extent: [f64; 3] = std::array::from_fn(|axis| {
        (0..3)
            .map(|direction| placement.axes[direction][axis].abs() * half_size[direction])
            .sum()
    });
    let min = std::array::from_fn(|axis| center[axis] - extent[axis]);
    let max = std::array::from_fn(|axis| center[axis] + extent[axis]);
    Bounds {
        min: vector(min),
        max: vector(max),
    }
}

type Sample<'a> = Result<Vec<Interference<'a>>, String>;

fn sweep_until_contact<'a>(
    start: f64,
    limit: f64,
    step: f64,
    sample: &(impl Fn(f64) -> Sample<'a> + Sync),
    workers: usize,
    samples: &mut usize,
) -> Result<(f64, Option<Contact<'a>>), String> {
    let direction = (limit - start).signum();
    let mut clear = start;
    let mut serial = INITIAL_SERIAL_SAMPLES;
    while clear != limit {
        let probe_count = if workers > 1 && serial == 0 {
            PARALLEL_PROBE_COUNT
        } else {
            serial = serial.saturating_sub(1);
            1
        };
        let mut positions = Vec::with_capacity(probe_count);
        let mut previous = clear;
        while positions.len() < probe_count && previous != limit {
            let trial = if direction > 0.0 {
                (previous + step).min(limit)
            } else {
                (previous - step).max(limit)
            };
            if previous == trial {
                break;
            }
            positions.push(trial);
            previous = trial;
        }

        if positions.is_empty() {
            return Err("Joint sweep step is too small to advance numerically".into());
        }

        let results = probe_positions(&positions, workers, sample)?;
        *samples += results.len();
        // Consume results in travel order even when a block is found by a later worker first.
        for (position, pairs) in positions.into_iter().zip(results) {
            let pairs = pairs?;
            if pairs.is_empty() {
                clear = position;
                continue;
            }
            let blocked = Contact { position, pairs };
            let (clear, blocked) = refine_contact(clear, blocked, sample, samples)?;
            return Ok((clear, Some(blocked)));
        }
    }
    Ok((limit, None))
}

fn probe_positions<'a>(
    positions: &[f64],
    workers: usize,
    sample: &(impl Fn(f64) -> Sample<'a> + Sync),
) -> Result<Vec<Sample<'a>>, String> {
    if positions.len() < 8 || workers == 1 {
        return Ok(positions.iter().copied().map(sample).collect());
    }

    let chunk_size = positions.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let tasks: Vec<_> = positions
            .chunks(chunk_size)
            .map(|chunk| scope.spawn(move || chunk.iter().copied().map(sample).collect::<Vec<_>>()))
            .collect();
        let mut results = Vec::with_capacity(positions.len());
        for task in tasks {
            let mut chunk = task.join().map_err(|_| "Joint sweep worker failed")?;
            results.append(&mut chunk);
        }
        Ok(results)
    })
}

fn refine_contact<'a>(
    mut clear: f64,
    mut blocked: Contact<'a>,
    sample: &impl Fn(f64) -> Sample<'a>,
    samples: &mut usize,
) -> Result<(f64, Contact<'a>), String> {
    for _ in 0..CONTACT_REFINEMENTS {
        let middle = clear.midpoint(blocked.position);
        if middle == clear || middle == blocked.position {
            break;
        }

        *samples += 1;
        let pairs = sample(middle)?;
        if pairs.is_empty() {
            clear = middle;
        } else {
            blocked = Contact {
                position: middle,
                pairs,
            };
        }
    }
    Ok((clear, blocked))
}

fn matrix(transform: Transform) -> Mat3x4 {
    let [x, y, z] = transform.axes.map(vector);
    Mat3x4::from_cols(x, y, z, vector(transform.translation))
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn array(Vec3 { x, y, z }: Vec3) -> [f64; 3] {
    [x, y, z]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slide() -> JointInput {
        JointInput {
            id: "slide".into(),
            item: "moving".into(),
            kind: JointKind::Prismatic,
            origin_mm: [0.0; 3],
            axis: [1.0, 0.0, 0.0],
            limits: [0.0, 10.0],
            step: 0.5,
        }
    }

    fn boxes(position: f64) -> [CollisionBody; 2] {
        let shape = Manifold::cube(Vec3::new(1.0, 1.0, 1.0), false);
        let place = |x| Transform {
            translation: [x, 0.0, 0.0],
            ..Transform::IDENTITY
        };
        [
            CollisionBody::solid("moving/nested", "Moving", &shape, place(position)).unwrap(),
            CollisionBody::solid("blocker", "Obstacle", &shape, place(5.0)).unwrap(),
        ]
    }

    #[test]
    fn range_stops_at_first_contact_around_requested_pose() {
        let joint = slide();
        let before = check_motion(&joint, 0.0, &boxes(0.0)).unwrap();
        assert_eq!(before["min"], 0.0);
        let maximum = before["max"].as_f64().unwrap();
        assert!((maximum - 4.0).abs() < 0.001);
        assert_eq!(
            before["upper_contact"]["pairs"][0]["moving"],
            "moving/nested"
        );
        assert_eq!(before["upper_contact"]["pairs"][0]["stationary"], "blocker");

        let after = check_motion(&joint, 8.0, &boxes(8.0)).unwrap();
        assert_eq!(after["max"], 10.0);
        let minimum = after["min"].as_f64().unwrap();
        assert!((minimum - 6.0).abs() < 0.001);

        let blocked = check_motion(&joint, 4.5, &boxes(4.5)).unwrap();
        assert_eq!(blocked["reachable"], false);
        assert_eq!(blocked["min"], 4.5);
        assert_eq!(blocked["max"], 4.5);
        assert_eq!(
            blocked["start_contact"]["pairs"][0]["stationary_body"],
            "Obstacle"
        );
    }

    #[test]
    fn touching_is_allowed_and_revolute_axes_are_right_handed_about_origin() {
        let touching = check_clearance(&boxes(4.0)).unwrap();
        assert_eq!(touching["interference"], false);
        let overlap = check_clearance(&boxes(4.5)).unwrap();
        assert_eq!(overlap["interference"], true);
        assert_eq!(
            overlap["collisions"][0]["bounds_mm"]["min"],
            json!([5.0, 0.0, 0.0])
        );
        assert_eq!(
            overlap["collisions"][0]["bounds_mm"]["max"],
            json!([5.5, 1.0, 1.0])
        );

        let mut joint = JointInput {
            kind: JointKind::Revolute,
            origin_mm: [2.0, 0.0, 0.0],
            axis: [0.0, 0.0, 2.0],
            limits: [0.0, 90.0],
            ..slide()
        };
        joint.validate().unwrap();
        assert_eq!(joint.axis, [0.0, 0.0, 1.0]);
        let rotation = joint.transform(90.0);
        let relative = [1.0, 0.0, 0.0];
        let position = rotation.rotate(relative);
        assert!(position[0].abs() < 1e-12);
        assert!((position[1] - 1.0).abs() < 1e-12);
        let origin = rotation.rotate(joint.origin_mm);
        for (axis, value) in origin.iter().enumerate() {
            assert!((value + rotation.translation[axis] - joint.origin_mm[axis]).abs() < 1e-12);
        }
    }

    #[test]
    fn rotary_broad_phase_includes_corners_off_the_box_diagonal() {
        let cube = Manifold::cube(Vec3::splat(1.0), false);
        let moving = CollisionBody::solid("moving", "Square", &cube, Transform::IDENTITY).unwrap();
        let obstacle = Manifold::cube(Vec3::splat(0.1), false);
        let stationary = CollisionBody::solid(
            "stationary",
            "Obstacle",
            &obstacle,
            Transform {
                translation: [0.45, 0.6, 0.2],
                ..Transform::IDENTITY
            },
        )
        .unwrap();
        let joint = JointInput {
            kind: JointKind::Revolute,
            axis: [0.0, 0.0, 1.0],
            ..slide()
        };

        let pairs = motion_interference(&joint, 45.0, &[&moving], &[&stationary]).unwrap();
        assert_eq!(pairs.len(), 1);
        assert!(pairs[0].volume_mm3 > 0.0009);
        assert_eq!(pairs[0].bounds_mm.min, [0.45, 0.6, 0.2]);
    }
}
