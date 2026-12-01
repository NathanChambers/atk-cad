use crate::fastener::{closest_on_segment, realized_bore_ring, ring_contains};
use crate::model::{Part, mm};
use crate::solid::{Bore, CYLINDER_SIDES, DatumEdge, SolidModel};
use crate::storage::Model;
use manifold_rust::linalg::{Vec2, Vec3, cross, dot};
use serde::Serialize;
use serde_json::{Value, json};

mod features;
mod snaps;
use snaps::{Snaps, SolidBoundaries};

#[cfg(test)]
mod tests;

const CLIP_TOLERANCE_MM: f64 = 0.00001;
const PROFILE: &str = "profile";
const SECTION: &str = "evaluated_section";
const DESIGN: &str = "design_datum";
const BASE: &str = "base_outline";

type Point = [f64; 3];

#[derive(Serialize)]
struct Dimension {
    kind: &'static str,
    label: &'static str,
    value_mm: f64,
    from_mm: Point,
    to_mm: Point,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_id: Option<String>,
    source: &'static str,
}

struct Feature {
    id: String,
    label: String,
    geometry: Geometry,
    dimensions: Vec<Dimension>,
    snaps: Snaps,
}

enum Geometry {
    Hole {
        center: Point,
        radius: f64,
        outline: Vec<Point>,
    },
    Edge {
        points: [Point; 2],
    },
    Standalone {
        kind: &'static str,
        anchor: Point,
        outlines: Vec<Vec<Point>>,
        pickable: bool,
        source: &'static str,
        operation_index: Option<usize>,
    },
}

struct BoreMeasurements {
    bore: Bore,
    opening: Option<BoreOpening>,
    nearest: Option<SegmentPair>,
    outer: Option<SegmentPair>,
    interrupted: bool,
}

struct BoreOpening {
    height: f64,
    outline: Vec<Vec2>,
    outer: Vec<Vec2>,
}

#[derive(Clone, Copy)]
struct SegmentPair {
    from: Point,
    to: Point,
    distance: f64,
}

pub(crate) fn list(model: &Model) -> Result<Value, String> {
    let features = features(model)?;
    let features: Vec<_> = features.iter().map(Feature::document).collect();
    Ok(json!({"features":features}))
}

pub(crate) fn measure(model: &Model, from: &str, to: &str) -> Result<Value, String> {
    if from == to {
        return Err("Choose two different measurement features".into());
    }

    let features = features(model)?;
    let from = find(&features, from)?;
    let to = find(&features, to)?;
    let mut measurement = match (&from.geometry, &to.geometry) {
        (Geometry::Hole { center: a, .. }, Geometry::Hole { center: b, .. }) => {
            let height = a[2].midpoint(b[2]);
            let pair = SegmentPair::between([a[0], a[1], height], [b[0], b[1], height]);
            Dimension::new(
                "center_spacing",
                "Hole center spacing (XY)",
                pair,
                "projected_xy",
            )
        }
        (Geometry::Hole { center, radius, .. }, Geometry::Edge { points }) => {
            hole_edge_clearance(*center, *radius, *points)
        }
        (Geometry::Edge { points }, Geometry::Hole { center, radius, .. }) => {
            let mut result = hole_edge_clearance(*center, *radius, *points);
            std::mem::swap(&mut result.from_mm, &mut result.to_mm);
            result
        }
        (Geometry::Edge { points: a }, Geometry::Edge { points: b }) => Dimension::new(
            "edge_spacing",
            "Edge spacing",
            closest_segments(*a, *b),
            "finite_segments",
        ),
        _ => return Err("Pair measurements are supported between holes and straight edges".into()),
    };
    measurement.reference_id = Some(to.id.clone());
    Ok(json!(measurement))
}

fn find<'a>(features: &'a [Feature], id: &str) -> Result<&'a Feature, String> {
    features
        .iter()
        .find(|feature| feature.id == id)
        .ok_or_else(|| format!("Unknown measurement feature '{id}'"))
}

