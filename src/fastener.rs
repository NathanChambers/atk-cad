use crate::model::{micrometres, mm};
use crate::parameters::Parameters;
use crate::solid::{Bore, CYLINDER_SIDES, SolidModel};
use crate::storage::{Model, load_model_with_parameters, session_dir};
use manifold_rust::linalg::{Vec2, dot2};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

const CLEARANCE_SOURCE: &str = "https://www.iso.org/standard/4183.html";
const SOCKET_HEAD_SOURCE: &str = "https://www.iso.org/standard/34460.html";
const GEOMETRY_TOLERANCE_MM: f64 = 0.00001;

// ISO 273:1979. Nominal major diameter and fine, medium and coarse clearance holes.
const CLEARANCE: &[(&str, f64, [f64; 3])] = &[
    ("M1", 1.0, [1.1, 1.2, 1.3]),
    ("M1.2", 1.2, [1.3, 1.4, 1.5]),
    ("M1.4", 1.4, [1.5, 1.6, 1.8]),
    ("M1.6", 1.6, [1.7, 1.8, 2.0]),
    ("M1.8", 1.8, [2.0, 2.1, 2.2]),
    ("M2", 2.0, [2.2, 2.4, 2.6]),
    ("M2.5", 2.5, [2.7, 2.9, 3.1]),
    ("M3", 3.0, [3.2, 3.4, 3.6]),
    ("M3.5", 3.5, [3.7, 3.9, 4.2]),
    ("M4", 4.0, [4.3, 4.5, 4.8]),
    ("M4.5", 4.5, [4.8, 5.0, 5.3]),
    ("M5", 5.0, [5.3, 5.5, 5.8]),
    ("M6", 6.0, [6.4, 6.6, 7.0]),
    ("M7", 7.0, [7.4, 7.6, 8.0]),
    ("M8", 8.0, [8.4, 9.0, 10.0]),
    ("M10", 10.0, [10.5, 11.0, 12.0]),
    ("M12", 12.0, [13.0, 13.5, 14.5]),
    ("M14", 14.0, [15.0, 15.5, 16.5]),
    ("M16", 16.0, [17.0, 17.5, 18.5]),
    ("M18", 18.0, [19.0, 20.0, 21.0]),
    ("M20", 20.0, [21.0, 22.0, 24.0]),
    ("M22", 22.0, [23.0, 24.0, 26.0]),
    ("M24", 24.0, [25.0, 26.0, 28.0]),
    ("M27", 27.0, [28.0, 30.0, 32.0]),
    ("M30", 30.0, [31.0, 33.0, 35.0]),
    ("M33", 33.0, [34.0, 36.0, 38.0]),
    ("M36", 36.0, [37.0, 39.0, 42.0]),
    ("M39", 39.0, [40.0, 42.0, 45.0]),
    ("M42", 42.0, [43.0, 45.0, 48.0]),
    ("M45", 45.0, [46.0, 48.0, 52.0]),
    ("M48", 48.0, [50.0, 52.0, 56.0]),
    ("M52", 52.0, [54.0, 56.0, 62.0]),
    ("M56", 56.0, [58.0, 62.0, 66.0]),
    ("M60", 60.0, [62.0, 66.0, 70.0]),
    ("M64", 64.0, [66.0, 70.0, 74.0]),
    ("M68", 68.0, [70.0, 74.0, 78.0]),
    ("M72", 72.0, [74.0, 78.0, 82.0]),
    ("M76", 76.0, [78.0, 82.0, 86.0]),
    ("M80", 80.0, [82.0, 86.0, 91.0]),
    ("M85", 85.0, [87.0, 91.0, 96.0]),
    ("M90", 90.0, [93.0, 96.0, 101.0]),
    ("M95", 95.0, [98.0, 101.0, 107.0]),
    ("M100", 100.0, [104.0, 107.0, 112.0]),
    ("M105", 105.0, [109.0, 112.0, 117.0]),
    ("M110", 110.0, [114.0, 117.0, 122.0]),
    ("M115", 115.0, [119.0, 122.0, 127.0]),
    ("M120", 120.0, [124.0, 127.0, 132.0]),
    ("M125", 125.0, [129.0, 132.0, 137.0]),
    ("M130", 130.0, [134.0, 137.0, 144.0]),
    ("M140", 140.0, [144.0, 147.0, 155.0]),
    ("M150", 150.0, [155.0, 158.0, 165.0]),
];

// ISO 4762:2004. Coarse pitch, maximum plain head OD and maximum knurled head OD.
#[allow(clippy::approx_constant, reason = "3.14 mm is a standard dimension")]
const SOCKET_HEAD: &[(&str, f64, f64, f64)] = &[
    ("M1.6", 0.35, 3.0, 3.14),
    ("M2", 0.4, 3.8, 3.98),
    ("M2.5", 0.45, 4.5, 4.68),
    ("M3", 0.5, 5.5, 5.68),
    ("M4", 0.7, 7.0, 7.22),
    ("M5", 0.8, 8.5, 8.72),
    ("M6", 1.0, 10.0, 10.22),
    ("M8", 1.25, 13.0, 13.27),
    ("M10", 1.5, 16.0, 16.27),
    ("M12", 1.75, 18.0, 18.27),
];

