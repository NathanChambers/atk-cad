use super::{
    CoaxialSection, Manifold, Vec3, checked_point, coaxial_axis, coaxial_profile, dot, micrometres,
    mm, tube_transverse_axes,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SteppedRod {
    origin_mm: [f64; 3],
    axis: [f64; 3],
    steps: Vec<RodStep>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RodStep {
    id: String,
    span_mm: [f64; 2],
    diameter_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    finish: Option<StepFinish>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum StepFinish {
    Grip {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        across_flats_mm: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clock_deg: Option<f64>,
    },
    Thread {
        designation: String,
        hand: ThreadHand,
        engagement_length_mm: f64,
    },
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ThreadHand {
    Left,
    Right,
}

impl SteppedRod {
    pub(super) fn thread_callouts(&self, reversed: bool) -> Vec<Value> {
        self.steps
            .iter()
            .filter_map(|step| {
                let Some(StepFinish::Thread {
                    designation,
                    hand,
                    engagement_length_mm,
                }) = &step.finish
                else {
                    return None;
                };
                let hand = match (*hand, reversed) {
                    (ThreadHand::Left, true) => ThreadHand::Right,
                    (ThreadHand::Right, true) => ThreadHand::Left,
                    (hand, false) => hand,
                };
                Some(json!({"step":step.id,"designation":designation,"hand":hand,
                "engagement_length_mm":engagement_length_mm}))
            })
            .collect()
    }

    pub(super) fn evaluate(&self) -> Result<Manifold, String> {
        if !(1..=32).contains(&self.steps.len()) {
            return Err("Stepped rods require 1 to 32 steps".into());
        }

        let origin = checked_point(self.origin_mm)?;
        let axial = coaxial_axis(self.axis)?;
        let mut previous_end = None;
        let mut ids = BTreeSet::new();
        let mut rod = Manifold::empty();
        for step in &self.steps {
            if !ids.insert(&step.id) {
                return Err(format!("Duplicate rod step ID '{}'", step.id));
            }
            let start = micrometres(step.span_mm[0])?;
            let end = micrometres(step.span_mm[1])?;
            if start >= end {
                return Err(format!("Rod step '{}' needs an ascending span", step.id));
            }
            if previous_end.is_some_and(|previous_end| previous_end != start) {
                return Err(format!(
                    "Rod step '{}' must start at the preceding step's end",
                    step.id
                ));
            }
            previous_end = Some(end);
            let section = CoaxialSection {
                id: step.id.clone(),
                span_mm: step.span_mm,
                diameter_mm: step.diameter_mm,
            };
            let mut shape = coaxial_profile(self.origin_mm, self.axis, &[section])?;
            step.validate_finish(end - start)?;
            if let Some((normal, half_width)) = step.flat_planes(axial)? {
                let center = dot(normal, origin);
                shape = shape.trim_by_plane(normal, center - half_width);
                shape = shape.trim_by_plane(-normal, -center - half_width);
            }
            rod = rod.union(&shape);
        }

        Ok(rod)
    }
}

impl RodStep {
    fn flat_planes(&self, axial: Vec3) -> Result<Option<(Vec3, f64)>, String> {
        let Some(StepFinish::Grip {
            across_flats_mm,
            clock_deg,
        }) = &self.finish
        else {
            return Ok(None);
        };
        let Some(width) = across_flats_mm else {
            if clock_deg.is_some() {
                return Err(format!(
                    "Grip '{}' requires across_flats_mm to set clock_deg",
                    self.id
                ));
            }
            return Ok(None);
        };

        let width = micrometres(*width)?;
        if width <= 0 || width >= micrometres(self.diameter_mm)? {
            return Err(format!(
                "Grip '{}' needs an across-flats width smaller than its diameter",
                self.id
            ));
        }
        let clock = clock_deg.unwrap_or(0.0);
        if !clock.is_finite() {
            return Err(format!("Grip '{}' needs a finite clock angle", self.id));
        }

        let [transverse, up] = tube_transverse_axes(axial);
        let (sin, cos) = clock.rem_euclid(360.0).to_radians().sin_cos();
        let normal = transverse * cos + up * sin;
        Ok(Some((normal, mm(width) / 2.0)))
    }

    fn validate_finish(&self, length: i64) -> Result<(), String> {
        let Some(StepFinish::Thread {
            designation,
            engagement_length_mm,
            ..
        }) = &self.finish
        else {
            return Ok(());
        };

        if designation.trim().is_empty()
            || designation.chars().count() > 80
            || designation.chars().any(char::is_control)
        {
            return Err(format!(
                "Invalid thread designation for rod step '{}'",
                self.id
            ));
        }
        let engagement = micrometres(*engagement_length_mm)?;
        if engagement <= 0 || engagement > length {
            return Err(format!(
                "Thread engagement for rod step '{}' must be positive and fit its span",
                self.id
            ));
        }

        Ok(())
    }
}
