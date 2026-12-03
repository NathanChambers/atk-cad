use crate::assembly::{Assembly, Transform};
use crate::parameters::Parameters;
use crate::solid::{SolidModel, StackCylinder};
use crate::storage::{Model, valid_session_id};
use manifold_rust::linalg::{Vec3, cross, dot, length};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JointStackInput {
    pin: Pin,
    stack: Vec<StackMember>,
    locknut: StackMember,
    projection_tolerances: Option<ProjectionTolerances>,
    #[serde(default)]
    pose: BTreeMap<String, f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    placement: String,
    grip_feature: Option<String>,
    thread_feature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StackMember {
    id: String,
    placement: String,
    span_feature: Option<String>,
    bore_feature: Option<String>,
    #[serde(default)]
    support: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectionTolerances {
    tip_offset_mm: [f64; 2],
    locknut_face_offset_mm: [f64; 2],
}

#[derive(Serialize)]
struct MemberReport<'a> {
    id: &'a str,
    placement: &'a str,
    span_feature: Option<&'a str>,
    bore_feature: Option<&'a str>,
    support: bool,
    axial_span_mm: [f64; 2],
    bore: Option<BoreReport>,
}

#[derive(Serialize)]
struct BoreReport {
    diameter_mm: f64,
    axis_angle_deg: f64,
    max_axis_offset_mm: f64,
    axial_tool_span_mm: [f64; 2],
    estimated_radial_margin_mm: f64,
}

struct Axis {
    origin: Vec3,
    direction: Vec3,
}

impl JointStackInput {
    pub(crate) fn measure(
        &self,
        assembly: &Assembly,
        project: &Path,
        parameters: &Parameters,
    ) -> Result<Value, String> {
        if !(1..=64).contains(&self.stack.len()) {
            return Err("Joint stack requires 1 to 64 ordered members".into());
        }

        let pose = assembly.pose_with(&self.pose)?;
        let mut ids = BTreeSet::new();
        for member in self.stack.iter().chain(std::iter::once(&self.locknut)) {
            if member.id == "pin-head" || !valid_session_id(&member.id) || !ids.insert(&member.id) {
                return Err(format!(
                    "Invalid or duplicate joint stack member ID '{}'",
                    member.id
                ));
            }
        }

        let load = |path: &str| {
            let (model, transform) = assembly
                .posed_placement(project, parameters, path, &pose)
                .map_err(|error| format!("Joint stack placement '{path}': {error}"))?;
            match model {
                Model::Solid(solid) => Ok((solid, transform)),
                _ => Err(format!(
                    "Joint stack placement '{path}' must be a constructed solid"
                )),
            }
        };
        let (pin, pin_transform) = load(&self.pin.placement)?;
        let grip = pin.stack_cylinder(self.pin.grip_feature.as_deref(), false)?;
        let thread = pin.stack_cylinder(Some(&self.pin.thread_feature), false)?;
        let [head_bearing_face, grip_end] = grip
            .endpoints
            .map(|point| vector(pin_transform.apply(point)));
        let grip_length = length(grip_end - head_bearing_face);
        let axis = Axis {
            origin: head_bearing_face,
            direction: (grip_end - head_bearing_face) / grip_length,
        };
        let thread_profile = axis.bore_report(thread, pin_transform, 0.0);
        let [thread_start, thread_tip] = thread_profile.axial_tool_span_mm;
        if thread_tip <= grip_length {
            return Err(
                "Thread feature must extend past the grip in the direction of the grip cylinder"
                    .into(),
            );
        }

        let mut members = Vec::with_capacity(self.stack.len());
        for member in &self.stack {
            let (solid, transform) = load(&member.placement)?;
            members.push(member.measure(&solid, transform, &axis, grip.diameter_mm)?);
        }
        let (locknut, transform) = load(&self.locknut.placement)?;
        let locknut =
            self.locknut
                .measure(&locknut, transform, &axis, thread_profile.diameter_mm)?;
        let mut seats = Vec::with_capacity(members.len() + 1);
        let mut previous_id = "pin-head";
        let mut previous_face = 0.0;
        let mut previous_lower = f64::NEG_INFINITY;
        for member in members.iter().chain(std::iter::once(&locknut)) {
            let [near, far] = member.axial_span_mm;
            if near < previous_lower - 1e-6 {
                return Err(format!(
                    "Joint stack member '{}' is out of axial order",
                    member.id
                ));
            }
            seats.push(
                json!({"from":previous_id,"to":member.id,"gap_mm":rounded(near - previous_face)}),
            );
            previous_id = member.id;
            previous_face = far;
            previous_lower = near;
        }

        let supports: Vec<_> = members.iter().filter(|member| member.support).collect();
        let first = supports.first();
        let last = supports.last();
        let support_span = first
            .zip(last)
            .filter(|_| supports.len() >= 2)
            .map(|(first, last)| {
                let [first_near, first_far] = first.axial_span_mm;
                let [last_near, last_far] = last.axial_span_mm;
                json!({
                    "outer_span_mm":rounded(last_far - first_near),
                    "centre_span_mm":rounded((last_near + last_far - first_near - first_far) / 2.0),
                    "between_supports_mm":rounded(last_near - first_far),
                    "grip_shortfall_mm":rounded((-first_near).max(0.0) + (last_far - grip_length).max(0.0)),
                })
            });
        let [locknut_near, locknut_far] = locknut.axial_span_mm;
        let projection = thread_tip - locknut_far;
        let projection_limits = self
            .projection_tolerances
            .as_ref()
            .map(|tolerance| tolerance.limits(projection))
            .transpose()?;
        let engagement = (thread_tip.min(locknut_far) - thread_start.max(locknut_near)).max(0.0);
        Ok(json!({
            "pose":pose,
            "pin_placement":self.pin.placement,
            "grip_mm":rounded(grip_length),
            "head_to_locknut_mm":rounded(locknut_near),
            "grip_shortfall_mm":rounded((locknut_near - grip_length).max(0.0)),
            "thread_axis_angle_deg":thread_profile.axis_angle_deg,
            "thread_axis_offset_mm":thread_profile.max_axis_offset_mm,
            "estimated_nut_thread_overlap_mm":rounded(engagement),
            "thread_projection_mm":rounded(projection),
            "thread_projection_limits_mm":projection_limits,
            "support_span":support_span,
            "seating":seats,
            "stack":members,
            "locknut":locknut,
        }))
    }
}

impl StackMember {
    fn measure(
        &self,
        solid: &SolidModel,
        transform: Transform,
        axis: &Axis,
        pin_diameter: f64,
    ) -> Result<MemberReport<'_>, String> {
        let local_axis = transform
            .axes
            .map(|direction| dot(vector(direction), axis.direction));
        let origin = dot(vector(transform.translation) - axis.origin, axis.direction);
        let axial_span_mm = solid
            .stack_span(self.span_feature.as_deref(), local_axis)
            .map_err(|error| format!("Joint stack member '{}': {error}", self.id))?
            .map(|point| rounded(point + origin));
        let bore = self
            .bore_feature
            .as_deref()
            .map(|feature| solid.stack_cylinder(Some(feature), true))
            .transpose()
            .map_err(|error| format!("Joint stack member '{}': {error}", self.id))?
            .map(|cylinder| axis.bore_report(cylinder, transform, pin_diameter));
        Ok(MemberReport {
            id: &self.id,
            placement: &self.placement,
            span_feature: self.span_feature.as_deref(),
            bore_feature: self.bore_feature.as_deref(),
            support: self.support,
            axial_span_mm,
            bore,
        })
    }
}