#[derive(Default, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Series {
    Fine,
    #[default]
    Medium,
    Coarse,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BoreReference {
    session: String,
    operation: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JoinInput {
    size: String,
    #[serde(default)]
    series: Series,
    clearance: BoreReference,
    receiver: BoreReference,
    seat_z_mm: f64,
    interface_z_mm: f64,
    screw_length_mm: f64,
    min_wall_mm: f64,
}

pub(crate) fn list() -> Value {
    json!({
        "units":"mm",
        "clearance":{"standard":"ISO 273:1979","source":CLEARANCE_SOURCE,
            "sizes":CLEARANCE.iter().map(|row| row.0).collect::<Vec<_>>()},
        "socket_head":{"standard":"ISO 4762:2004","source":SOCKET_HEAD_SOURCE,
            "sizes":SOCKET_HEAD.iter().map(|row| row.0).collect::<Vec<_>>()}
    })
}

pub(crate) fn inspect(size: &str) -> Result<Value, String> {
    let (size, diameter, [fine, medium, coarse]) = clearance_size(size)?;
    let socket_head = socket_head(size).map(|(_, pitch, plain, knurled)| {
        json!({"standard":"ISO 4762:2004","source":SOCKET_HEAD_SOURCE,
            "coarse_pitch_mm":pitch,"max_plain_head_diameter_mm":plain,
            "max_knurled_head_diameter_mm":knurled})
    });
    Ok(json!({
        "size":size,"nominal_diameter_mm":diameter,
        "clearance":{"standard":"ISO 273:1979","source":CLEARANCE_SOURCE,
            "fine_mm":fine,"medium_mm":medium,"coarse_mm":coarse},
        "socket_head":socket_head
    }))
}

pub(crate) fn check_join(project: &Path, input: JoinInput) -> Result<Value, String> {
    let (size, diameter, clearances) = clearance_size(&input.size)?;
    let (_, _, _, head_diameter) = socket_head(size).ok_or_else(|| {
        format!("Socket head dimensions are unavailable for {size}; see list_fasteners")
    })?;
    let target_diameter = clearances[match input.series {
        Series::Fine => 0,
        Series::Medium => 1,
        Series::Coarse => 2,
    }];
    let seat = mm(micrometres(input.seat_z_mm)?);
    let interface = mm(micrometres(input.interface_z_mm)?);
    let length = mm(micrometres(input.screw_length_mm)?);
    let min_wall = mm(micrometres(input.min_wall_mm)?);
    if seat <= interface || length <= 0.0 || min_wall <= 0.0 {
        return Err(
            "Seat must be above interface, and screw length and minimum wall must be positive"
                .into(),
        );
    }

    let parameters = Parameters::load(project)?;
    let (plate, clearance) = load_bore(project, &parameters, &input.clearance)?;
    let (base, receiver) = load_bore(project, &parameters, &input.receiver)?;
    let grip = seat - interface;
    let insertion = length - grip;
    let depth = interface - receiver.z_mm[0];
    let axis_offset = distance(center(&clearance), center(&receiver));
    let inscribed_radius =
        clearance.diameter_mm / 2.0 * (std::f64::consts::PI / f64::from(CYLINDER_SIDES)).cos();
    let radial_play = inscribed_radius - diameter / 2.0 - axis_offset;

    let plate_sections = bore_sections(&plate, &clearance, [interface, seat])?;
    let base_sections = bore_sections(&base, &receiver, [receiver.z_mm[0], interface])?;
    let plate_wall = plate_sections.map(|sections| sections.minimum - clearance.diameter_mm / 2.0);
    let receiver_wall = base_sections.map(|sections| sections.minimum - receiver.diameter_mm / 2.0);
    let head_edge = plate_sections.map(|sections| sections.top - head_diameter / 2.0 - axis_offset);
    let matches_series = (clearance.diameter_mm - target_diameter).abs() < GEOMETRY_TOLERANCE_MM;
    let receiver_is_undersize = receiver.diameter_mm < diameter;
    let screw_fits = radial_play >= 0.0 && insertion > 0.0 && insertion <= depth;
    let walls_pass = plate_wall.is_some_and(|wall| wall >= min_wall)
        && receiver_wall.is_some_and(|wall| wall >= min_wall);
    let pass = matches_series
        && receiver_is_undersize
        && screw_fits
        && walls_pass
        && head_edge.is_some_and(|edge| edge >= 0.0);

    Ok(json!({
        "pass":pass,"size":size,"series":input.series,
        "catalog_clearance_mm":target_diameter,"matches_series":matches_series,
        "clearance_diameter_mm":clearance.diameter_mm,"receiver_diameter_mm":receiver.diameter_mm,
        "receiver_is_undersize":receiver_is_undersize,
        "axis_offset_mm":round(axis_offset),"remaining_radial_clearance_mm":round(radial_play),
        "head_diameter_max_mm":head_diameter,"head_edge_margin_mm":head_edge.map(round),
        "clearance_wall_mm":plate_wall.map(round),"receiver_wall_mm":receiver_wall.map(round),
        "min_wall_mm":min_wall,"walls_pass":walls_pass,
        "grip_mm":round(grip),"insertion_mm":round(insertion),"receiver_depth_mm":round(depth),
        "bottom_margin_mm":round(depth - insertion),"screw_fits_axially_and_radially":screw_fits,
        "clearance_bore_confirmed":plate_wall.is_some(),"receiver_bore_confirmed":receiver_wall.is_some(),
        "geometry_sampling":"One section per vertical interval between construction primitive ends"
    }))
}

fn clearance_size(size: &str) -> Result<(&'static str, f64, [f64; 3]), String> {
    CLEARANCE
        .iter()
        .copied()
        .find(|row| row.0.eq_ignore_ascii_case(size.trim()))
        .ok_or_else(|| format!("Unknown metric size '{size}'; see list_fasteners"))
}

fn socket_head(size: &str) -> Option<(&'static str, f64, f64, f64)> {
    SOCKET_HEAD.iter().copied().find(|row| row.0 == size)
}

fn load_bore(
    project: &Path,
    parameters: &Parameters,
    reference: &BoreReference,
) -> Result<(Box<SolidModel>, Bore), String> {
    let path = session_dir(project, &reference.session)?.join("part.json");
    let Model::Solid(solid) = load_model_with_parameters(&path, parameters)? else {
        return Err(format!(
            "Session '{}' must contain a constructed solid",
            reference.session
        ));
    };
    let bore = solid
        .bore(reference.operation)
        .map_err(|error| format!("Session '{}': {error}", reference.session))?;
    Ok((solid, bore))
}

#[derive(Clone, Copy)]
struct BoreSections {
    minimum: f64,
    top: f64,
}

fn bore_sections(
    solid: &SolidModel,
    bore: &Bore,
    [lower, upper]: [f64; 2],
) -> Result<Option<BoreSections>, String> {
    if lower < bore.z_mm[0] || upper > bore.z_mm[1] || upper <= lower {
        return Ok(None);
    }

    let mut sections = BoreSections {
        minimum: f64::INFINITY,
        top: 0.0,
    };
    for height in solid.section_heights(lower, upper)? {
        let Some(distance) = boundary_distance(solid, bore, height) else {
            return Ok(None);
        };
        sections.top = distance;
        sections.minimum = sections.minimum.min(distance);
    }
    Ok(Some(sections))
}

fn boundary_distance(solid: &SolidModel, bore: &Bore, height: f64) -> Option<f64> {
    let rings = solid.section(height);
    let bore_index = realized_bore_ring(&rings, bore)?;
    let origin = center(bore);
    let neighboring_edge = rings
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != bore_index)
        .flat_map(|(_, ring)| ring.iter().zip(ring.iter().cycle().skip(1)))
        .map(|(&a, &b)| distance(origin, closest_on_segment(origin, a, b)))
        .fold(f64::INFINITY, f64::min);
    neighboring_edge.is_finite().then_some(neighboring_edge)
}

