use super::{checked_point, coaxial_axis, micrometres, mm};
use manifold_rust::{
    linalg::{Mat3x4, Vec2, cross, dot},
    manifold::Manifold,
};
use serde::{Deserialize, Serialize};
use std::f64::consts::FRAC_PI_2;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EdgeSpan {
    start_mm: [f64; 3],
    end_mm: [f64; 3],
    inward_normals: [[f64; 3]; 2],
}

impl EdgeSpan {
    pub(super) fn chamfer(&self, setbacks_mm: [f64; 2]) -> Result<Manifold, String> {
        let [first, second] = setbacks_mm.map(micrometres);
        let [first, second] = [mm(first?), mm(second?)];
        if first <= 0.0 || second <= 0.0 {
            return Err("Edge chamfer setbacks must be positive".into());
        }
        self.cutter(vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(first, 0.0),
            Vec2::new(0.0, second),
        ])
    }

    pub(super) fn fillet(&self, radius_mm: f64) -> Result<Manifold, String> {
        const SEGMENTS: usize = 24;
        let radius = mm(micrometres(radius_mm)?);
        if radius <= 0.0 {
            return Err("Edge fillet radius must be positive".into());
        }

        let mut cutter = Vec::with_capacity(SEGMENTS + 2);
        cutter.push(Vec2::new(0.0, 0.0));
        cutter.push(Vec2::new(radius, 0.0));
        for index in 1..SEGMENTS {
            let angle = FRAC_PI_2 * (index as f64) / SEGMENTS as f64;
            let (sin, cos) = angle.sin_cos();
            cutter.push(Vec2::new(radius * (1.0 - sin), radius * (1.0 - cos)));
        }
        cutter.push(Vec2::new(0.0, radius));
        self.cutter(cutter)
    }

    fn cutter(&self, ring: Vec<Vec2>) -> Result<Manifold, String> {
        let start = checked_point(self.start_mm)?;
        let end = checked_point(self.end_mm)?;
        let [first, second] = self.inward_normals.map(coaxial_axis);
        let first =
            first.map_err(|_| "Edge treatments require two finite, nonzero inward normals")?;
        let second =
            second.map_err(|_| "Edge treatments require two finite, nonzero inward normals")?;
        if dot(first, second).abs() > 1e-9 {
            return Err("Edge treatment inward normals must be perpendicular".into());
        }

        let axis = cross(first, second);
        let delta = end - start;
        let span = dot(delta, axis);
        if span.abs() < 1e-9 {
            return Err("Edge treatment requires distinct endpoints along the edge axis".into());
        }
        if dot(delta, first).abs() > 0.001 || dot(delta, second).abs() > 0.001 {
            return Err("Edge treatment normals must be perpendicular to the straight edge".into());
        }

        let origin = if span > 0.0 { start } else { end };
        let transform = Mat3x4::from_cols(first, second, axis, origin);
        let cutter = Manifold::extrude(&vec![ring], span.abs(), 0, 0.0, Vec2::new(1.0, 1.0));
        Ok(cutter.transform(&transform))
    }
}
