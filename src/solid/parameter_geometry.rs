use super::{Primitive, SolidModel, checked_point, rounded_box_outline};
use crate::model::{micrometres, mm};
use crate::preview::Mesh;
use manifold_rust::linalg::{Vec2, Vec3, cross};
use serde::Serialize;
use std::collections::BTreeSet;

const PLANE_TOLERANCE_MM: f64 = 0.000001;

pub(crate) type BoxPlaneDependencies = [[BoxPlaneBinding; 3]; 2];

#[derive(Default)]
pub(crate) struct BoxPlaneBinding {
    pub(crate) direct: Option<String>,
    pub(crate) names: BTreeSet<String>,
}

#[derive(Clone, Serialize)]
pub(crate) struct ParameterGeometry {
    name: String,
    triangles: Vec<usize>,
    dimensions: Vec<ParameterDimension>,
}

#[derive(Clone, Serialize)]
struct ParameterDimension {
    kind: &'static str,
    label: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    axis: Option<&'static str>,
    value_mm: f64,
    from_mm: [f64; 3],
    to_mm: [f64; 3],
}

struct BoxBase {
    sides: [[f64; 3]; 2],
    radius: f64,
    outline: Vec<Vec2>,
}

impl SolidModel {
    pub(crate) fn parameter_geometry(&self, mesh: &Mesh) -> Vec<ParameterGeometry> {
        let affected: [bool; 3] = std::array::from_fn(|axis| {
            self.box_plane_dependencies
                .iter()
                .any(|side| !side[axis].names.is_empty())
        });
        if !affected.iter().any(|&affected| affected) {
            return Vec::new();
        }

        let Some(base) = BoxBase::from_solid(self) else {
            return Vec::new();
        };
        let faces: [[Vec<usize>; 3]; 2] = std::array::from_fn(|side| {
            std::array::from_fn(|axis| {
                if affected[axis] {
                    base.face_triangles(mesh, side, axis)
                } else {
                    Vec::new()
                }
            })
        });

        let mut geometry = Vec::new();
        for name in self.parameter_dependencies() {
            let mut triangles = BTreeSet::new();
            let mut dimensions = Vec::new();
            let direct = self
                .box_plane_dependencies
                .iter()
                .flatten()
                .any(|binding| binding.direct.as_deref() == Some(name));
            for axis in 0..3 {
                let selected = self.box_plane_dependencies.each_ref().map(|side| {
                    let binding = &side[axis];
                    if direct {
                        binding.direct.as_deref() == Some(name)
                    } else {
                        binding.names.contains(name)
                    }
                });
                for (side, selected) in selected.into_iter().enumerate() {
                    if !selected {
                        continue;
                    }

                    triangles.extend(&faces[side][axis]);
                    if direct
                        && let Some(dimension) =
                            base.coordinate_dimension(mesh, &faces[side][axis], axis, side)
                    {
                        dimensions.push(dimension);
                    }
                }
                if !direct && selected[0] != selected[1] {
                    let opposing = [&faces[0][axis][..], &faces[1][axis][..]];
                    if let Some(dimension) = base.edge_dimension(mesh, opposing, axis) {
                        dimensions.push(dimension);
                    }
                }
            }

            if !triangles.is_empty() {
                geometry.push(ParameterGeometry {
                    name: name.clone(),
                    triangles: triangles.into_iter().collect(),
                    dimensions,
                });
            }
        }
        geometry
    }
}

impl ParameterGeometry {
    pub(crate) fn transform(&mut self, place: impl Fn([f64; 3]) -> [f64; 3]) {
        for dimension in &mut self.dimensions {
            dimension.from_mm = place(dimension.from_mm);
            dimension.to_mm = place(dimension.to_mm);
        }
    }
}

impl BoxBase {
    fn from_solid(solid: &SolidModel) -> Option<Self> {
        let Primitive::Box {
            min_mm,
            max_mm,
            radius_mm,
        } = solid.input.base
        else {
            return None;
        };
        let min = checked_point(min_mm).ok()?;
        let max = checked_point(max_mm).ok()?;
        let radius = mm(micrometres(radius_mm).ok()?);
        let size = max - min;
        let outline = if radius > 0.0 {
            rounded_box_outline([size.x, size.y, size.z], radius)
        } else {
            Vec::new()
        };
        Some(Self {
            sides: [[min.x, min.y, min.z], [max.x, max.y, max.z]],
            radius,
            outline,
        })
    }

