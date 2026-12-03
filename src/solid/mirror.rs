use super::{Manifold, Primitive, SolidInput, checked_point, coaxial_axis};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MirrorThreadHand {
    Preserve,
    Reverse,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MirroredSolid {
    source_session: String,
    solid: Box<SolidInput>,
    plane_origin_mm: [f64; 3],
    normal: [f64; 3],
    thread_hand: MirrorThreadHand,
}

impl MirroredSolid {
    pub(super) fn evaluate(&mut self, depth: usize) -> Result<Manifold, String> {
        if !crate::storage::valid_session_id(&self.source_session) {
            return Err("Mirrored solid requires a valid source session ID".into());
        }
        let origin = checked_point(self.plane_origin_mm)?;
        let normal =
            coaxial_axis(self.normal).map_err(|_| "Mirror normal must be finite and nonzero")?;
        let solid = self.solid.evaluate(depth + 1)?;
        Ok(solid.translate(-origin).mirror(normal).translate(origin))
    }

    pub(super) fn rod_thread_callouts(&self, reversed: bool) -> Vec<Value> {
        let reversed = reversed ^ matches!(self.thread_hand, MirrorThreadHand::Reverse);
        match &self.solid.base {
            Primitive::SteppedRod(rod) => rod.thread_callouts(reversed),
            Primitive::MirroredSolid(source) => source.rod_thread_callouts(reversed),
            _ => Vec::new(),
        }
    }
}
