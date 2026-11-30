use super::snaps::{Snaps, SolidBoundaries};
use super::{
    BASE, CLIP_TOLERANCE_MM, Dimension, Feature, Geometry, Point, SECTION, SegmentPair, circle,
    point, segments, xy,
};
use crate::fastener::{closest_on_segment, ring_contains};
use crate::model::{Part, mm};
use crate::solid::{CornerArcSource, CylinderSource, SolidModel};
use manifold_rust::linalg::Vec2;
use std::collections::BTreeSet;

struct Section {
    interval: [f64; 2],
    rings: Vec<Vec<Vec2>>,
}

pub(super) fn profile(features: &mut Vec<Feature>, part: &Part) {
    let bounds = part.bounds_3d().map(|point| point.map(mm));
    features.push(bounds_feature(
        "part-bounds".into(),
        "Part bounds".into(),
        "part",
        "part_bounds",
        bounds,
    ));
    for (index, component) in part.components().iter().enumerate() {
        let id = format!("component-{}", index + 1);
        let bounds = [component.min, component.max].map(|point| point.map(mm));
        features.push(bounds_feature(
            id,
            component.name.clone(),
            "component",
            "component_bounds",
            bounds,
        ));
    }
}

pub(super) fn solid(
    features: &mut Vec<Feature>,
    solid: &SolidModel,
    boundaries: &mut SolidBoundaries<'_>,
) -> Result<(), String> {
    let cylinders = solid.cylinder_sources();
    let mut ids: BTreeSet<_> = features.iter().map(|feature| feature.id.clone()).collect();
    ids.extend(solid.bores().map(|bore| bore.id));
    ids.extend(cylinders.iter().filter_map(|cylinder| cylinder.id.clone()));
    let id = generated_id(&mut ids, "part-bounds");
    features.push(bounds_feature(
        id,
        "Part bounds".into(),
        "part",
        "part_bounds",
        solid.bounds_mm(),
    ));
    if let Some(height) = solid.box_base_bottom()? {
        let boundary = boundaries.at(height);
        for edge in solid.base_edges()? {
            let points = [edge.from_mm, edge.to_mm].map(|[x, y, _]| [x, y, height]);
            for (index, run) in boundary.lower_edge_runs(points).enumerate() {
                let preferred = if index == 0 {
                    format!("{}-bottom", edge.id)
                } else {
                    format!("{}-bottom-run-{}", edge.id, index + 1)
                };
                let id = generated_id(&mut ids, &preferred);
                let label = format!("{} (lower)", edge.label.as_deref().unwrap_or(&edge.id));
                let mut feature = Feature::edge(id, label, run, SECTION);
                feature.snaps = Snaps::edge(run);
                features.push(feature);
            }
        }
    }
    for (index, arc) in solid.corner_arcs().into_iter().enumerate() {
        let preferred = format!("base-arc-{}", index + 1);
        let id = generated_id(&mut ids, &preferred);
        features.push(arc_feature(id, index, arc, boundaries));
    }
    if cylinders.is_empty() {
        return Ok(());
    }

    let [low, high] = solid.height_range();
    let intervals = solid.section_intervals(low, high)?;
    let sections: Vec<_> = intervals
        .into_iter()
        .map(|interval| {
            let rings = solid.section(interval[0].midpoint(interval[1]));
            Section { interval, rings }
        })
        .collect();

    let mut bosses = Vec::new();
    for cylinder in cylinders {
        let origin = Vec2::new(cylinder.center_mm[0], cylinder.center_mm[1]);
        let rim: Vec<_> = circle(point(origin, 0.0), cylinder.diameter_mm / 2.0)
            .into_iter()
            .map(xy)
            .collect();
        let rim = &rim[..rim.len() - 1];
        let sections_on_cylinder: Vec<_> = sections
            .iter()
            .map(|section| {
                let height = section.interval[0].midpoint(section.interval[1]);
                height >= cylinder.z_mm[0]
                    && height <= cylinder.z_mm[1]
                    && intact_rim(&section.rings, rim, origin)
            })
            .collect();

        if let Some(operation_index) = cylinder.operation_index {
            let Some(span) = exposed_span(&sections, &sections_on_cylinder, rim, origin) else {
                continue;
            };
            let identity = (cylinder.center_mm, cylinder.diameter_mm, span);
            if bosses.contains(&identity) {
                continue;
            }

            bosses.push(identity);
            let preferred = format!("boss-{operation_index}");
            let id = cylinder
                .id
                .clone()
                .unwrap_or_else(|| generated_id(&mut ids, &preferred));
            features.push(cylinder_feature(
                id, &cylinder, span, "boss", SECTION, boundaries,
            ));
        } else if can_measure_base(&sections, &sections_on_cylinder, cylinder.z_mm) {
            let id = generated_id(&mut ids, "base-cylinder");
            features.push(cylinder_feature(
                id,
                &cylinder,
                cylinder.z_mm,
                "cylinder",
                "cylindrical_base",
                boundaries,
            ));
        }
    }

    Ok(())
}

