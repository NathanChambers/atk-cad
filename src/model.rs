use serde::{Deserialize, Serialize};

const MICROMETRES_PER_MM: f64 = 1000.0;
pub(crate) const MAX_MM: f64 = 100_000.0;

pub(crate) type Point = [i64; 2];
pub(crate) type Point3 = [i64; 3];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PartInput {
    pub(crate) name: String,
    pub(crate) profile_mm: Vec<[f64; 2]>,
    pub(crate) height_mm: f64,
    #[serde(default)]
    pub(crate) through_holes: Vec<HoleInput>,
    #[serde(default)]
    pub(crate) components: Vec<ComponentInput>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HoleInput {
    pub(crate) center_mm: [f64; 2],
    pub(crate) diameter_mm: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComponentInput {
    pub(crate) name: String,
    pub(crate) min_mm: [f64; 3],
    pub(crate) max_mm: [f64; 3],
}

pub(crate) struct Hole {
    pub(crate) center: Point,
    pub(crate) diameter: i64,
}

pub(crate) struct Component {
    pub(crate) name: String,
    pub(crate) min: Point3,
    pub(crate) max: Point3,
}

pub(crate) struct Part {
    name: String,
    profile: Vec<Point>,
    height: i64,
    holes: Vec<Hole>,
    components: Vec<Component>,
}

pub(crate) struct Solid {
    pub(crate) name: String,
    pub(crate) profile_loops: Vec<Vec<Point>>,
    pub(crate) z: [i64; 2],
}

pub(crate) struct Faces {
    pub(crate) bottom: Vec<Vec<usize>>,
    pub(crate) top: Vec<Vec<usize>>,
    pub(crate) sides: Vec<[usize; 4]>,
}

impl Part {
    pub(crate) fn new(input: PartInput) -> Result<Self, String> {
        let name = valid_name(&input.name)?;

        if !(3..=24).contains(&input.profile_mm.len()) {
            return Err("Profile must contain 3 to 24 vertices, with closure implied".into());
        }

        let height = micrometres(input.height_mm)?;
        if height <= 0 {
            return Err("Extrusion height must be positive".into());
        }

        let mut profile = Vec::with_capacity(input.profile_mm.len());
        for [x, y] in input.profile_mm {
            profile.push([micrometres(x)?, micrometres(y)?]);
        }

        let count = profile.len();
        let mut twice_area = 0i128;
        for index in 0..count {
            let a = profile[index];
            let b = profile[(index + 1) % count];
            let c = profile[(index + 2) % count];
            if turn(a, b, c) == 0 {
                return Err(
                    "Consecutive profile vertices must be distinct and form a corner".into(),
                );
            }

            for other in (index + 2)..count {
                let end = (other + 1) % count;
                if end != index && intersects(a, b, profile[other], profile[end]) {
                    return Err(
                        "Profile edges must not cross or touch except at adjacent endpoints".into(),
                    );
                }
            }

            twice_area += i128::from(a[0]) * i128::from(b[1]) - i128::from(a[1]) * i128::from(b[0]);
        }

        if twice_area == 0 {
            return Err("Profile area must be positive".into());
        }

        if twice_area < 0 {
            profile[1..].reverse();
        }

        let holes = validate_holes(&profile, input.through_holes)?;
        let components = validate_components(input.components)?;
        Ok(Self {
            name,
            profile,
            height,
            holes,
            components,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn profile(&self) -> &[Point] {
        &self.profile
    }

    pub(crate) fn height(&self) -> i64 {
        self.height
    }

    pub(crate) fn bounds(&self) -> [Point; 2] {
        let mut min = self.profile[0];
        let mut max = min;
        for &[x, y] in &self.profile {
            min = [min[0].min(x), min[1].min(y)];
            max = [max[0].max(x), max[1].max(y)];
        }

        [min, max]
    }

    pub(crate) fn holes(&self) -> &[Hole] {
        &self.holes
    }

    pub(crate) fn components(&self) -> &[Component] {
        &self.components
    }

    pub(crate) fn solid_count(&self) -> usize {
        1 + self.components.len()
    }

    pub(crate) fn solids(&self) -> Vec<Solid> {
        let mut profile_loops = vec![self.profile.clone()];
        profile_loops.extend(self.holes.iter().map(Hole::profile));
        let board = Solid {
            name: self.name.clone(),
            profile_loops,
            z: [0, self.height],
        };
        let mut solids = vec![board];
        solids.extend(self.components.iter().map(|component| {
            let [x0, y0, z0] = component.min;
            let [x1, y1, z1] = component.max;
            let profile = vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
            Solid {
                name: component.name.clone(),
                profile_loops: vec![profile],
                z: [z0, z1],
            }
        }));
        solids
    }

    pub(crate) fn base_bounds(&self) -> [Point3; 2] {
        let [lower, upper] = self.bounds();
        [[lower[0], lower[1], 0], [upper[0], upper[1], self.height]]
    }

    pub(crate) fn bounds_3d(&self) -> [Point3; 2] {
        let [mut min, mut max] = self.base_bounds();
        for component in &self.components {
            for axis in 0..3 {
                min[axis] = min[axis].min(component.min[axis]);
                max[axis] = max[axis].max(component.max[axis]);
            }
        }

        [min, max]
    }

    pub(crate) fn size_mm(&self) -> [f64; 3] {
        let [min, max] = self.bounds_3d();
        std::array::from_fn(|axis| mm(max[axis] - min[axis]))
    }

    pub(crate) fn document(&self) -> serde_json::Value {
        let profile_mm: Vec<_> = self.profile.iter().map(|&[x, y]| [mm(x), mm(y)]).collect();
        let mut document = serde_json::json!({"name":self.name,"profile_mm":profile_mm,"height_mm":mm(self.height)});
        if !self.holes.is_empty() {
            let holes: Vec<_> = self
                .holes
                .iter()
                .map(|hole| HoleInput {
                    center_mm: hole.center.map(mm),
                    diameter_mm: mm(hole.diameter),
                })
                .collect();
            document["through_holes"] = serde_json::json!(holes);
        }

        if !self.components.is_empty() {
            let components: Vec<_> = self
                .components
                .iter()
                .map(|component| ComponentInput {
                    name: component.name.clone(),
                    min_mm: component.min.map(mm),
                    max_mm: component.max.map(mm),
                })
                .collect();
            document["components"] = serde_json::json!(components);
        }

        document
    }
}

impl Solid {
    pub(crate) fn vertices(&self) -> Vec<Point3> {
        self.z
            .into_iter()
            .flat_map(|z| {
                self.profile_loops
                    .iter()
                    .flatten()
                    .map(move |&[x, y]| [x, y, z])
            })
            .collect()
    }

    pub(crate) fn faces(&self) -> Faces {
        let count: usize = self.profile_loops.iter().map(Vec::len).sum();
        let mut faces = Faces {
            bottom: Vec::new(),
            top: Vec::new(),
            sides: Vec::with_capacity(count),
        };
        let mut start = 0;
        for ring in &self.profile_loops {
            let end = start + ring.len();
            faces.bottom.push((start..end).rev().collect());
            faces.top.push((start + count..end + count).collect());
            for a in start..end {
                let b = if a + 1 == end { start } else { a + 1 };
                faces.sides.push([a, b, b + count, a + count]);
            }

            start = end;
        }

        faces
    }
}

impl Hole {
    pub(crate) fn profile(&self) -> Vec<Point> {
        const SEGMENTS: usize = 32;
        let radius = self.diameter as f64 / 2.0;
        (0..SEGMENTS)
            .map(|index| {
                let angle = -(index as f64) * std::f64::consts::TAU / SEGMENTS as f64;
                let (sin, cos) = angle.sin_cos();
                [
                    self.center[0] + (cos * radius).round() as i64,
                    self.center[1] + (sin * radius).round() as i64,
                ]
            })
            .collect()
    }
}

pub(crate) fn mm(value: i64) -> f64 {
    value as f64 / MICROMETRES_PER_MM
}

pub(crate) fn valid_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    let printable = name
        .bytes()
        .all(|byte| (32..=126).contains(&byte) && byte != b'\\');
    if name.is_empty() || name.len() > 48 || !printable {
        return Err(
            "Name must have 1 to 48 printable ASCII characters, excluding backslashes".into(),
        );
    }

    Ok(name.into())
}

fn validate_holes(profile: &[Point], input: Vec<HoleInput>) -> Result<Vec<Hole>, String> {
    if input.len() > 16 {
        return Err("A profile supports at most 16 through holes".into());
    }

    let mut holes: Vec<Hole> = Vec::with_capacity(input.len());
    for spec in input {
        let [x, y] = spec.center_mm;
        let center = [micrometres(x)?, micrometres(y)?];
        let diameter = micrometres(spec.diameter_mm)?;
        if diameter < 64 {
            return Err("Through-hole diameter must be at least 0.064 mm".into());
        }

        let radius = diameter as f64 / 2.0;
        let mut inside = false;
        for (&a, &b) in profile.iter().zip(profile.iter().cycle().skip(1)) {
            if point_segment_distance(center, a, b) <= radius + 1.0 {
                return Err("Through holes must stay strictly inside the profile".into());
            }

            if (a[1] > center[1]) != (b[1] > center[1]) && (turn(a, b, center) > 0) == (b[1] > a[1])
            {
                inside = !inside;
            }
        }

        if !inside {
            return Err("Through holes must stay strictly inside the profile".into());
        }

        for hole in &holes {
            let dx = (center[0] - hole.center[0]) as f64;
            let dy = (center[1] - hole.center[1]) as f64;
            if dx.hypot(dy) <= radius + hole.diameter as f64 / 2.0 + 2.0 {
                return Err("Through holes must not overlap or touch".into());
            }
        }

        holes.push(Hole { center, diameter });
    }

    Ok(holes)
}

fn point_segment_distance(point: Point, a: Point, b: Point) -> f64 {
    let [x, y] = [(point[0] - a[0]) as f64, (point[1] - a[1]) as f64];
    let [dx, dy] = [(b[0] - a[0]) as f64, (b[1] - a[1]) as f64];
    let t = ((x * dx + y * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (x - t * dx).hypot(y - t * dy)
}

fn validate_components(input: Vec<ComponentInput>) -> Result<Vec<Component>, String> {
    if input.len() > 32 {
        return Err("A part supports at most 32 component bodies".into());
    }

    input
        .into_iter()
        .map(|spec| {
            let name = valid_name(&spec.name)?;
            let mut min = [0; 3];
            let mut max = [0; 3];
            for axis in 0..3 {
                min[axis] = micrometres(spec.min_mm[axis])?;
                max[axis] = micrometres(spec.max_mm[axis])?;
                if min[axis] >= max[axis] {
                    return Err(format!(
                        "Component '{name}' must have positive size on every axis"
                    ));
                }
            }

            Ok(Component { name, min, max })
        })
        .collect()
}

pub(crate) fn micrometres(value: f64) -> Result<i64, String> {
    let scaled = value * MICROMETRES_PER_MM;
    if !value.is_finite() || value.abs() > MAX_MM || (scaled - scaled.round()).abs() > 1e-7 {
        return Err(
            "Dimensions must be within ±100000 mm with at most three decimal places".into(),
        );
    }

    Ok(scaled.round() as i64)
}

pub(crate) fn round_mm_to_model_grid(value: f64) -> Result<f64, String> {
    let rounded = (value * MICROMETRES_PER_MM).round() / MICROMETRES_PER_MM;
    micrometres(rounded).map(mm)
}

pub(crate) fn turn(a: Point, b: Point, c: Point) -> i128 {
    i128::from(b[0] - a[0]) * i128::from(c[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(c[0] - a[0])
}

fn on_segment(a: Point, b: Point, point: Point) -> bool {
    (0..2).all(|axis| (a[axis].min(b[axis])..=a[axis].max(b[axis])).contains(&point[axis]))
}

pub(crate) fn intersects(a: Point, b: Point, c: Point, d: Point) -> bool {
    let turns = [turn(a, b, c), turn(a, b, d), turn(c, d, a), turn(c, d, b)];
    if turns[0] == 0 && on_segment(a, b, c)
        || turns[1] == 0 && on_segment(a, b, d)
        || turns[2] == 0 && on_segment(c, d, a)
        || turns[3] == 0 && on_segment(c, d, b)
    {
        return true;
    }

    turns[0] * turns[1] < 0 && turns[2] * turns[3] < 0
}