pub(crate) fn realized_bore_ring(rings: &[Vec<Vec2>], bore: &Bore) -> Option<usize> {
    let origin = center(bore);
    let radius = bore.diameter_mm / 2.0;
    let facet_radius = radius * (std::f64::consts::PI / f64::from(CYLINDER_SIDES)).cos();
    let mut enclosing_rings = 0usize;
    let mut bore_ring = None;
    for (index, ring) in rings.iter().enumerate() {
        if !ring_contains(ring, origin) {
            continue;
        }

        enclosing_rings += 1;
        let mut closest = f64::INFINITY;
        let mut farthest: f64 = 0.0;
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            closest = closest.min(distance(origin, closest_on_segment(origin, a, b)));
            farthest = farthest.max(distance(origin, a));
        }
        if (closest - facet_radius).abs() < GEOMETRY_TOLERANCE_MM
            && (farthest - radius).abs() < GEOMETRY_TOLERANCE_MM
        {
            bore_ring = Some(index);
        }
    }

    bore_ring.filter(|_| enclosing_rings.is_multiple_of(2))
}

pub(crate) fn ring_contains(ring: &[Vec2], origin: Vec2) -> bool {
    let mut contains = false;
    for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let crosses = (a.y > origin.y) != (b.y > origin.y);
        if crosses && origin.x < a.x + (b.x - a.x) * (origin.y - a.y) / (b.y - a.y) {
            contains = !contains;
        }
    }

    contains
}

pub(crate) fn closest_on_segment(point: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let edge = b - a;
    let squared_length = dot2(edge, edge);
    if squared_length == 0.0 {
        return a;
    }

    let t = (dot2(point - a, edge) / squared_length).clamp(0.0, 1.0);
    a + edge * t
}

fn center(bore: &Bore) -> Vec2 {
    Vec2::new(bore.center_mm[0], bore.center_mm[1])
}

fn distance(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn round(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}