fn features(model: &Model) -> Result<Vec<Feature>, String> {
    match model {
        Model::Part(part) => Ok(profile_features(part)),
        Model::Solid(solid) => solid_features(solid),
        Model::Assembly(_) => {
            Err("Choose an assembly's source part to list its measurement features".into())
        }
    }
}

fn profile_features(part: &Part) -> Vec<Feature> {
    let height = mm(part.height());
    let contour: Vec<_> = part
        .profile()
        .iter()
        .map(|&[x, y]| Vec2::new(mm(x), mm(y)))
        .collect();
    let mut edges = Vec::with_capacity(contour.len());
    for (index, (a, b)) in segments(&contour).enumerate() {
        let id = format!("edge-{}", index + 1);
        let label = format!("Profile edge {}", index + 1);
        edges.push(Feature::edge(
            id,
            label,
            [point(a, height), point(b, height)],
            PROFILE,
        ));
    }

    let mut holes = Vec::new();
    for (index, hole) in part.holes().iter().enumerate() {
        let [x, y] = hole.center.map(mm);
        let center = [x, y, height];
        let radius = mm(hole.diameter) / 2.0;
        let id = format!("hole-{}", index + 1);
        let label = format!("Hole {}", index + 1);
        let outline = circle(center, radius);
        let mut feature = Feature::hole(id, label, center, radius, outline, PROFILE);
        let mut rim: Vec<_> = hole
            .profile()
            .into_iter()
            .map(|[x, y]| [mm(x), mm(y), height])
            .collect();
        rim.extend(rim.first().copied());
        feature.snaps = Snaps::circle(center, radius, &rim, true);

        for axis in 0..2 {
            if let Some(hit) = contour_offset(&contour, center, axis) {
                let reference = &edges[hit.1];
                let dimension = offset_dimension(center, hit.0, axis, PROFILE, Some(&reference.id));
                feature.dimensions.push(dimension);
            }
        }

        let origin = xy(center);
        let outer = nearest_to_contour(&contour, origin, height);
        if let Some(outer) = outer {
            let boundary = xy(outer.to);
            let rim = nominal_rim(origin, radius, boundary);
            let outer = SegmentPair::between(point(rim, height), outer.to);
            let mut nearest = Some(outer);
            for (other_index, other) in part.holes().iter().enumerate() {
                if other_index == index {
                    continue;
                }

                let [x, y] = other.center.map(mm);
                let other_center = Vec2::new(x, y);
                let first = nominal_rim(origin, radius, other_center);
                let second = nominal_rim(other_center, mm(other.diameter) / 2.0, origin);
                keep_nearer(
                    &mut nearest,
                    SegmentPair::between(point(first, height), point(second, height)),
                );
            }

            let nearest = nearest.expect("outer contour has already provided a wall distance");
            feature.dimensions.push(Dimension::new(
                "wall_clearance",
                "Nearest material clearance",
                nearest,
                PROFILE,
            ));
            feature.dimensions.push(Dimension::new(
                "outer_wall_clearance",
                "Outer wall clearance",
                outer,
                PROFILE,
            ));
        }
        holes.push(feature);
    }

    holes.extend(edges);
    for (index, (a, b)) in segments(&contour).enumerate() {
        let id = format!("edge-{}-bottom", index + 1);
        let label = format!("Profile edge {} (lower)", index + 1);
        holes.push(Feature::edge(
            id,
            label,
            [point(a, 0.0), point(b, 0.0)],
            PROFILE,
        ));
    }
    features::profile(&mut holes, part);
    holes
}