impl Axis {
    fn bore_report(
        &self,
        cylinder: StackCylinder,
        transform: Transform,
        pin_diameter_mm: f64,
    ) -> BoreReport {
        let ends = cylinder
            .endpoints
            .map(|point| vector(transform.apply(point)) - self.origin);
        let direction = ends[1] - ends[0];
        let angle =
            length(cross(self.direction, direction)).atan2(dot(self.direction, direction).abs());
        let mut spans = ends.map(|point| dot(point, self.direction));
        let offsets = ends.map(|point| length(cross(self.direction, point)));
        spans.sort_by(f64::total_cmp);
        let offset = offsets[0].max(offsets[1]);
        BoreReport {
            diameter_mm: cylinder.diameter_mm,
            axis_angle_deg: rounded(angle.to_degrees()),
            max_axis_offset_mm: rounded(offset),
            axial_tool_span_mm: spans.map(rounded),
            estimated_radial_margin_mm: rounded(
                (cylinder.diameter_mm - pin_diameter_mm) / 2.0 - offset,
            ),
        }
    }
}

impl ProjectionTolerances {
    fn limits(&self, projection: f64) -> Result<[f64; 2], String> {
        for span in [self.tip_offset_mm, self.locknut_face_offset_mm] {
            if !span
                .iter()
                .all(|point| point.is_finite() && point.abs() <= 100_000.0)
                || span[0] > 0.0
                || span[1] < 0.0
            {
                return Err(
                    "Projection tolerance offsets must be finite ranges including zero".into(),
                );
            }
        }
        Ok([
            rounded(projection + self.tip_offset_mm[0] - self.locknut_face_offset_mm[1]),
            rounded(projection + self.tip_offset_mm[1] - self.locknut_face_offset_mm[0]),
        ])
    }
}

fn rounded(value: f64) -> f64 {
    (value * 1e6).round() / 1e6 + 0.0
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}