fn generated_id(ids: &mut BTreeSet<String>, preferred: &str) -> String {
    let mut id = preferred.to_owned();
    for suffix in 2.. {
        if ids.insert(id.clone()) {
            return id;
        }
        id = format!("{preferred}-{suffix}");
    }
    unreachable!()
}

fn bounds_feature(
    id: String,
    label: String,
    kind: &'static str,
    source: &'static str,
    [min, max]: [Point; 2],
) -> Feature {
    let loop_at = |height| {
        vec![
            [min[0], min[1], height],
            [max[0], min[1], height],
            [max[0], max[1], height],
            [min[0], max[1], height],
            [min[0], min[1], height],
        ]
    };
    let top = loop_at(max[2]);
    let bottom = loop_at(min[2]);
    let mut outlines = vec![top, bottom];
    for index in 0..4 {
        let line = vec![outlines[0][index], outlines[1][index]];
        outlines.push(line);
    }

    let anchor = std::array::from_fn(|axis| min[axis].midpoint(max[axis]));
    let mut dimensions = Vec::new();
    for (axis, (dimension_kind, dimension_label)) in [
        ("overall_x", "Overall width (X)"),
        ("overall_y", "Overall depth (Y)"),
        ("overall_z", "Overall height (Z)"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut from = min;
        let mut to = min;
        if axis < 2 {
            from[2] = max[2];
            to[2] = max[2];
        }
        to[axis] = max[axis];
        dimensions.push(Dimension::new(
            dimension_kind,
            dimension_label,
            SegmentPair::between(from, to),
            source,
        ));
    }
    let snaps = if kind == "component" {
        Snaps::component(&outlines)
    } else {
        Snaps::default()
    };
    let geometry = Geometry::Standalone {
        kind,
        anchor,
        outlines,
        pickable: kind != "part",
        source,
        operation_index: None,
    };
    Feature {
        id,
        label,
        geometry,
        dimensions,
        snaps,
    }
}

fn arc_feature(
    id: String,
    index: usize,
    arc: CornerArcSource,
    boundaries: &mut SolidBoundaries<'_>,
) -> Feature {
    let outline: Vec<_> = (0..8)
        .map(|sample| {
            let angle = (arc.start_deg + f64::from(sample) * 90.0 / 7.0).to_radians();
            let (sin, cos) = angle.sin_cos();
            let [x, y, z] = arc.center_mm;
            [x + arc.radius_mm * cos, y + arc.radius_mm * sin, z]
        })
        .collect();
    let anchor = outline[3];
    let snaps = if boundaries.at(arc.center_mm[2]).complete_path(&outline) {
        let angle = (arc.start_deg + 45.0).to_radians();
        let (sin, cos) = angle.sin_cos();
        let [x, y, z] = arc.center_mm;
        let midpoint = [x + arc.radius_mm * cos, y + arc.radius_mm * sin, z];
        Snaps::rounded_corner(&outline, midpoint)
    } else {
        Snaps::default()
    };
    let dimension = Dimension::new(
        "radius",
        "Nominal base corner radius",
        SegmentPair::between(arc.center_mm, anchor),
        BASE,
    );
    let geometry = Geometry::Standalone {
        kind: "arc",
        anchor,
        outlines: vec![outline],
        pickable: true,
        source: BASE,
        operation_index: None,
    };
    Feature {
        id,
        label: format!("Base corner {}", index + 1),
        geometry,
        dimensions: vec![dimension],
        snaps,
    }
}

fn cylinder_feature(
    id: String,
    cylinder: &CylinderSource,
    [lower, upper]: [f64; 2],
    kind: &'static str,
    source: &'static str,
    boundaries: &mut SolidBoundaries<'_>,
) -> Feature {
    let [x, y] = cylinder.center_mm;
    let radius = cylinder.diameter_mm / 2.0;
    let anchor = [x, y, upper];
    let mut outlines = vec![circle(anchor, radius), circle([x, y, lower], radius)];
    let snaps = if boundaries.at(upper).complete_path(&outlines[0]) {
        Snaps::circle(anchor, radius, &outlines[0], false)
    } else {
        Snaps::default()
    };
    for [x, y] in [
        [x + radius, y],
        [x - radius, y],
        [x, y + radius],
        [x, y - radius],
    ] {
        outlines.push(vec![[x, y, lower], [x, y, upper]]);
    }

    let diameter = Dimension::new(
        "diameter",
        "Outer diameter",
        SegmentPair::between([x - radius, y, upper], [x + radius, y, upper]),
        source,
    );
    let [height_kind, height_label] = if kind == "boss" {
        ["exposed_height", "Exposed height"]
    } else {
        ["height", "Height"]
    };
    let height = Dimension::new(
        height_kind,
        height_label,
        SegmentPair::between([x + radius, y, lower], [x + radius, y, upper]),
        source,
    );
    let geometry = Geometry::Standalone {
        kind,
        anchor,
        outlines,
        pickable: true,
        source,
        operation_index: cylinder.operation_index,
    };
    let label = if kind == "boss" {
        id.replace('-', " ")
    } else {
        "Cylindrical base".into()
    };
    let dimensions = if kind == "boss" {
        vec![height, diameter]
    } else {
        vec![diameter, height]
    };
    Feature {
        id,
        label,
        geometry,
        dimensions,
        snaps,
    }
}

fn can_measure_base(sections: &[Section], intact: &[bool], [lower, upper]: [f64; 2]) -> bool {
    let mut bottom = None;
    let mut top = None;
    for (section, confirmed) in sections.iter().zip(intact) {
        let [start, end] = section.interval;
        if end <= lower || start >= upper {
            continue;
        }
        if !confirmed {
            return false;
        }

        bottom.get_or_insert(start);
        top = Some(end);
    }

    bottom == Some(lower) && top == Some(upper)
}

fn exposed_span(
    sections: &[Section],
    intact: &[bool],
    rim: &[Vec2],
    origin: Vec2,
) -> Option<[f64; 2]> {
    let mut current_start = None;
    let mut result = None;
    for (index, active) in intact.iter().copied().chain([false]).enumerate() {
        if active {
            current_start.get_or_insert(index);
            continue;
        }
        let Some(start) = current_start.take() else {
            continue;
        };
        let Some(below) = start.checked_sub(1).and_then(|index| sections.get(index)) else {
            continue;
        };

        let supported = material_along_rim(&below.rings, rim, origin, 1.0, true);
        let upper_open = sections
            .get(index)
            .is_none_or(|above| material_along_rim(&above.rings, rim, origin, -1.0, false));
        if supported && upper_open {
            result = Some([sections[start].interval[0], sections[index - 1].interval[1]]);
        }
    }
    result
}

fn intact_rim(rings: &[Vec<Vec2>], expected: &[Vec2], center: Vec2) -> bool {
    let matching_ring = rings.iter().any(|ring| {
        let possible = ring_contains(ring, center)
            && ring
                .iter()
                .copied()
                .all(|point| on_contour(expected, point));
        possible
            && expected
                .iter()
                .copied()
                .all(|point| on_contour(ring, point))
    });
    matching_ring
        && material_along_rim(rings, expected, center, -1.0, true)
        && material_along_rim(rings, expected, center, 1.0, false)
}

fn on_contour(contour: &[Vec2], point: Vec2) -> bool {
    segments(contour).any(|(a, b)| {
        let difference = closest_on_segment(point, a, b) - point;
        difference.x.hypot(difference.y) <= CLIP_TOLERANCE_MM
    })
}

fn material_along_rim(
    rings: &[Vec<Vec2>],
    rim: &[Vec2],
    center: Vec2,
    side: f64,
    expected: bool,
) -> bool {
    let witness: Vec<_> = rim
        .iter()
        .map(|&vertex| {
            let direction = vertex - center;
            let radius = direction.x.hypot(direction.y);
            let offset = CLIP_TOLERANCE_MM.min(radius * 0.001) * side;
            vertex + direction * (offset / radius)
        })
        .collect();
    let inside_material = rings
        .iter()
        .filter(|ring| ring_contains(ring, witness[0]))
        .count()
        % 2
        == 1;
    if inside_material != expected {
        return false;
    }

    !rings
        .iter()
        .flat_map(|ring| segments(ring))
        .any(|(a, b)| segments(&witness).any(|(c, d)| segments_cross(a, b, c, d)))
}

fn segments_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let turn = |origin: Vec2, end: Vec2, other: Vec2| {
        let first = end - origin;
        let second = other - origin;
        first.x * second.y - first.y * second.x
    };
    let [s, t] = [turn(a, b, c), turn(a, b, d)];
    let [u, v] = [turn(c, d, a), turn(c, d, b)];
    (s < 0.0) != (t < 0.0) && (u < 0.0) != (v < 0.0)
}