fn solid_features(solid: &SolidModel) -> Result<Vec<Feature>, String> {
    let mut boundaries = SolidBoundaries::new(solid)?;
    let mut edges: Vec<_> = solid
        .base_edges()?
        .iter()
        .map(|edge| {
            let mut feature = datum_feature(edge, BASE);
            let points = [edge.from_mm, edge.to_mm];
            feature.snaps = boundaries.at(edge.from_mm[2]).edge(points);
            feature
        })
        .chain(
            solid
                .datum_edges()
                .iter()
                .map(|edge| datum_feature(edge, DESIGN)),
        )
        .collect();
    edges.extend(solid.surface_locators().map(|(id, anchor)| Feature {
        id: id.to_owned(),
        label: id.to_owned(),
        geometry: Geometry::Standalone {
            kind: "surface_locator",
            anchor,
            outlines: Vec::new(),
            pickable: true,
            source: DESIGN,
            operation_index: None,
        },
        dimensions: Vec::new(),
        snaps: Snaps::locator(anchor),
    }));
    edges.extend(solid.surface_paths()?.into_iter().map(|path| {
        let label = if path.kind == "surface_trim" {
            "Trim edge"
        } else {
            "Section curve"
        };
        let anchor = path.points_mm[path.points_mm.len() / 2];
        let snaps = Snaps::surface_curve(&path.points_mm, label);
        Feature {
            id: path.id.to_owned(),
            label: path.id.to_owned(),
            geometry: Geometry::Standalone {
                kind: path.kind,
                anchor,
                outlines: vec![path.points_mm],
                pickable: true,
                source: DESIGN,
                operation_index: None,
            },
            dimensions: Vec::new(),
            snaps,
        }
    }));
    let mut bores: Vec<_> = solid
        .bores()
        .map(|bore| BoreMeasurements {
            bore,
            opening: None,
            nearest: None,
            outer: None,
            interrupted: false,
        })
        .collect();
    if bores.is_empty() {
        let mut result = edges;
        features::solid(&mut result, solid, &mut boundaries)?;
        return Ok(result);
    }

    let [low, high] = solid.height_range();
    for [lower, upper] in solid.section_intervals(low, high)? {
        let height = lower.midpoint(upper);
        let active = |measurements: &BoreMeasurements| {
            let [begin, end] = measurements.bore.z_mm;
            height >= begin && height <= end
        };
        if !bores.iter().any(active) {
            continue;
        }

        let rings = solid.section(height);
        for measurements in bores.iter_mut().filter(|measurements| active(measurements)) {
            measurements.sample(&rings, height, upper);
        }
    }

    let mut result = Vec::new();
    for bore in bores {
        if let Some(feature) = bore.feature(&edges, &mut boundaries) {
            result.push(feature);
        }
    }
    result.extend(edges);
    features::solid(&mut result, solid, &mut boundaries)?;
    Ok(result)
}

impl BoreMeasurements {
    fn sample(&mut self, rings: &[Vec<Vec2>], height: f64, upper: f64) {
        let [x, y] = self.bore.center_mm;
        let center = Vec2::new(x, y);
        let Some(index) = realized_bore_ring(rings, &self.bore) else {
            let center_inside = rings
                .iter()
                .filter(|ring| ring_contains(ring, center))
                .count()
                % 2
                == 1;
            let rim_interrupted = rings
                .iter()
                .filter_map(|ring| nearest_to_contour(ring, center, height))
                .any(|nearest| nearest.distance <= self.bore.diameter_mm / 2.0 + CLIP_TOLERANCE_MM);
            self.interrupted |= center_inside || rim_interrupted;
            return;
        };

        let outline = &rings[index];
        let mut outer_ring = None;
        let mut outer_distance = None;
        for (other, ring) in rings.iter().enumerate() {
            if index == other {
                continue;
            }

            if let Some(closest) = closest_contours(outline, ring, height) {
                keep_nearer(&mut self.nearest, closest);
                if ring_contains(ring, center) && keep_nearer(&mut outer_distance, closest) {
                    outer_ring = Some(ring);
                }
            }
        }

        if let Some(outer) = outer_distance {
            keep_nearer(&mut self.outer, outer);
        }
        self.opening = Some(BoreOpening {
            height: upper,
            outline: outline.clone(),
            outer: outer_ring.cloned().unwrap_or_default(),
        });
    }

