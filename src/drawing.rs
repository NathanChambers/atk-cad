use crate::model::{Part, Point, mm};
use std::collections::BTreeMap;
use std::fmt::Write;

type SheetPoint = [f64; 2];

pub(crate) fn export(part: &Part) -> String {
    let mut sheet = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="297mm" height="210mm" viewBox="0 0 297 210">
<style>
text{font-family:Arial,sans-serif;fill:#111;font-size:3px}
.object{fill:none;stroke:#111;stroke-width:.45;stroke-linejoin:round}
.hidden{stroke:#555;stroke-width:.24;stroke-dasharray:2 1.4}
.fine,.dimension,.dimension-start{fill:none;stroke:#111;stroke-width:.18}
.dimension-start{marker-start:url(#arrow)}
.dimension{marker-start:url(#arrow);marker-end:url(#arrow)}
.label{font-size:2.6px}
.title{font-size:3.8px;font-weight:bold}
</style>
<defs><marker id="arrow" markerWidth="2.4" markerHeight="1.4" refX="2.4" refY=".7" orient="auto-start-reverse" markerUnits="userSpaceOnUse"><path d="M2.4 .7 0 0 0 1.4Z"/></marker></defs>
<rect width="297" height="210" fill="white"/>
<rect x="8" y="8" width="281" height="194" class="fine"/>
<path d="M8 178H289 M227 8V178" class="fine"/>
"#,
    );

    let [min, max] = part.bounds();
    let width = mm(max[0] - min[0]);
    let depth = mm(max[1] - min[1]);
    let height = mm(part.height());
    let limit = (158.0 / (width + depth)).min(98.0 / (height + depth));
    let scale = standard_scale(limit);
    let width_on_sheet = width * scale;
    let depth_on_sheet = depth * scale;
    let height_on_sheet = height * scale;
    let front = [32.0, 151.0];
    let top = [front[0], front[1] - height_on_sheet - 33.0];
    let right = [front[0] + width_on_sheet + 32.0, front[1]];

    let points: Vec<_> = part
        .profile()
        .iter()
        .map(|&[x, y]| {
            [
                top[0] + mm(x - min[0]) * scale,
                top[1] - mm(y - min[1]) * scale,
            ]
        })
        .collect();
    let coordinates: Vec<_> = points
        .iter()
        .map(|&[x, y]| format!("{x:.8},{y:.8}"))
        .collect();
    writeln!(
        sheet,
        "<polygon class=\"object\" points=\"{}\"/>",
        coordinates.join(" ")
    )
    .unwrap();
    for hole in part.holes() {
        let x = top[0] + mm(hole.center[0] - min[0]) * scale;
        let y = top[1] - mm(hole.center[1] - min[1]) * scale;
        let radius = mm(hole.diameter) * scale / 2.0;
        writeln!(
            sheet,
            "<circle class=\"object\" cx=\"{x:.8}\" cy=\"{y:.8}\" r=\"{radius:.8}\"/>"
        )
        .unwrap();
        for direction in [-1.0, 1.0] {
            let front_x = front[0] + mm(hole.center[0] - min[0]) * scale + direction * radius;
            let right_x = right[0] + mm(hole.center[1] - min[1]) * scale + direction * radius;
            line(
                &mut sheet,
                "hidden",
                [front_x, front[1]],
                [front_x, front[1] - height_on_sheet],
            );
            line(
                &mut sheet,
                "hidden",
                [right_x, right[1]],
                [right_x, right[1] - height_on_sheet],
            );
        }
    }
    vertex_labels(&mut sheet, &points, top[1] + 5.0);

    elevation(
        &mut sheet,
        front,
        [width_on_sheet, height_on_sheet],
        scale,
        min[0],
        projected_edges(part.profile(), 0, false),
    );
    elevation(
        &mut sheet,
        right,
        [depth_on_sheet, height_on_sheet],
        scale,
        min[1],
        projected_edges(part.profile(), 1, true),
    );

    horizontal_dimension(&mut sheet, front, width_on_sheet, width);
    horizontal_dimension(&mut sheet, right, depth_on_sheet, depth);
    vertical_dimension(&mut sheet, front, height_on_sheet, height);

    label(
        &mut sheet,
        [top[0] + width_on_sheet / 2.0, top[1] + 10.0],
        "middle",
        "",
        "TOP",
    );
    label(
        &mut sheet,
        [front[0] + width_on_sheet / 2.0, 174.0],
        "middle",
        "",
        "FRONT",
    );
    label(
        &mut sheet,
        [right[0] + depth_on_sheet / 2.0, 174.0],
        "middle",
        "",
        "RIGHT",
    );

    label(
        &mut sheet,
        [232.0, 17.0],
        "start",
        "",
        "PROFILE COORDINATES",
    );
    label(&mut sheet, [232.0, 25.0], "start", "", "Vertex");
    label(&mut sheet, [261.0, 25.0], "end", "", "X");
    label(&mut sheet, [283.0, 25.0], "end", "", "Y");
    line(&mut sheet, "fine", [232.0, 27.0], [283.0, 27.0]);
    for (index, &[x, y]) in part.profile().iter().enumerate() {
        let row = 33.0 + index as f64 * 5.1;
        label(
            &mut sheet,
            [232.0, row],
            "start",
            "",
            &(index + 1).to_string(),
        );
        label(&mut sheet, [261.0, row], "end", "", &mm(x).to_string());
        label(&mut sheet, [283.0, row], "end", "", &mm(y).to_string());
    }

    let title = part
        .name()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    label(&mut sheet, [14.0, 188.5], "start", "title", &title);
    let drawing_subject = if part.solid_count() > 1 {
        "BASE PROFILE AND HOLES"
    } else {
        "EXTRUDED PART"
    };
    label(&mut sheet, [14.0, 196.5], "start", "", drawing_subject);
    let scale_label = if scale >= 1.0 {
        format!("{scale:.0}:1")
    } else {
        format!("1:{:.0}", 1.0 / scale)
    };
    label(
        &mut sheet,
        [193.0, 188.5],
        "start",
        "",
        &format!("SCALE {scale_label}"),
    );
    label(&mut sheet, [193.0, 196.5], "start", "", "DIMENSIONS IN mm");
    label(
        &mut sheet,
        [232.0, 188.5],
        "start",
        "",
        "THIRD-ANGLE PROJECTION",
    );
    label(
        &mut sheet,
        [232.0, 196.5],
        "start",
        "",
        "A4  |  SHEET 1 OF 1",
    );
    sheet.push_str("</svg>\n");
    sheet
}

fn standard_scale(limit: f64) -> f64 {
    let mut multiplier = 0.000001;
    loop {
        for divisor in [1.0, 2.0, 5.0] {
            let scale = 1.0 / (divisor * multiplier);
            if scale <= limit {
                return scale;
            }
        }

        multiplier *= 10.0;
    }
}

fn vertex_labels(sheet: &mut String, vertices: &[SheetPoint], bottom: f64) {
    let mut labels: Vec<SheetPoint> = Vec::with_capacity(vertices.len());
    for &[x, y] in vertices {
        let available = |candidate: SheetPoint| {
            let occupied = labels.iter().any(|&[lx, ly]| {
                (lx - candidate[0]).abs() < 5.8 && (ly - candidate[1]).abs() < 3.6
            });
            let over_edge = vertices
                .iter()
                .zip(vertices.iter().cycle().skip(1))
                .any(|(&start, &end)| distance_to_segment(candidate, start, end) < 2.7);
            (12.0..=bottom).contains(&candidate[1]) && !occupied && !over_edge
        };

        let mut target = None;
        'positions: for distance in [4.0, 7.0, 10.0, 13.0, 16.0] {
            for [dx, dy] in [
                [1.0, -1.0],
                [-1.0, -1.0],
                [1.0, 1.0],
                [-1.0, 1.0],
                [0.0, -1.0],
                [1.0, 0.0],
                [-1.0, 0.0],
                [0.0, 1.0],
            ] {
                let candidate = [x + dx * distance, y + dy * distance];
                if available(candidate) {
                    target = Some(candidate);
                    break 'positions;
                }
            }
        }

        let target = target.unwrap_or_else(|| {
            let slots = annotation_grid(bottom);
            slots
                .filter(|&slot| available(slot))
                .min_by(|a, b| {
                    let distance = |point: &SheetPoint| (point[0] - x).hypot(point[1] - y);
                    distance(a).total_cmp(&distance(b))
                })
                .unwrap_or([x + 4.0, y - 4.0])
        });

        labels.push(target);
        line(sheet, "fine", [x, y], target);
    }

    for (index, target) in labels.into_iter().enumerate() {
        label(
            sheet,
            [target[0], target[1] + 0.9],
            "middle",
            "label",
            &(index + 1).to_string(),
        );
    }
}

fn annotation_grid(bottom: f64) -> impl Iterator<Item = SheetPoint> {
    (12..=bottom as usize)
        .step_by(4)
        .flat_map(|y| (15..=219).step_by(6).map(move |x| [x as f64, y as f64]))
}

fn distance_to_segment([x, y]: SheetPoint, [sx, sy]: SheetPoint, [ex, ey]: SheetPoint) -> f64 {
    let [dx, dy] = [ex - sx, ey - sy];
    let offset = ((x - sx) * dx + (y - sy) * dy) / (dx * dx + dy * dy);
    let offset = offset.clamp(0.0, 1.0);
    (x - sx - offset * dx).hypot(y - sy - offset * dy)
}

fn projected_edges(profile: &[Point], axis: usize, from_positive: bool) -> BTreeMap<i64, bool> {
    let mut edges = BTreeMap::new();
    let depth_axis = 1 - axis;
    let direction = if from_positive { 1 } else { -1 };
    for &vertex in profile {
        let coordinate = vertex[axis];
        let depth = vertex[depth_axis];
        let occluded = profile
            .iter()
            .zip(profile.iter().cycle().skip(1))
            .any(|(&a, &b)| {
                let (a, b) = if a[axis] <= b[axis] { (a, b) } else { (b, a) };
                if coordinate < a[axis] || coordinate > b[axis] {
                    return false;
                }

                let width = b[axis] - a[axis];
                if width == 0 {
                    return direction * (a[depth_axis] - depth) > 0
                        || direction * (b[depth_axis] - depth) > 0;
                }

                // Compare depth along the viewing ray without rounding the intersection.
                let relative_depth = i128::from(a[depth_axis] - depth)
                    * i128::from(b[axis] - coordinate)
                    + i128::from(b[depth_axis] - depth) * i128::from(coordinate - a[axis]);
                i128::from(direction) * relative_depth > 0
            });

        edges
            .entry(coordinate)
            .and_modify(|visible| *visible |= !occluded)
            .or_insert(!occluded);
    }

    edges
}

fn elevation(
    sheet: &mut String,
    [x, y]: SheetPoint,
    [width, height]: SheetPoint,
    scale: f64,
    min: i64,
    edges: BTreeMap<i64, bool>,
) {
    writeln!(sheet, "<rect class=\"object\" x=\"{x:.8}\" y=\"{:.8}\" width=\"{width:.8}\" height=\"{height:.8}\"/>", y - height).unwrap();
    let count = edges.len();
    for (index, (coordinate, visible)) in edges.into_iter().enumerate() {
        if index == 0 || index + 1 == count {
            continue;
        }

        let position = x + mm(coordinate - min) * scale;
        let class = if visible { "object" } else { "hidden" };
        line(sheet, class, [position, y], [position, y - height]);
    }
}

fn horizontal_dimension(sheet: &mut String, [x, y]: SheetPoint, width: f64, dimension: f64) {
    let end = x + width;
    for edge in [x, end] {
        line(sheet, "fine", [edge, y + 1.0], [edge, y + 9.0]);
    }

    dimension_line(sheet, [x, y + 7.0], [end, y + 7.0]);
    label(
        sheet,
        [x + width / 2.0, y + 5.0],
        "middle",
        "label",
        &dimension.to_string(),
    );
}

fn vertical_dimension(sheet: &mut String, [x, y]: SheetPoint, height: f64, dimension: f64) {
    let top = y - height;
    for edge in [top, y] {
        line(sheet, "fine", [x - 1.0, edge], [x - 9.0, edge]);
    }

    dimension_line(sheet, [x - 7.0, y], [x - 7.0, top]);
    label(
        sheet,
        [x - 9.0, y - height / 2.0 + 0.9],
        "end",
        "label",
        &dimension.to_string(),
    );
}

fn dimension_line(sheet: &mut String, start: SheetPoint, end: SheetPoint) {
    let [dx, dy] = [end[0] - start[0], end[1] - start[1]];
    let length = dx.hypot(dy);
    if length >= 6.0 {
        line(sheet, "dimension", start, end);
        return;
    }

    line(sheet, "fine", start, end);
    let [dx, dy] = [4.0 * dx / length, 4.0 * dy / length];
    line(
        sheet,
        "dimension-start",
        start,
        [start[0] - dx, start[1] - dy],
    );
    line(sheet, "dimension-start", end, [end[0] + dx, end[1] + dy]);
}

fn line(sheet: &mut String, class: &str, [x1, y1]: SheetPoint, [x2, y2]: SheetPoint) {
    writeln!(
        sheet,
        "<line class=\"{class}\" x1=\"{x1:.8}\" y1=\"{y1:.8}\" x2=\"{x2:.8}\" y2=\"{y2:.8}\"/>"
    )
    .unwrap();
}

fn label(sheet: &mut String, [x, y]: SheetPoint, anchor: &str, class: &str, text: &str) {
    if class == "label" {
        let width = text.len() as f64 * 1.5 + 0.8;
        let left = if anchor == "end" {
            x - width
        } else {
            x - width / 2.0
        };
        writeln!(sheet, "<rect x=\"{left:.8}\" y=\"{:.8}\" width=\"{width:.8}\" height=\"3.1\" fill=\"white\"/>", y - 2.4).unwrap();
    }

    writeln!(
        sheet,
        "<text class=\"{class}\" x=\"{x:.8}\" y=\"{y:.8}\" text-anchor=\"{anchor}\">{text}</text>"
    )
    .unwrap();
}
