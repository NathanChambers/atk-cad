use crate::model::{Component, Hole, Part, Point3, mm};
use std::array;

use serde_json::{Value, json};

struct Element<'a> {
    id: String,
    geometry: Geometry<'a>,
}

enum Geometry<'a> {
    Base(&'a Part),
    ThroughHole(&'a Hole, i64),
    Component(&'a Component),
}

// Half-micrometre units retain exact bounds for odd-micrometre hole diameters.
struct Bounds {
    min: Point3,
    max: Point3,
}

pub(crate) fn list(part: &Part) -> Value {
    let inventory = elements(part);
    let summaries: Vec<_> = inventory.iter().map(Element::summary).collect();
    let bounds = Bounds::from_micrometres(part.bounds_3d());
    json!({"units":"mm","axes":["X","Y","Z"],"base_bottom_z_mm":0,"bounds_mm":bounds.document(),"elements":summaries})
}

pub(crate) fn inspect(part: &Part, id: &str) -> Result<Value, String> {
    let inventory = elements(part);
    let element = find(&inventory, id)?;
    let mut result = element.summary();
    result["geometry"] = match element.geometry {
        Geometry::Base(part) => {
            let profile: Vec<_> = part.profile().iter().map(|point| point.map(mm)).collect();
            json!({"shape":"extrusion","profile_mm":profile,"z_range_mm":[0.0,mm(part.height())]})
        }
        Geometry::ThroughHole(hole, height) => {
            json!({"shape":"nominal_cylinder","center_mm":hole.center.map(mm),"diameter_mm":mm(hole.diameter),"z_range_mm":[0.0,mm(height)]})
        }
        Geometry::Component(_) => json!({"shape":"box"}),
    };

    Ok(result)
}

pub(crate) fn measure(part: &Part, from: &str, to: &str) -> Result<Value, String> {
    let inventory = elements(part);
    let a = find(&inventory, from)?.bounds();
    let b = find(&inventory, to)?.bounds();
    let min_delta: [f64; 3] = array::from_fn(|axis| mm(b.min[axis] - a.min[axis]) / 2.0);
    let max_delta: [f64; 3] = array::from_fn(|axis| mm(b.max[axis] - a.max[axis]) / 2.0);
    let center_delta: [f64; 3] =
        array::from_fn(|axis| mm(b.min[axis] + b.max[axis] - a.min[axis] - a.max[axis]) / 4.0);
    let interval: [i64; 3] =
        array::from_fn(|axis| a.max[axis].min(b.max[axis]) - a.min[axis].max(b.min[axis]));
    let gap = interval.map(|value| mm((-value).max(0)) / 2.0);
    let overlap = interval.map(|value| mm(value.max(0)) / 2.0);
    Ok(json!({
        "from":from,"to":to,"basis":"axis_aligned_bounds","units":"mm",
        "center_delta_mm":center_delta,"min_delta_mm":min_delta,"max_delta_mm":max_delta,
        "axis_gap_mm":gap,"axis_overlap_mm":overlap
    }))
}

fn elements(part: &Part) -> Vec<Element<'_>> {
    let mut elements = vec![Element {
        id: "base".into(),
        geometry: Geometry::Base(part),
    }];
    elements.extend(
        part.holes()
            .iter()
            .enumerate()
            .map(|(index, hole)| Element {
                id: format!("hole-{}", index + 1),
                geometry: Geometry::ThroughHole(hole, part.height()),
            }),
    );
    elements.extend(
        part.components()
            .iter()
            .enumerate()
            .map(|(index, component)| Element {
                id: format!("component-{}", index + 1),
                geometry: Geometry::Component(component),
            }),
    );

    elements
}

fn find<'a, 'model>(
    elements: &'a [Element<'model>],
    id: &str,
) -> Result<&'a Element<'model>, String> {
    elements
        .iter()
        .find(|element| element.id == id)
        .ok_or_else(|| {
            format!("Unknown element '{id}'. Use list_elements to discover element IDs.")
        })
}

impl Element<'_> {
    fn summary(&self) -> Value {
        let (name, kind) = match self.geometry {
            Geometry::Base(part) => (part.name(), "base"),
            Geometry::ThroughHole(..) => ("Through hole", "through_hole"),
            Geometry::Component(component) => (component.name.as_str(), "component"),
        };

        let bounds = self.bounds();
        let size: [f64; 3] = array::from_fn(|axis| mm(bounds.max[axis] - bounds.min[axis]) / 2.0);
        json!({"id":self.id,"name":name,"kind":kind,"bounds_mm":bounds.document(),"size_mm":size})
    }

    fn bounds(&self) -> Bounds {
        match self.geometry {
            Geometry::Base(part) => Bounds::from_micrometres(part.base_bounds()),
            Geometry::Component(component) => {
                Bounds::from_micrometres([component.min, component.max])
            }
            Geometry::ThroughHole(hole, height) => {
                let [x, y] = hole.center.map(|value| 2 * value);
                let radius = hole.diameter;
                Bounds {
                    min: [x - radius, y - radius, 0],
                    max: [x + radius, y + radius, 2 * height],
                }
            }
        }
    }
}

impl Bounds {
    fn from_micrometres([min, max]: [Point3; 2]) -> Self {
        Self {
            min: min.map(|value| 2 * value),
            max: max.map(|value| 2 * value),
        }
    }

    fn document(&self) -> Value {
        let min = self.min.map(|value| mm(value) / 2.0);
        let max = self.max.map(|value| mm(value) / 2.0);
        json!({"min":min,"max":max})
    }
}