    fn feature(self, edges: &[Feature], boundaries: &mut SolidBoundaries<'_>) -> Option<Feature> {
        let opening = self.opening?;
        let [x, y] = self.bore.center_mm;
        let center = [x, y, opening.height];
        let radius = self.bore.diameter_mm / 2.0;
        let label = self.bore.id.replace('-', " ");
        let mut outline: Vec<_> = opening
            .outline
            .iter()
            .map(|&vertex| point(vertex, opening.height))
            .collect();
        outline.extend(outline.first().copied());
        let snaps = if boundaries.at(opening.height).complete_path(&outline) {
            Snaps::circle(center, radius, &outline, true)
        } else {
            Snaps::default()
        };
        let mut feature = Feature::hole(self.bore.id, label, center, radius, outline, SECTION);
        feature.snaps = snaps;
        for axis in 0..2 {
            if let Some(datums) = &self.bore.datum_refs {
                let id = if axis == 0 { &datums.x } else { &datums.y };
                let edge = edges
                    .iter()
                    .find(|edge| edge.id == *id)
                    .expect("datum references were validated");
                let Geometry::Edge { points } = edge.geometry else {
                    unreachable!()
                };
                let mut target = center;
                target[axis] = points[0][axis];
                target[2] = points[0][2];
                let source = edge.dimensions[0].source;
                feature
                    .dimensions
                    .push(offset_dimension(center, target, axis, source, Some(id)));
                continue;
            }

            if let Some((target, _)) = contour_offset(&opening.outer, center, axis) {
                let reference = matching_base_edge(edges, target, axis);
                feature
                    .dimensions
                    .push(offset_dimension(center, target, axis, SECTION, reference));
            }
        }

        if !self.interrupted {
            if let Some(nearest) = self.nearest {
                feature.dimensions.push(Dimension::new(
                    "wall_clearance",
                    "Nearest material clearance",
                    nearest,
                    SECTION,
                ));
            }
            if let Some(outer) = self.outer {
                feature.dimensions.push(Dimension::new(
                    "outer_wall_clearance",
                    "Outer wall clearance",
                    outer,
                    SECTION,
                ));
            }
        }

        Some(feature)
    }
}

fn datum_feature(edge: &DatumEdge, source: &'static str) -> Feature {
    let label = edge.label.as_ref().unwrap_or(&edge.id);
    Feature::edge(
        edge.id.clone(),
        label.clone(),
        [edge.from_mm, edge.to_mm],
        source,
    )
}

fn matching_base_edge(edges: &[Feature], target: Point, axis: usize) -> Option<&str> {
    let perpendicular = 1 - axis;
    for edge in edges {
        let Geometry::Edge { points: [a, b] } = edge.geometry else {
            continue;
        };
        if edge.dimensions[0].source != BASE || a[axis] != b[axis] {
            continue;
        }

        let close = (a[axis] - target[axis]).abs() < CLIP_TOLERANCE_MM;
        let on_segment = (a[perpendicular].min(b[perpendicular])
            ..=a[perpendicular].max(b[perpendicular]))
            .contains(&target[perpendicular]);
        if close && on_segment {
            return Some(&edge.id);
        }
    }
    None
}

impl Feature {
    fn hole(
        id: String,
        label: String,
        center: Point,
        radius: f64,
        outline: Vec<Point>,
        source: &'static str,
    ) -> Self {
        let diameter = SegmentPair::between(
            [center[0] - radius, center[1], center[2]],
            [center[0] + radius, center[1], center[2]],
        );
        let dimensions = vec![Dimension::new(
            "diameter",
            "Bore diameter",
            diameter,
            source,
        )];
        Self {
            id,
            label,
            geometry: Geometry::Hole {
                center,
                radius,
                outline,
            },
            dimensions,
            snaps: Snaps::default(),
        }
    }

    fn edge(id: String, label: String, points: [Point; 2], source: &'static str) -> Self {
        let dimensions = vec![Dimension::new(
            "length",
            "Edge length",
            SegmentPair::between(points[0], points[1]),
            source,
        )];
        Self {
            id,
            label,
            geometry: Geometry::Edge { points },
            dimensions,
            snaps: if source == PROFILE {
                Snaps::edge(points)
            } else {
                Snaps::default()
            },
        }
    }

