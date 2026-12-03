use super::{
    CYLINDER_SIDES, Manifold, TubeStock, checked_point, micrometres, mm, round_coordinate,
};
use manifold_rust::linalg::{Vec3, cross, dot, length};
use manifold_rust::types::{Error, MeshGL64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::f64::consts::TAU;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BentRoundTube {
    start_mm: [f64; 3],
    corner_mm: [f64; 3],
    end_mm: [f64; 3],
    bend_radius_mm: f64,
    diameter_mm: f64,
    wall_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stock: Option<TubeStock>,
}

struct Bend {
    start: Vec3,
    end: Vec3,
    centre: Vec3,
    incoming: Vec3,
    outgoing: Vec3,
    normal: Vec3,
    angle: f64,
    radius: f64,
    outside: f64,
    wall: f64,
    straight_lengths: [f64; 2],
}

impl BentRoundTube {
    pub(super) fn evaluate(&self) -> Result<Manifold, String> {
        self.bend()?.sweep()
    }

    pub(super) fn cut_entry(&self, name: &str, operations: Vec<Value>) -> Result<Value, String> {
        let bend = self.bend()?;
        let arc_length = bend.radius * bend.angle;
        let developed_length = bend.straight_lengths.iter().sum::<f64>() + arc_length;
        let end_treatment = if operations.is_empty() {
            "square"
        } else {
            "review_operations"
        };
        Ok(json!({
            "name":name,"stock":self.stock,"outside_diameter_mm":bend.outside * 2.0,
            "nominal_wall_mm":bend.wall,"blank_length_mm":round_coordinate(developed_length),
            "developed_length_mm":round_coordinate(developed_length),
            "bend":{"angle_deg":round_coordinate(bend.angle.to_degrees()),"centreline_radius_mm":bend.radius,
                "arc_length_mm":round_coordinate(arc_length),"straight_lengths_mm":bend.straight_lengths.map(round_coordinate)},
            "end_treatment":end_treatment,"operations":operations
        }))
    }

    fn bend(&self) -> Result<Bend, String> {
        let start = checked_point(self.start_mm)?;
        let corner = checked_point(self.corner_mm)?;
        let end = checked_point(self.end_mm)?;
        let before = corner - start;
        let after = end - corner;
        let leg_lengths = [length(before), length(after)];
        if leg_lengths.contains(&0.0) {
            return Err("Bent tube requires distinct points on both legs".into());
        }

        let incoming = before / leg_lengths[0];
        let outgoing = after / leg_lengths[1];
        let orientation = cross(incoming, outgoing);
        let sine = length(orientation);
        if sine <= 1e-8 {
            return Err("Bent tube requires a corner between non-collinear legs".into());
        }

        let normal = orientation / sine;
        let angle = sine.atan2(dot(incoming, outgoing));
        let outside = mm(micrometres(self.diameter_mm)?) / 2.0;
        let wall = mm(micrometres(self.wall_mm)?);
        let radius = mm(micrometres(self.bend_radius_mm)?);
        if self
            .stock
            .as_ref()
            .is_some_and(|stock| !stock.is_complete())
        {
            return Err(
                "Tube stock reference, material grade and condition must be nonempty".into(),
            );
        }
        if wall <= 0.0 || wall >= outside {
            return Err("Bent tube needs a wall between zero and half its diameter".into());
        }
        if radius <= outside {
            return Err("Bend centreline radius must exceed the tube outside radius".into());
        }

        let tangent_setback = radius * (angle / 2.0).tan();
        let straight_lengths = leg_lengths.map(|length| length - tangent_setback);
        if straight_lengths.iter().any(|length| *length < 0.001) {
            return Err(
                "Bend does not fit between the endpoints with positive straight legs".into(),
            );
        }

        let entry = corner - incoming * tangent_setback;
        let centre = entry + cross(normal, incoming) * radius;
        Ok(Bend {
            start,
            end,
            centre,
            incoming,
            outgoing,
            normal,
            angle,
            radius,
            outside,
            wall,
            straight_lengths,
        })
    }
}

impl Bend {
    fn sweep(&self) -> Result<Manifold, String> {
        let segments = (self.angle.to_degrees() / 3.0).ceil() as usize;
        let radial = cross(self.normal, self.incoming);
        let mut stations = Vec::with_capacity(segments + 3);
        stations.push((self.start, self.incoming));
        for step in 0..=segments {
            let angle = self.angle * step as f64 / segments as f64;
            let (sin, cos) = angle.sin_cos();
            let tangent = self.incoming * cos + radial * sin;
            let point = self.centre - cross(self.normal, tangent) * self.radius;
            stations.push((point, tangent));
        }
        stations.push((self.end, self.outgoing));

        let sides = CYLINDER_SIDES as usize;
        let mut vertices = Vec::with_capacity(stations.len() * sides * 6);
        for (point, tangent) in &stations {
            let side = cross(self.normal, *tangent);
            for radius in [self.outside, self.outside - self.wall] {
                for index in 0..sides {
                    let angle = TAU * index as f64 / sides as f64;
                    let (sin, cos) = angle.sin_cos();
                    let vertex = *point + (side * cos + self.normal * sin) * radius;
                    vertices.extend([vertex.x, vertex.y, vertex.z]);
                }
            }
        }

        let mut triangles = Vec::new();
        let last = stations.len() - 1;
        let index = |station, inside, side| (station * sides * 2 + inside * sides + side) as u64;
        let mut quad = |a, b, c, d| triangles.extend([a, b, c, a, c, d]);
        for side in 0..sides {
            let next = (side + 1) % sides;
            quad(
                index(0, 0, side),
                index(0, 1, side),
                index(0, 1, next),
                index(0, 0, next),
            );
            quad(
                index(last, 0, side),
                index(last, 0, next),
                index(last, 1, next),
                index(last, 1, side),
            );
            for station in 0..last {
                quad(
                    index(station, 0, side),
                    index(station, 0, next),
                    index(station + 1, 0, next),
                    index(station + 1, 0, side),
                );
                quad(
                    index(station, 1, side),
                    index(station + 1, 1, side),
                    index(station + 1, 1, next),
                    index(station, 1, next),
                );
            }
        }

        let mesh = MeshGL64 {
            num_prop: 3,
            vert_properties: vertices,
            tri_verts: triangles,
            ..Default::default()
        };
        let shape = Manifold::from_mesh_gl64(&mesh);
        let status = shape.status();
        if status != Error::NoError {
            return Err(format!("Bent tube mesh could not be closed: {status:?}"));
        }
        Ok(shape)
    }
}
