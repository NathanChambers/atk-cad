use super::{CLIP_TOLERANCE_MM, Point, round, segments, xy};
use crate::fastener::closest_on_segment;
use crate::solid::SolidModel;
use manifold_rust::linalg::{Vec2, dot2};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Snaps {
    points: Vec<SnapPoint>,
    paths: Vec<SnapPath>,
}

#[derive(Serialize)]
struct SnapPoint {
    kind: &'static str,
    label: &'static str,
    point_mm: Point,
    #[serde(skip_serializing_if = "Option::is_none")]
    visibility_probe_mm: Option<Point>,
}

#[derive(Serialize)]
struct SnapPath {
    kind: &'static str,
    label: &'static str,
    points_mm: Vec<Point>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    approximate: bool,
}

pub(super) struct SolidBoundaries<'a> {
    solid: &'a SolidModel,
    intervals: Vec<[f64; 2]>,
    saved: BTreeMap<i64, BoundaryAt>,
}

pub(super) struct BoundaryAt {
    below: Vec<Vec<Vec2>>,
    above: Vec<Vec<Vec2>>,
}

impl Snaps {
    pub(super) fn write(&self, mut feature: Value) -> Value {
        if !self.points.is_empty() {
            feature["snap_points"] = json!(self.points);
        }
        if !self.paths.is_empty() {
            feature["snap_paths"] = json!(self.paths);
        }
        feature
    }

    pub(super) fn edge(points: [Point; 2]) -> Self {
        let mut snaps = Self::default();
        snaps.add_edge(points, true);
        snaps
    }

    pub(super) fn locator(point: Point) -> Self {
        let mut snaps = Self::default();
        snaps.add_point("locator", "Surface locator", point, None);
        snaps
    }

    pub(super) fn surface_curve(points: &[Point], label: &'static str) -> Self {
        let mut snaps = Self::default();
        snaps.paths.push(SnapPath {
            kind: "curve",
            label,
            points_mm: points.to_vec(),
            approximate: true,
        });
        snaps
    }

    pub(super) fn rounded_corner(outline: &[Point], nominal_midpoint: Point) -> Self {
        let mut snaps = Self::default();
        snaps.add_point("tangent", "First tangent point", outline[0], None);
        snaps.add_point("tangent", "Second tangent point", outline[7], None);
        let probe = midpoint(outline[3], outline[4]);
        snaps.add_point("midpoint", "Arc midpoint", nominal_midpoint, Some(probe));
        snaps
    }

    pub(super) fn circle(center: Point, radius: f64, outline: &[Point], bore: bool) -> Self {
        let xy_label = if bore {
            "Bore center"
        } else {
            "Cylinder center"
        };
        let rim_labels = ["Rim +X", "Rim +Y", "Rim −X", "Rim −Y"];
        let mut snaps = Self::default();
        let [x, y, z] = center;
        let targets = [
            [x + radius, y, z],
            [x, y + radius, z],
            [x - radius, y, z],
            [x, y - radius, z],
        ];
        let probe = nearest_probe(targets[0], outline);
        snaps.add_point("center", xy_label, center, Some(probe));
        for (label, point) in rim_labels.into_iter().zip(targets) {
            let probe = nearest_probe(point, outline);
            let visible_at = (point.map(round) != probe.map(round)).then_some(probe);
            snaps.add_point("rim", label, point, visible_at);
        }

        snaps
    }

    pub(super) fn component(outlines: &[Vec<Point>]) -> Self {
        let mut snaps = Self::default();
        for outline in &outlines[..2] {
            for &corner in &outline[..4] {
                snaps.add_point("corner", "Box corner", corner, None);
            }
        }
        for outline in outlines {
            for pair in outline.windows(2) {
                snaps.add_edge([pair[0], pair[1]], false);
            }
        }
        snaps
    }

    fn add_edge(&mut self, [start, end]: [Point; 2], endpoints: bool) {
        if endpoints {
            self.add_point("endpoint", "First endpoint", start, None);
            self.add_point("endpoint", "Second endpoint", end, None);
        }
        self.add_point("midpoint", "Edge midpoint", midpoint(start, end), None);
        self.paths.push(SnapPath {
            kind: "edge",
            label: "Straight edge",
            points_mm: vec![start.map(round), end.map(round)],
            approximate: false,
        });
    }

    fn add_point(
        &mut self,
        kind: &'static str,
        label: &'static str,
        point_mm: Point,
        visibility_probe_mm: Option<Point>,
    ) {
        self.points.push(SnapPoint {
            kind,
            label,
            point_mm: point_mm.map(round),
            visibility_probe_mm: visibility_probe_mm.map(|point| point.map(round)),
        });
    }
}

impl<'a> SolidBoundaries<'a> {
    pub(super) fn new(solid: &'a SolidModel) -> Result<Self, String> {
        let [low, high] = solid.height_range();
        let intervals = solid.section_intervals(low, high)?;
        Ok(Self {
            solid,
            intervals,
            saved: BTreeMap::new(),
        })
    }