    fn document(&self) -> Value {
        let (kind, anchor, outline) = match &self.geometry {
            Geometry::Hole {
                center, outline, ..
            } => ("hole", *center, outline.as_slice()),
            Geometry::Edge { points } => (
                "edge",
                std::array::from_fn(|axis| points[0][axis].midpoint(points[1][axis])),
                points.as_slice(),
            ),
            Geometry::Standalone {
                kind,
                anchor,
                outlines,
                pickable,
                source,
                operation_index,
            } => {
                let mut feature = json!({"id":self.id,"label":self.label,"kind":kind,"anchor_mm":anchor,
                    "outline_mm":outlines.first().map(Vec::as_slice).unwrap_or_default(),"dimensions":self.dimensions,"source":source,"pairable":false});
                if outlines.len() > 1 {
                    feature["outlines_mm"] = json!(outlines);
                }
                if !pickable {
                    feature["pickable"] = json!(false);
                }
                if let Some(operation_index) = operation_index {
                    feature["operation_index"] = json!(operation_index);
                }
                return self.snaps.write(feature);
            }
        };
        let feature = json!({"id":self.id,"label":self.label,"kind":kind,"anchor_mm":anchor,"outline_mm":outline,"dimensions":self.dimensions});
        self.snaps.write(feature)
    }
}

impl Dimension {
    fn new(
        kind: &'static str,
        label: &'static str,
        pair: SegmentPair,
        source: &'static str,
    ) -> Self {
        Self {
            kind,
            label,
            value_mm: round(pair.distance),
            from_mm: pair.from.map(round),
            to_mm: pair.to.map(round),
            reference_id: None,
            source,
        }
    }
}

impl SegmentPair {
    fn between(from: Point, to: Point) -> Self {
        let offset = xyz(from) - xyz(to);
        let distance = offset.x.hypot(offset.y).hypot(offset.z);
        Self { from, to, distance }
    }
}

fn offset_dimension(
    center: Point,
    target: Point,
    axis: usize,
    source: &'static str,
    id: Option<&str>,
) -> Dimension {
    let from = [center[0], center[1], target[2]];
    let (kind, label) = [
        ("center_offset_x", "Hole center offset X"),
        ("center_offset_y", "Hole center offset Y"),
    ][axis];
    let mut dimension = Dimension::new(kind, label, SegmentPair::between(from, target), source);
    dimension.reference_id = id.map(str::to_owned);
    dimension
}

fn contour_offset(contour: &[Vec2], center: Point, axis: usize) -> Option<(Point, usize)> {
    let perpendicular = 1 - axis;
    let mut nearest: Option<(Point, usize)> = None;
    for (index, (a, b)) in segments(contour).enumerate() {
        let [a, b] = [[a.x, a.y], [b.x, b.y]];
        let coordinate = center[perpendicular];
        let low = a[perpendicular].min(b[perpendicular]);
        let high = a[perpendicular].max(b[perpendicular]);
        if coordinate < low || coordinate > high {
            continue;
        }

        let mut target = center;
        target[axis] = if high == low {
            center[axis].clamp(a[axis].min(b[axis]), a[axis].max(b[axis]))
        } else {
            let fraction = (coordinate - a[perpendicular]) / (b[perpendicular] - a[perpendicular]);
            a[axis] + fraction * (b[axis] - a[axis])
        };

        let distance = (center[axis] - target[axis]).abs();
        let closer = nearest.is_none_or(|(old, _)| distance < (center[axis] - old[axis]).abs());
        if closer {
            nearest = Some((target, index));
        }
    }
    nearest
}

fn hole_edge_clearance(center: Point, radius: f64, edge: [Point; 2]) -> Dimension {
    let [a, b] = edge.map(xy);
    let origin = xy(center);
    let closest = closest_on_segment(origin, a, b);
    let direction = closest - origin;
    let distance = direction.x.hypot(direction.y);
    let span = b - a;
    let length = span.x.hypot(span.y);
    let offset = closest - a;
    let fraction = if length > 0.0 {
        offset.x.hypot(offset.y) / length
    } else {
        0.0
    };
    let height = edge[0][2] + fraction * (edge[1][2] - edge[0][2]);
    let from = if distance > radius {
        nominal_rim(origin, radius, closest)
    } else {
        closest
    };
    Dimension::new(
        "hole_edge_clearance",
        "Hole-to-edge clearance (XY)",
        SegmentPair::between(point(from, height), point(closest, height)),
        "projected_xy",
    )
}

