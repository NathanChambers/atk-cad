use crate::drawing::{escape_text, standard_scale};
use crate::model::micrometres;
use crate::motion::CollisionBody;
use manifold_rust::{
    linalg::{Mat3x4, Vec3, cross, dot},
    types::Polygons,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SectionPlane {
    origin_mm: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
}

#[derive(Serialize)]
pub(crate) struct SectionBody<'a> {
    placement: &'a str,
    name: &'a str,
    axial_bounds_mm: Option<[f64; 2]>,
    radial_bounds_mm: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_axial_offset_mm: Option<f64>,
}

pub(crate) fn export<'a>(
    bodies: &'a [CollisionBody],
    plane: &SectionPlane,
    offsets: &BTreeMap<String, f64>,
) -> Result<(String, Vec<SectionBody<'a>>), String> {
    let transform = plane.transform()?;
    for (placement, &offset) in offsets {
        micrometres(offset)?;
        if !bodies.iter().any(|body| body.geometry().0 == placement) {
            return Err(format!(
                "Unknown exploded section leaf placement '{placement}'"
            ));
        }
    }
    let mut reports = Vec::with_capacity(bodies.len());
    let mut contours = Vec::with_capacity(bodies.len());
    let mut axial = [f64::INFINITY, f64::NEG_INFINITY];
    let mut radial = [0.0_f64, 0.0_f64];
    for body in bodies {
        let (placement, name, rings) = body.section(&transform)?;
        let offset = offsets.get(placement).copied();
        let mut report = SectionBody {
            placement,
            name,
            axial_bounds_mm: None,
            radial_bounds_mm: None,
            display_axial_offset_mm: offset,
        };
        if !rings.is_empty() {
            let mut body_axial = [f64::INFINITY, f64::NEG_INFINITY];
            let mut body_radial = [f64::INFINITY, f64::NEG_INFINITY];
            for point in rings.iter().flatten() {
                extend(&mut body_axial, point.x);
                extend(&mut body_radial, point.y);
            }
            for endpoint in body_axial {
                extend(&mut axial, endpoint + offset.unwrap_or_default());
            }
            for endpoint in body_radial {
                extend(&mut radial, endpoint);
            }
            report.axial_bounds_mm = Some(body_axial);
            report.radial_bounds_mm = Some(body_radial);
        }
        contours.push(rings);
        reports.push(report);
    }

    if !axial[0].is_finite() {
        return Err("Section plane does not intersect any selected bodies".into());
    }

    Ok((draw(&reports, &contours, axial, radial), reports))
}

impl SectionPlane {
    fn transform(&self) -> Result<Mat3x4, String> {
        for coordinate in self.origin_mm {
            micrometres(coordinate)?;
        }

        let axis = unit(self.axis, "axis")?;
        let radial = unit(self.radial, "radial direction")?;
        let normal = cross(axis, radial);
        let normal = unit([normal.x, normal.y, normal.z], "plane normal")?;
        let radial = cross(normal, axis);
        let origin = vector(self.origin_mm);
        Ok(Mat3x4::from_cols(
            Vec3::new(axis.x, radial.x, normal.x),
            Vec3::new(axis.y, radial.y, normal.y),
            Vec3::new(axis.z, radial.z, normal.z),
            Vec3::new(
                -dot(axis, origin),
                -dot(radial, origin),
                -dot(normal, origin),
            ),
        ))
    }
}

