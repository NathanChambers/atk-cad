use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

type Point = [f64; 3];

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DatumDefinition {
    Point { position_mm: Value },
    Axis { from: String, to: String, roll: String },
}

pub(crate) fn point_alias(position: &Value) -> Option<&str> {
    let fields = position.as_object()?;
    if fields.len() != 1 {
        return None;
    }

    fields.get("datum_ref")?.as_str()
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ResolvedDatum {
    Point {
        position_mm: Point,
    },
    Axis {
        origin_mm: Point,
        length_mm: f64,
        basis: [Point; 3],
    },
}

pub(crate) fn resolve(
    definitions: &BTreeMap<String, DatumDefinition>,
    resolve_position: impl Fn(&Value) -> Result<Value, String>,
) -> Result<BTreeMap<String, ResolvedDatum>, String> {
    let mut resolved = BTreeMap::new();
    for name in definitions.keys() {
        if !crate::storage::valid_session_id(name) {
            return Err(format!("Invalid datum ID '{name}'"));
        }

        resolve_named(name, definitions, &resolve_position, &mut resolved, &mut Vec::new())?;
    }
    Ok(resolved)
}

fn resolve_named(
    name: &str,
    definitions: &BTreeMap<String, DatumDefinition>,
    resolve_position: &impl Fn(&Value) -> Result<Value, String>,
    resolved: &mut BTreeMap<String, ResolvedDatum>,
    path: &mut Vec<String>,
) -> Result<ResolvedDatum, String> {
    if let Some(datum) = resolved.get(name) {
        return Ok(*datum);
    }

    if path.iter().any(|entry| entry == name) {
        return Err(format!("Datum cycle: {} -> {name}", path.join(" -> ")));
    }

    path.push(name.to_owned());
    let context = || format!("Datum '{}'", path.join(" -> "));
    let definition = definitions
        .get(name)
        .ok_or_else(|| format!("{}: unknown datum", context()))?;
    let datum = match definition {
        DatumDefinition::Point { position_mm } => {
            let position_mm = match point_alias(position_mm) {
                Some(reference) => {
                    resolve_point(reference, definitions, resolve_position, resolved, path)?
                }
                None => {
                    let position = resolve_position(position_mm)
                        .map_err(|error| format!("{}: {error}", context()))?;
                    serde_json::from_value(position)
                        .map_err(|error| format!("{}: expected three coordinates: {error}", context()))?
                }
            };
            ResolvedDatum::Point { position_mm }
        }
        DatumDefinition::Axis { from, to, roll } => {
            let origin_mm = resolve_point(from, definitions, resolve_position, resolved, path)?;
            let end_mm = resolve_point(to, definitions, resolve_position, resolved, path)?;
            let roll_mm = resolve_point(roll, definitions, resolve_position, resolved, path)?;
            resolve_axis(origin_mm, end_mm, roll_mm).map_err(|error| {
                format!("Datum '{}' ({from} -> {to}, roll {roll}): {error}", path.join(" -> "))
            })?
        }
    };
    path.pop();
    resolved.insert(name.to_owned(), datum);
    Ok(datum)
}

fn resolve_point(
    name: &str,
    definitions: &BTreeMap<String, DatumDefinition>,
    resolve_position: &impl Fn(&Value) -> Result<Value, String>,
    resolved: &mut BTreeMap<String, ResolvedDatum>,
    path: &mut Vec<String>,
) -> Result<Point, String> {
    match resolve_named(name, definitions, resolve_position, resolved, path)? {
        ResolvedDatum::Point { position_mm } => Ok(position_mm),
        ResolvedDatum::Axis { .. } => Err(format!(
            "Datum '{} -> {name}': expected a point",
            path.join(" -> ")
        )),
    }
}

fn resolve_axis(origin_mm: Point, end_mm: Point, roll_mm: Point) -> Result<ResolvedDatum, String> {
    let direction = difference(end_mm, origin_mm);
    let length_mm = magnitude(direction);
    if !length_mm.is_finite() || length_mm <= 1e-9 {
        return Err("axis endpoints are coincident or outside the finite range".into());
    }

    let x = direction.map(|value| value / length_mm);
    let roll = difference(roll_mm, origin_mm);
    let roll_length = magnitude(roll);
    if !roll_length.is_finite() || roll_length <= 1e-9 {
        return Err("roll point coincides with the origin or lies outside the finite range".into());
    }

    let normal = cross(x, roll.map(|value| value / roll_length));
    let normal_length = magnitude(normal);
    if normal_length <= 1e-9 {
        return Err("roll point is collinear with the axis".into());
    }

    let z = normal.map(|value| value / normal_length);
    let y = cross(z, x);
    Ok(ResolvedDatum::Axis {
        origin_mm,
        length_mm,
        basis: [x, y, z],
    })
}

fn difference(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn magnitude(vector: Point) -> f64 {
    vector[0].hypot(vector[1]).hypot(vector[2])
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