    fn face_triangles(&self, mesh: &Mesh, side: usize, axis: usize) -> Vec<usize> {
        let coordinate = self.sides[side][axis];
        let sign = if side == 0 { -1.0 } else { 1.0 };
        mesh.triangles
            .iter()
            .enumerate()
            .filter_map(|(index, triangle)| {
                let points = triangle.map(|index| mesh.vertices[index]);
                let coplanar = points.iter().all(|point| near(point[axis], coordinate));
                if !coplanar
                    || !points
                        .iter()
                        .all(|point| self.contains_face_point(*point, axis))
                {
                    return None;
                }

                let [a, b, c] = points.map(|[x, y, z]| Vec3::new(x, y, z));
                let normal = cross(b - a, c - a);
                (sign * [normal.x, normal.y, normal.z][axis] > 0.0).then_some(index)
            })
            .collect()
    }

    fn contains_face_point(&self, point: [f64; 3], axis: usize) -> bool {
        let [min, max] = self.sides;
        let in_bounds = (0..3).all(|index| {
            point[index] >= min[index] - PLANE_TOLERANCE_MM
                && point[index] <= max[index] + PLANE_TOLERANCE_MM
        });
        if !in_bounds || self.radius == 0.0 {
            return in_bounds;
        }

        if axis != 2 {
            let other = 1 - axis;
            let span = (min[other] + self.radius - PLANE_TOLERANCE_MM)
                ..=(max[other] - self.radius + PLANE_TOLERANCE_MM);
            return span.contains(&point[other]);
        }

        let point = Vec2::new(point[0] - min[0], point[1] - min[1]);
        self.outline
            .iter()
            .zip(self.outline.iter().cycle().skip(1))
            .all(|(&start, &end)| {
                let along = end - start;
                let offset = point - start;
                let turn = along.x * offset.y - along.y * offset.x;
                turn >= -PLANE_TOLERANCE_MM * along.x.hypot(along.y)
            })
    }

    fn edge_dimension(
        &self,
        mesh: &Mesh,
        faces: [&[usize]; 2],
        axis: usize,
    ) -> Option<ParameterDimension> {
        if faces.iter().any(|face| face.is_empty()) {
            return None;
        }

        let [min, max] = self.sides;
        for (guide_axis, side) in rim_guides(axis) {
            let guide = self.sides[side][guide_axis];
            let along_axis = 3 - axis - guide_axis;
            let preferred = min[along_axis].midpoint(max[along_axis]);
            let [first, second] =
                faces.map(|face| rim_intervals(mesh, face, guide_axis, guide, along_axis));
            let coordinate = closest_shared_coordinate(&first, &second, preferred);
            if let Some(coordinate) = coordinate {
                let mut from = min;
                from[guide_axis] = guide;
                from[along_axis] = coordinate;
                let mut to = from;
                to[axis] = max[axis];
                let [kind, label] = [
                    ["width", "Width (X)"],
                    ["depth", "Depth (Y)"],
                    ["thickness", "Thickness (Z)"],
                ][axis];
                return Some(ParameterDimension {
                    kind,
                    label,
                    axis: None,
                    value_mm: super::round_coordinate(max[axis] - min[axis]),
                    from_mm: from.map(super::round_coordinate),
                    to_mm: to.map(super::round_coordinate),
                });
            }
        }
        None
    }

    fn coordinate_dimension(
        &self,
        mesh: &Mesh,
        faces: &[usize],
        axis: usize,
        side: usize,
    ) -> Option<ParameterDimension> {
        let mut to = self.face_rim_point(mesh, faces, axis, side)?;
        to[axis] = self.sides[side][axis];
        let mut from = to;
        from[axis] = 0.0;
        let [axis_name, label] = [
            ["X", "X coordinate"],
            ["Y", "Y coordinate"],
            ["Z", "Z coordinate"],
        ][axis];
        Some(ParameterDimension {
            kind: "coordinate",
            label,
            axis: Some(axis_name),
            value_mm: super::round_coordinate(to[axis]),
            from_mm: from.map(super::round_coordinate),
            to_mm: to.map(super::round_coordinate),
        })
    }