fn draw(
    reports: &[SectionBody<'_>],
    contours: &[Polygons],
    axial: [f64; 2],
    radial: [f64; 2],
) -> String {
    const COLOURS: [&str; 6] = [
        "#145da0", "#9b4310", "#2f714f", "#864570", "#694ca1", "#536713",
    ];
    let scale = standard_scale((250.0 / (axial[1] - axial[0])).min(76.0 / (radial[1] - radial[0])));
    let project = |x, y| {
        [
            148.5 + (x - (axial[0] + axial[1]) / 2.0) * scale,
            72.0 - (y - (radial[0] + radial[1]) / 2.0) * scale,
        ]
    };
    let row_height = 12;
    let height = 210.max(132 + reports.len().div_ceil(2) * row_height);
    let exploded = reports
        .iter()
        .any(|body| body.display_axial_offset_mm.is_some());
    let title = if exploded {
        "Exploded assembly section"
    } else {
        "Installed assembly section"
    };
    let note = if exploded {
        "Display offsets shift the contours. Listed bounds remain at the assembled positions."
    } else {
        "Section positions measured from the specified origin."
    };
    let mut sheet = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="297mm" height="{height}mm" viewBox="0 0 297 {height}">
<style>text{{font:3.2px Arial,sans-serif;fill:#111}}.heading{{font-size:5px;font-weight:bold}}.axis{{stroke:#555;stroke-width:.25;stroke-dasharray:4 1 1 1}}</style>
<rect width="297" height="{height}" fill="white"/>
<rect x="8" y="8" width="281" height="{}" fill="none" stroke="#555" stroke-width=".2"/>
<text x="15" y="20" class="heading">{title}</text>
<text x="15" y="27">Scale {scale} mm on sheet per mm. {note}</text>
<text x="15" y="120" class="heading">Sectioned bodies</text>
"##,
        height - 16
    );
    for (index, (rings, report)) in contours.iter().zip(reports).enumerate() {
        let colour = COLOURS[index % COLOURS.len()];
        if !rings.is_empty() {
            let _ = write!(
                sheet,
                "<path fill=\"{colour}\" fill-opacity=\"0.22\" fill-rule=\"evenodd\" stroke=\"{colour}\" stroke-width=\".35\" d=\""
            );
            for ring in rings {
                for (index, point) in ring.iter().enumerate() {
                    let [x, y] = project(
                        point.x + report.display_axial_offset_mm.unwrap_or_default(),
                        point.y,
                    );
                    let command = if index == 0 { 'M' } else { 'L' };
                    let _ = write!(sheet, "{command}{x:.4} {y:.4}");
                }
                sheet.push('Z');
            }
            sheet.push_str("\"/>\n");
        }

        let x = 15 + (index % 2) * 136;
        let y = 128 + (index / 2) * row_height;
        let name = short_label(report.name);
        let placement = short_label(report.placement);
        let details = match (report.axial_bounds_mm, report.radial_bounds_mm) {
            (Some([first, last]), Some([low, high])) => {
                format!("Axial [{first:.3}, {last:.3}] mm · radial [{low:.3}, {high:.3}] mm")
            }
            _ => "Outside the section plane".to_owned(),
        };
        let _ = writeln!(
            sheet,
            "<g><title>{} · {}</title><rect x=\"{x}\" y=\"{}\" width=\"3\" height=\"3\" fill=\"{colour}\"/><text x=\"{}\" y=\"{y}\">{name} · {placement}</text><text x=\"{}\" y=\"{}\">{details}</text></g>",
            escape_text(report.name),
            escape_text(report.placement),
            y - 3,
            x + 5,
            x + 5,
            y + 4,
        );
    }
    let [_, axis_y] = project(0.0, 0.0);
    let _ = writeln!(
        sheet,
        "<line class=\"axis\" x1=\"15\" y1=\"{axis_y:.4}\" x2=\"282\" y2=\"{axis_y:.4}\"/>\n</svg>"
    );
    sheet
}

fn short_label(text: &str) -> String {
    const LIMIT: usize = 29;
    let mut chars = text.chars();
    let mut label: String = chars.by_ref().take(LIMIT).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    escape_text(&label)
}

fn extend(bounds: &mut [f64; 2], point: f64) {
    bounds[0] = bounds[0].min(point);
    bounds[1] = bounds[1].max(point);
}

fn unit(values: [f64; 3], name: &str) -> Result<Vec3, String> {
    let length = values[0].hypot(values[1]).hypot(values[2]);
    if !length.is_finite() || length <= 1e-12 {
        return Err(format!(
            "Section {name} must be finite, nonzero, and define a plane with the other direction"
        ));
    }
    Ok(vector(values.map(|value| value / length)))
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}