fn closest_segments([a, b]: [Point; 2], [c, d]: [Point; 2]) -> SegmentPair {
    let mut best = [
        SegmentPair::between(a, nearest_on_segment(a, c, d)),
        SegmentPair::between(b, nearest_on_segment(b, c, d)),
        SegmentPair::between(nearest_on_segment(c, a, b), c),
        SegmentPair::between(nearest_on_segment(d, a, b), d),
    ]
    .into_iter()
    .min_by(|first, second| first.distance.total_cmp(&second.distance))
    .unwrap();

    let first = xyz(b) - xyz(a);
    let second = xyz(d) - xyz(c);
    let normal = cross(first, second);
    let denominator = dot(normal, normal);
    if denominator == 0.0 {
        return best;
    }

    let offset = xyz(c) - xyz(a);
    let first_t = dot(cross(offset, second), normal) / denominator;
    let second_t = dot(cross(offset, first), normal) / denominator;
    if (0.0..=1.0).contains(&first_t) && (0.0..=1.0).contains(&second_t) {
        let from = xyz(a) + first * first_t;
        let to = xyz(c) + second * second_t;
        let interior = SegmentPair::between([from.x, from.y, from.z], [to.x, to.y, to.z]);
        if interior.distance < best.distance {
            best = interior;
        }
    }
    best
}

fn nearest_on_segment(point: Point, start: Point, end: Point) -> Point {
    let edge = xyz(end) - xyz(start);
    let distance_sq = dot(edge, edge);
    if distance_sq == 0.0 {
        return start;
    }

    let offset = xyz(point) - xyz(start);
    let t = (dot(offset, edge) / distance_sq).clamp(0.0, 1.0);
    let nearest = xyz(start) + edge * t;
    [nearest.x, nearest.y, nearest.z]
}

fn closest_contours(first: &[Vec2], second: &[Vec2], height: f64) -> Option<SegmentPair> {
    let mut best = None;
    for a in first {
        if let Some(pair) = nearest_to_contour(second, *a, height) {
            keep_nearer(&mut best, pair);
        }
    }
    for b in second {
        if let Some(pair) = nearest_to_contour(first, *b, height) {
            keep_nearer(&mut best, SegmentPair::between(pair.to, pair.from));
        }
    }
    best
}

fn nearest_to_contour(contour: &[Vec2], origin: Vec2, height: f64) -> Option<SegmentPair> {
    segments(contour)
        .map(|(a, b)| {
            let nearest = closest_on_segment(origin, a, b);
            SegmentPair::between(point(origin, height), point(nearest, height))
        })
        .min_by(|a, b| a.distance.total_cmp(&b.distance))
}

fn keep_nearer(nearest: &mut Option<SegmentPair>, candidate: SegmentPair) -> bool {
    let replace = nearest.is_none_or(|old| candidate.distance < old.distance);
    if replace {
        *nearest = Some(candidate);
    }
    replace
}

fn segments(contour: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    contour
        .iter()
        .copied()
        .zip(contour.iter().copied().cycle().skip(1))
}

fn nominal_rim(center: Vec2, radius: f64, target: Vec2) -> Vec2 {
    let direction = target - center;
    let distance = direction.x.hypot(direction.y);
    if distance == 0.0 {
        return center;
    }
    center + direction * (radius / distance)
}

fn circle(center: Point, radius: f64) -> Vec<Point> {
    (0..=CYLINDER_SIDES)
        .map(|index| {
            let angle = f64::from(index) * std::f64::consts::TAU / f64::from(CYLINDER_SIDES);
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
                center[2],
            ]
        })
        .collect()
}

fn point(value: Vec2, height: f64) -> Point {
    [value.x, value.y, height]
}

fn xy([x, y, _]: Point) -> Vec2 {
    Vec2::new(x, y)
}

fn xyz([x, y, z]: Point) -> Vec3 {
    Vec3::new(x, y, z)
}

fn round(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}