    fn face_rim_point(
        &self,
        mesh: &Mesh,
        faces: &[usize],
        axis: usize,
        side: usize,
    ) -> Option<[f64; 3]> {
        let [min, max] = self.sides;
        for (guide_axis, guide_side) in rim_guides(axis) {
            let guide = self.sides[guide_side][guide_axis];
            let along_axis = 3 - axis - guide_axis;
            let preferred = min[along_axis].midpoint(max[along_axis]);
            let intervals = rim_intervals(mesh, faces, guide_axis, guide, along_axis);
            if let Some(coordinate) = closest_coordinate(&intervals, preferred) {
                let mut point = self.sides[side];
                point[guide_axis] = guide;
                point[along_axis] = coordinate;
                return Some(point);
            }
        }

        let center = std::array::from_fn(|axis| min[axis].midpoint(max[axis]));
        face_ridges(mesh, faces)
            .map(|[a, b]| std::array::from_fn(|axis| a[axis].midpoint(b[axis])))
            .min_by(|first, second| {
                squared_distance(*first, center).total_cmp(&squared_distance(*second, center))
            })
    }
}

fn rim_guides(axis: usize) -> [(usize, usize); 4] {
    match axis {
        0 => [(2, 1), (1, 0), (1, 1), (2, 0)],
        1 => [(2, 1), (0, 1), (0, 0), (2, 0)],
        _ => [(1, 0), (0, 1), (1, 1), (0, 0)],
    }
}

fn face_ridges<'a>(mesh: &'a Mesh, faces: &'a [usize]) -> impl Iterator<Item = [[f64; 3]; 2]> + 'a {
    faces.iter().flat_map(move |&face| {
        let [a, b, c] = mesh.triangles[face];
        [[a, b], [b, c], [c, a]]
            .into_iter()
            .filter(|&[a, b]| mesh.edges.contains(&[a.min(b), a.max(b)]))
            .map(|[a, b]| [mesh.vertices[a], mesh.vertices[b]])
    })
}

fn rim_intervals(
    mesh: &Mesh,
    faces: &[usize],
    axis: usize,
    plane: f64,
    along: usize,
) -> Vec<[f64; 2]> {
    let mut intervals = Vec::new();
    for [a, b] in face_ridges(mesh, faces) {
        if near(a[axis], plane) && near(b[axis], plane) {
            let minimum = a[along].min(b[along]);
            let maximum = a[along].max(b[along]);
            if maximum - minimum > PLANE_TOLERANCE_MM {
                intervals.push([minimum, maximum]);
            }
        }
    }

    intervals
}

fn closest_coordinate(intervals: &[[f64; 2]], preferred: f64) -> Option<f64> {
    intervals
        .iter()
        .map(|&[start, end]| {
            if (start..=end).contains(&preferred) {
                preferred
            } else {
                start.midpoint(end)
            }
        })
        .min_by(|a, b| (a - preferred).abs().total_cmp(&(b - preferred).abs()))
}

fn squared_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn closest_shared_coordinate(
    first: &[[f64; 2]],
    second: &[[f64; 2]],
    preferred: f64,
) -> Option<f64> {
    let mut best = None;
    for [a_start, a_end] in first {
        for [b_start, b_end] in second {
            let start = a_start.max(*b_start);
            let end = a_end.min(*b_end);
            if end - start <= PLANE_TOLERANCE_MM {
                continue;
            }

            let coordinate = if (start..=end).contains(&preferred) {
                preferred
            } else {
                start.midpoint(end)
            };
            if best
                .is_none_or(|point: f64| (point - preferred).abs() > (coordinate - preferred).abs())
            {
                best = Some(coordinate);
            }
        }
    }
    best
}

fn near(first: f64, second: f64) -> bool {
    (first - second).abs() <= PLANE_TOLERANCE_MM
}
