use crate::model::{Point, intersects, micrometres, mm, turn};
use crate::storage::valid_session_id;
use manifold_rust::{
    manifold::Manifold,
    types::{Error, MeshGL64},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

pub(crate) const MAX_SURFACE_POINTS: usize = 8192;
pub(crate) const MAX_SURFACE_TRIANGLES: usize = 16384;
pub(crate) const MAX_SURFACE_LOCATORS: usize = 512;
pub(crate) const MAX_SECTION_KNOTS: usize = 128;
pub(crate) const MAX_SECTION_DIVISIONS: usize = 8;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SectionShell {
    sections: Vec<Section>,
    #[serde(default = "section_subdivisions")]
    subdivisions: [usize; 2],
    thickness_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trim_ids: Option<TrimIds>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Section {
    id: String,
    points_mm: Vec<[f64; 3]>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TrimIds {
    start: String,
    end: String,
    left: String,
    right: String,
}

pub(crate) struct SectionPath<'a> {
    pub(crate) id: &'a str,
    pub(crate) kind: &'static str,
    pub(crate) points_mm: Vec<[f64; 3]>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SurfaceShell {
    points_mm: Vec<[f64; 3]>,
    triangles: Vec<[usize; 3]>,
    thickness_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    locators: Vec<SurfaceLocator>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SurfaceLocator {
    id: String,
    point: usize,
}

struct SurfaceEdge {
    from: usize,
    to: usize,
    boundary: bool,
}

fn section_subdivisions() -> [usize; 2] {
    [2, 2]
}

impl SectionShell {
    pub(crate) fn feature_ids(&self) -> impl Iterator<Item = &str> {
        self.sections
            .iter()
            .map(|section| section.id.as_str())
            .chain(self.trim_ids.iter().flat_map(|ids| {
                [
                    ids.start.as_str(),
                    ids.end.as_str(),
                    ids.left.as_str(),
                    ids.right.as_str(),
                ]
            }))
    }

    pub(crate) fn evaluate(&self) -> Result<Manifold, String> {
        let (points, columns) = self.sample_grid()?;
        let mut triangles = Vec::with_capacity((columns - 1) * (points.len() / columns - 1) * 2);
        for row in 0..(points.len() / columns - 1) {
            for column in 0..(columns - 1) {
                let top_left = row * columns + column;
                let top_right = top_left + 1;
                let bottom_left = top_left + columns;
                let bottom_right = bottom_left + 1;
                triangles.extend([
                    [top_left, top_right, bottom_left],
                    [top_right, bottom_right, bottom_left],
                ]);
            }
        }

        SurfaceShell {
            points_mm: points,
            triangles,
            thickness_mm: self.thickness_mm,
            locators: Vec::new(),
        }
        .evaluate()
    }

    pub(crate) fn paths(&self) -> Result<Vec<SectionPath<'_>>, String> {
        let (points, columns) = self.sample_grid()?;
        let mut paths = Vec::with_capacity(self.sections.len() + 4);
        let rows = points.chunks_exact(columns);
        if let Some(ids) = &self.trim_ids {
            let top = points[..columns].to_vec();
            let bottom = points[points.len() - columns..].to_vec();
            let left = rows.clone().map(|row| row[0]).collect();
            let right = rows.clone().map(|row| row[columns - 1]).collect();
            for (id, points_mm) in [
                (&ids.start, top),
                (&ids.end, bottom),
                (&ids.left, left),
                (&ids.right, right),
            ] {
                paths.push(SectionPath {
                    id,
                    kind: "surface_trim",
                    points_mm,
                });
            }
        }
        for (section, row) in self.sections.iter().zip(rows.step_by(self.subdivisions[1])) {
            paths.push(SectionPath {
                id: &section.id,
                kind: "surface_section",
                points_mm: row.to_vec(),
            });
        }

        Ok(paths)
    }

    fn sample_grid(&self) -> Result<(Vec<[f64; 3]>, usize), String> {
        let section_count = self.sections.len();
        if !(2..=MAX_SECTION_KNOTS).contains(&section_count) {
            return Err(format!(
                "A section shell requires 2 to {MAX_SECTION_KNOTS} sections"
            ));
        }
        let knot_count = self.sections[0].points_mm.len();
        if !(2..=MAX_SECTION_KNOTS).contains(&knot_count) {
            return Err(format!(
                "A section requires 2 to {MAX_SECTION_KNOTS} points"
            ));
        }
        if self
            .sections
            .iter()
            .any(|section| section.points_mm.len() != knot_count)
        {
            return Err("Section shell sections must have the same number of points".into());
        }
        let [across, between] = self.subdivisions;
        if self
            .subdivisions
            .iter()
            .any(|count| !(1..=MAX_SECTION_DIVISIONS).contains(count))
        {
            return Err(format!(
                "Section shell subdivisions must be between 1 and {MAX_SECTION_DIVISIONS}"
            ));
        }
        let columns = (knot_count - 1) * across + 1;
        let rows = (section_count - 1) * between + 1;
        if columns * rows > MAX_SURFACE_POINTS
            || (columns - 1) * (rows - 1) * 2 > MAX_SURFACE_TRIANGLES
        {
            return Err(
                "Section shell subdivisions exceed the surface shell sampling limits".into(),
            );
        }

        let mut ids = BTreeSet::new();
        for id in self.feature_ids() {
            if !valid_session_id(id) || !ids.insert(id) {
                return Err(format!(
                    "Invalid or duplicate section shell feature ID '{id}'"
                ));
            }
        }
        for point in self.sections.iter().flat_map(|section| &section.points_mm) {
            for coordinate in point {
                micrometres(*coordinate)?;
            }
        }

        let sections: Vec<_> = self
            .sections
            .iter()
            .map(|section| sample_curve(&section.points_mm, across))
            .collect();
        let mut points = vec![[0.0; 3]; rows * columns];
        for column in 0..columns {
            let knots: Vec<_> = sections.iter().map(|section| section[column]).collect();
            for (row, point) in sample_curve(&knots, between).into_iter().enumerate() {
                points[row * columns + column] =
                    point.map(|coordinate| (coordinate * 1000.0).round() / 1000.0);
            }
        }

        Ok((points, columns))
    }
}

fn sample_curve(points: &[[f64; 3]], subdivisions: usize) -> Vec<[f64; 3]> {
    let secants: Vec<_> = points
        .windows(2)
        .map(|pair| pair[1][2] - pair[0][2])
        .collect();
    let mut samples = Vec::with_capacity(secants.len() * subdivisions + 1);
    for (index, pair) in points.windows(2).enumerate() {
        let [start, end] = [pair[0], pair[1]];
        let slope = secants[index];
        let left = if index == 0 {
            slope
        } else {
            knot_slope(secants[index - 1], slope)
        };
        let right = secants
            .get(index + 1)
            .map_or(slope, |next| knot_slope(slope, *next));
        samples.push(start);
        for step in 1..subdivisions {
            let t = step as f64 / subdivisions as f64;
            let one_minus_t = 1.0 - t;
            let z = start[2]
                + t * t * (3.0 - 2.0 * t) * slope
                + t * one_minus_t * (one_minus_t * left - t * right);
            samples.push([
                start[0] + t * (end[0] - start[0]),
                start[1] + t * (end[1] - start[1]),
                z,
            ]);
        }
    }
    samples.extend(points.last().copied());
    samples
}

fn knot_slope(left: f64, right: f64) -> f64 {
    if left * right <= 0.0 {
        return 0.0;
    }
    2.0 * left * right / (left + right)
}

impl SurfaceShell {
    pub(crate) fn locator_ids(&self) -> impl Iterator<Item = &str> {
        self.locators.iter().map(|locator| locator.id.as_str())
    }

    pub(crate) fn locators(&self) -> impl Iterator<Item = (&str, [f64; 3])> {
        self.locators
            .iter()
            .map(|locator| (locator.id.as_str(), self.points_mm[locator.point]))
    }

    pub(crate) fn evaluate(&self) -> Result<Manifold, String> {
        let point_count = self.points_mm.len();
        let triangle_count = self.triangles.len();
        if !(3..=MAX_SURFACE_POINTS).contains(&point_count) {
            return Err(format!(
                "A surface shell requires 3 to {MAX_SURFACE_POINTS} points"
            ));
        }
        if !(1..=MAX_SURFACE_TRIANGLES).contains(&triangle_count) {
            return Err(format!(
                "A surface shell requires 1 to {MAX_SURFACE_TRIANGLES} triangles"
            ));
        }

        self.validate_locators()?;
        let thickness = micrometres(self.thickness_mm)?;
        if thickness <= 0 {
            return Err("Surface shell thickness must be positive".into());
        }

        let mut vertices = Vec::with_capacity(point_count * 6);
        let mut underside = Vec::with_capacity(point_count * 3);
        let mut projected = Vec::with_capacity(point_count);
        let mut positions = BTreeSet::new();
        for &[x, y, z] in &self.points_mm {
            let point = [micrometres(x)?, micrometres(y)?];
            let height = micrometres(z)?;
            micrometres(mm(height - thickness))?;
            if !positions.insert(point) {
                return Err("Surface shell points must have distinct XY coordinates".into());
            }
            projected.push(point);
            vertices.extend_from_slice(&[mm(point[0]), mm(point[1]), mm(height)]);
            underside.extend_from_slice(&[mm(point[0]), mm(point[1]), mm(height - thickness)]);
        }
        vertices.extend(underside);

        let mut edges = BTreeMap::new();
        let mut used = vec![false; point_count];
        let mut triangles = Vec::with_capacity(triangle_count * 6);
        let bottom = point_count as u64;
        for (index, triangle) in self.triangles.iter().copied().enumerate() {
            let [a, mut b, mut c] = triangle;
            if triangle.iter().any(|&vertex| vertex >= point_count) {
                return Err(format!(
                    "Surface triangle {index} references an unknown point"
                ));
            }

            let orientation = turn(projected[a], projected[b], projected[c]);
            if orientation == 0 {
                return Err(format!("Surface triangle {index} has zero projected area"));
            }
            if orientation < 0 {
                std::mem::swap(&mut b, &mut c);
            }

            for (from, to) in [(a, b), (b, c), (c, a)] {
                record_edge(&mut edges, from, to)?;
                used[from] = true;
            }
            let [a, b, c] = [a as u64, b as u64, c as u64];
            triangles.extend_from_slice(&[a, b, c, a + bottom, c + bottom, b + bottom]);
        }
        if used.contains(&false) {
            return Err("Every surface shell point must belong to a triangle".into());
        }

        let boundary: Vec<_> = edges.into_values().filter(|edge| edge.boundary).collect();
        validate_boundary(&boundary, &projected)?;
        for edge in boundary {
            let [a, b] = [edge.from as u64, edge.to as u64];
            triangles.extend_from_slice(&[b, a, a + bottom, b, a + bottom, b + bottom]);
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
            return Err(format!("Surface shell could not be closed: {status:?}"));
        }
        if shape.decompose().len() != 1 {
            return Err("Surface triangles must form one connected shell".into());
        }

        Ok(shape)
    }

    fn validate_locators(&self) -> Result<(), String> {
        if self.locators.len() > MAX_SURFACE_LOCATORS {
            return Err(format!(
                "A surface shell supports at most {MAX_SURFACE_LOCATORS} locators"
            ));
        }

        let mut ids = BTreeSet::new();
        for locator in &self.locators {
            let id = locator.id.as_str();
            if !valid_session_id(id) || !ids.insert(id) {
                return Err(format!("Invalid or duplicate surface locator ID '{id}'"));
            }
            if locator.point >= self.points_mm.len() {
                return Err(format!(
                    "Surface locator '{id}' references an unknown point"
                ));
            }
        }

        Ok(())
    }
}

fn record_edge(
    edges: &mut BTreeMap<(usize, usize), SurfaceEdge>,
    from: usize,
    to: usize,
) -> Result<(), String> {
    match edges.entry((from.min(to), from.max(to))) {
        Entry::Vacant(entry) => {
            entry.insert(SurfaceEdge {
                from,
                to,
                boundary: true,
            });
        }
        Entry::Occupied(mut entry) => {
            let edge = entry.get_mut();
            if !edge.boundary || edge.from != to {
                return Err(format!(
                    "Surface triangles overlap or form an invalid edge at points {from} and {to}"
                ));
            }
            edge.boundary = false;
        }
    }

    Ok(())
}

fn validate_boundary(boundary: &[SurfaceEdge], points: &[Point]) -> Result<(), String> {
    let mut outgoing = BTreeSet::new();
    let mut incoming = BTreeSet::new();
    for edge in boundary {
        if !outgoing.insert(edge.from) || !incoming.insert(edge.to) {
            return Err("Surface boundary branches at a point".into());
        }
    }
    if boundary.is_empty() || incoming != outgoing {
        return Err("Surface boundary must form closed loops in XY".into());
    }

    let mut spans: Vec<_> = boundary
        .iter()
        .map(|edge| [points[edge.from], points[edge.to]])
        .collect();
    spans.sort_unstable_by_key(|[a, b]| a[0].min(b[0]));
    for (index, &[a, b]) in spans.iter().enumerate() {
        for &[c, d] in &spans[index + 1..] {
            if c[0].min(d[0]) > a[0].max(b[0]) {
                break;
            }
            if projected_boundary_crosses(a, b, c, d) {
                return Err("Surface boundary crosses or overlaps in XY".into());
            }
        }
    }

    Ok(())
}

fn projected_boundary_crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    for (origin, shared, first, second) in [(a, c, b, d), (a, d, b, c), (b, c, a, d), (b, d, a, c)]
    {
        if origin == shared {
            let alignment = i128::from(first[0] - origin[0]) * i128::from(second[0] - origin[0])
                + i128::from(first[1] - origin[1]) * i128::from(second[1] - origin[1]);
            return turn(first, origin, second) == 0 && alignment > 0;
        }
    }

    intersects(a, b, c, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn evaluate(mut input: Value) -> Result<Manifold, String> {
        input["thickness_mm"] = json!(1);
        let shell: SurfaceShell = serde_json::from_value(input).unwrap();
        shell.evaluate()
    }

    #[test]
    fn rounds_generated_samples_without_relaxing_authored_precision() {
        let mut input = json!({
            "sections":[
                {"id":"front","points_mm":[[0,0,0],[4.001,0,1.001]]},
                {"id":"back","points_mm":[[0,3.002,0],[4.001,3.002,2.001]]}
            ],
            "subdivisions":[3,3],
            "thickness_mm":1,
            "trim_ids":{"start":"front-edge","end":"back-edge","left":"left-edge","right":"right-edge"}
        });
        let section: SectionShell = serde_json::from_value(input.clone()).unwrap();
        assert!(section.evaluate().is_ok());
        let paths = section.paths().unwrap();
        assert_eq!(paths[0].points_mm[1], [1.334, 0.0, 0.334]);
        assert_eq!(paths[2].points_mm[1], [0.0, 1.001, 0.0]);

        input["sections"][0]["points_mm"][0][0] = json!(0.0001);
        let section: SectionShell = serde_json::from_value(input).unwrap();
        let error = section.evaluate().err().unwrap();
        assert!(error.contains("at most three decimal places"), "{error}");
    }

    #[test]
    fn rejects_ragged_oversized_or_folded_section_grids() {
        let front = json!({"id":"front","points_mm":[[0,0,0],[4,0,0]]});
        let extra = json!({"id":"back","points_mm":[[0,4,0],[2,4,0],[4,4,0]]});
        let folded = json!({"id":"back","points_mm":[[4,4,0],[0,4,0]]});
        let normal = json!({"id":"back","points_mm":[[0,4,0],[4,4,0]]});
        let cases = [
            (
                json!({"sections":[front,extra],"thickness_mm":1}),
                "same number",
            ),
            (
                json!({"sections":[front,normal],"thickness_mm":1,"subdivisions":[9,1]}),
                "subdivisions",
            ),
            (
                json!({"sections":[front,folded],"thickness_mm":1}),
                "distinct XY",
            ),
        ];
        for (input, expected) in cases {
            let section: SectionShell = serde_json::from_value(input).unwrap();
            let error = section.evaluate().err().unwrap();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn closes_a_sloping_surface_with_vertical_thickness() {
        let shape = evaluate(json!({
            "points_mm":[[0,0,2],[4,0,3],[4,3,4],[0,3,3]],
            "triangles":[[0,1,2],[3,2,0]]
        }))
        .unwrap();

        let bounds = shape.bounding_box();
        assert_eq!(bounds.min.z, 1.0);
        assert_eq!(bounds.max.z, 4.0);
        assert!((shape.volume() - 12.0).abs() < 1e-9);
    }

    #[test]
    fn closes_a_surface_with_an_interior_raised_sample() {
        let shape = evaluate(json!({
            "points_mm":[[0,0,0],[4,0,0],[4,4,0],[0,4,0],[2,2,2]],
            "triangles":[[0,1,4],[1,2,4],[2,3,4],[3,0,4]],
            "locators":[{"id":"peak","point":4}]
        }))
        .unwrap();

        let bounds = shape.bounding_box();
        assert_eq!(bounds.min.z, -1.0);
        assert_eq!(bounds.max.z, 2.0);
        assert!((shape.volume() - 16.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_invalid_or_disconnected_surface_samples() {
        let points = json!([[0, 0, 0], [4, 0, 0], [4, 4, 0], [0, 4, 0]]);
        let disconnected = json!([
            [0, 0, 0],
            [1, 0, 0],
            [0, 1, 0],
            [2, 0, 0],
            [3, 0, 0],
            [2, 1, 0]
        ]);
        let invalid = [
            (
                json!({"points_mm":points,"triangles":[[0,1,5]]}),
                "unknown point",
            ),
            (
                json!({"points_mm":points,"triangles":[[0,1,1]]}),
                "zero projected area",
            ),
            (
                json!({"points_mm":points,"triangles":[[0,1,2],[0,1,3]]}),
                "invalid edge",
            ),
            (
                json!({"points_mm":disconnected,"triangles":[[0,1,2],[3,4,5]]}),
                "connected shell",
            ),
            (
                json!({"points_mm":points,"triangles":[[0,1,2],[0,2,3]],"locators":[{"id":"sample","point":4}]}),
                "unknown point",
            ),
            (
                json!({"points_mm":[[0,0,0],[1,0,0],[0,0,1]],"triangles":[[0,1,2]]}),
                "distinct XY",
            ),
        ];
        for (input, expected) in invalid {
            let error = evaluate(input).err().unwrap();
            assert!(error.contains(expected), "{error}");
        }
    }
}