    pub(super) fn at(&mut self, height: f64) -> &BoundaryAt {
        let key = (height * 1000.0).round() as i64;
        self.saved.entry(key).or_insert_with(|| {
            let section = |axis: usize| {
                let interval = self
                    .intervals
                    .iter()
                    .find(|interval| (interval[axis] - height).abs() < CLIP_TOLERANCE_MM);
                interval
                    .map(|interval| self.solid.section(interval[0].midpoint(interval[1])))
                    .unwrap_or_default()
            };
            BoundaryAt {
                below: section(1),
                above: section(0),
            }
        })
    }
}

impl BoundaryAt {
    pub(super) fn edge(&self, points: [Point; 2]) -> Snaps {
        let mut snaps = Snaps::default();
        for run in Self::edge_runs(points, &self.below, &self.above) {
            snaps.add_edge(run, true);
        }
        snaps
    }

    pub(super) fn lower_edge_runs(&self, points: [Point; 2]) -> impl Iterator<Item = [Point; 2]> {
        Self::edge_runs(points, &self.above, &self.below)
    }

    fn edge_runs(
        points: [Point; 2],
        inside: &[Vec<Vec2>],
        outside: &[Vec<Vec2>],
    ) -> impl Iterator<Item = [Point; 2]> + use<> {
        let [a, b] = points;
        Self::surviving_runs(points, inside, outside)
            .into_iter()
            .map(move |run| {
                run.map(|t| std::array::from_fn(|axis| a[axis] + (b[axis] - a[axis]) * t))
            })
    }

    pub(super) fn complete_path(&self, outline: &[Point]) -> bool {
        outline.len() >= 2
            && outline.windows(2).all(|pair| {
                let points = [pair[0], pair[1]];
                Self::surviving_runs(points, &self.below, &self.above) == vec![[0.0, 1.0]]
            })
    }

    fn surviving_runs(
        [start, end]: [Point; 2],
        inside: &[Vec<Vec2>],
        outside: &[Vec<Vec2>],
    ) -> Vec<[f64; 2]> {
        let [a, b] = [start, end].map(xy);
        let direction = b - a;
        let length = direction.x.hypot(direction.y);
        if length < CLIP_TOLERANCE_MM {
            return Vec::new();
        }

        let tolerance = CLIP_TOLERANCE_MM / length;
        let inside = coincident_runs(inside, a, direction, length, tolerance);
        let outside = coincident_runs(outside, a, direction, length, tolerance);
        let mut visible = Vec::new();
        for [mut start, end] in inside {
            for &[after_start, after_end] in &outside {
                if after_end <= start || after_start >= end {
                    continue;
                }
                if after_start - start > tolerance {
                    visible.push([start, after_start]);
                }
                start = start.max(after_end);
            }
            if end - start > tolerance {
                visible.push([start, end]);
            }
        }
        visible
    }
}

fn coincident_runs(
    rings: &[Vec<Vec2>],
    origin: Vec2,
    direction: Vec2,
    length: f64,
    tolerance: f64,
) -> Vec<[f64; 2]> {
    let cross_track = |point: Vec2| {
        let delta = point - origin;
        (delta.x * direction.y - delta.y * direction.x).abs() / length
    };
    let distance = |point: Vec2| dot2(point - origin, direction) / (length * length);
    let mut runs: Vec<_> = rings
        .iter()
        .flat_map(|ring| segments(ring))
        .filter_map(|(a, b)| {
            if cross_track(a).max(cross_track(b)) > CLIP_TOLERANCE_MM {
                return None;
            }
            let [a, b] = [distance(a), distance(b)];
            let start = a.min(b);
            let end = a.max(b);
            let start = if start <= tolerance { 0.0 } else { start };
            let end = if 1.0 - end <= tolerance { 1.0 } else { end };
            (end - start > tolerance).then_some([start, end])
        })
        .collect();
    runs.sort_by(|a, b| a[0].total_cmp(&b[0]));

    let mut merged: Vec<[f64; 2]> = Vec::new();
    for [start, end] in runs {
        if let Some(last) = merged.last_mut()
            && start <= last[1] + tolerance
        {
            last[1] = last[1].max(end);
        } else {
            merged.push([start, end]);
        }
    }
    merged
}

fn nearest_probe(target: Point, outline: &[Point]) -> Point {
    let target_xy = xy(target);
    let closest = outline
        .windows(2)
        .map(|pair| closest_on_segment(target_xy, xy(pair[0]), xy(pair[1])))
        .min_by(|a, b| {
            let a = *a - target_xy;
            let b = *b - target_xy;
            dot2(a, a).total_cmp(&dot2(b, b))
        })
        .unwrap_or(target_xy);
    [closest.x, closest.y, target[2]]
}

fn midpoint(a: Point, b: Point) -> Point {
    std::array::from_fn(|axis| a[axis].midpoint(b[axis]))
}
