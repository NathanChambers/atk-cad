use crate::{parameters::Parameters, storage};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::path::Path;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Patch {
    Append {
        value: Value,
    },
    Update {
        id: String,
        changes: Map<String, Value>,
    },
    Remove {
        id: String,
    },
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Response {
    Minimal,
    Changes,
    #[default]
    Full,
}

impl Response {
    pub(crate) fn report(&self, mut result: Value, changes: Vec<Value>) -> Value {
        if *self == Self::Full {
            return result;
        }
        if *self == Self::Minimal {
            return json!({"saved":true});
        }
        let fields = result.as_object_mut().expect("CAD edit report");
        for key in ["solid", "recipe", "assembly"] {
            fields.remove(key);
        }
        fields.insert("changes".into(), Value::Array(changes));
        result
    }
}

pub(crate) fn changed_fields(before: &Value, after: &Value) -> Value {
    let mut changes = Map::new();
    for key in before
        .as_object()
        .into_iter()
        .flatten()
        .chain(after.as_object().into_iter().flatten())
        .map(|(key, _)| key)
    {
        if before.get(key) == after.get(key) || changes.contains_key(key) {
            continue;
        }
        let old = &before[key];
        let new = &after[key];
        let summary = if old.is_object() && new.is_object() {
            changed_fields(old, new)
        } else if old.is_object()
            || new.is_object()
            || old.as_array().is_some_and(|v| v.len() > 4)
            || new.as_array().is_some_and(|v| v.len() > 4)
        {
            json!({"changed":true})
        } else {
            json!({"before":old,"after":new})
        };
        changes.insert(key.clone(), summary);
    }
    Value::Object(changes)
}

pub(crate) fn apply_patches(
    list: &mut Value,
    patches: Vec<Patch>,
    report: Option<&mut Vec<Value>>,
) -> Result<(), String> {
    let items = list.as_array_mut().ok_or("Expected a list to patch")?;
    let mut report = report;
    for patch in patches {
        match patch {
            Patch::Append { value } => {
                if let Some(rows) = &mut report {
                    rows.push(json!({"added":value["id"],"index":items.len()}));
                }
                items.push(value);
            }
            Patch::Update { id, changes } => {
                if changes.contains_key("id") {
                    return Err("A patch cannot change the identifier of an existing item".into());
                }

                let index = item_index(items, &id)?;
                let previous = report.as_ref().map(|_| items[index].clone());
                merge_object(&mut items[index], changes);
                if let (Some(rows), Some(old)) = (&mut report, previous) {
                    if old != items[index] {
                        rows.push(
                            json!({"updated":id,"fields":changed_fields(&old,&items[index])}),
                        );
                    }
                }
            }
            Patch::Remove { id } => {
                let index = item_index(items, &id)?;
                items.remove(index);
                if let Some(rows) = &mut report {
                    rows.push(json!({"removed":id}));
                }
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HolePattern {
    prefix: String,
    count: usize,
    axis: String,
    center_mm: [f64; 2],
    span_mm: [f64; 2],
    bolt_circle_mm: f64,
    diameter_mm: f64,
    #[serde(default)]
    start_deg: f64,
}

impl HolePattern {
    pub(crate) fn operations(self) -> Result<Vec<Patch>, String> {
        if !(2..=256).contains(&self.count) || self.bolt_circle_mm <= 0.0 || self.diameter_mm <= 0.0
        {
            return Err("Expected 2..256 holes and positive circle and hole diameters".into());
        }
        if self.prefix.is_empty() || self.span_mm[0] == self.span_mm[1] {
            return Err("Expected a nonempty ID prefix and nonzero axial span".into());
        }
        let axis = match self.axis.as_str() {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            _ => return Err("Expected axis x, y or z".into()),
        };
        let mut patches = Vec::with_capacity(self.count);
        for index in 0..self.count {
            let angle = self.start_deg.rem_euclid(360.0) + 360.0 * index as f64 / self.count as f64;
            let (sin, cos) = angle.to_radians().sin_cos();
            let [start, end] = self.span_mm.map(|height| {
                let mut point = [0.0; 3];
                point[axis] = height;
                point[(axis + 1) % 3] = self.center_mm[0] + self.bolt_circle_mm * cos / 2.0;
                point[(axis + 2) % 3] = self.center_mm[1] + self.bolt_circle_mm * sin / 2.0;
                point
            });
            let id = format!("{}-{}", self.prefix, index + 1);
            patches.push(Patch::Append {
                value: json!({"op":"subtract","id":id,"tool":{
                    "shape":"cylinder","start_mm":start,"end_mm":end,"diameter_mm":self.diameter_mm
                }}),
            });
        }
        Ok(patches)
    }
}

pub(crate) fn next_boolean_id(recipe: &Value) -> String {
    let operations = recipe["operations"].as_array().into_iter().flatten();
    let datums = recipe["datum_edges"].as_array().into_iter().flatten();
    let used: std::collections::BTreeSet<_> = operations
        .chain(datums)
        .filter_map(|entry| entry["id"].as_str())
        .collect();
    let mut number = 1;
    loop {
        let id = format!("boolean-{number}");
        if !used.contains(id.as_str()) {
            return id;
        }
        number += 1;
    }
}

pub(crate) fn boolean_operand<'a>(
    recipe: &'a mut Value,
    id: &str,
) -> Result<&'a mut Value, String> {
    let operations = recipe["operations"]
        .as_array_mut()
        .ok_or("Missing solid operations")?;
    let index = item_index(operations, id)?;
    let mut tool = &mut operations[index]["tool"];
    while tool["shape"] == "padded" {
        tool = &mut tool["source"];
    }
    if tool["shape"] != "construction" {
        return Err(format!(
            "Operation '{id}' has no embedded construction operand"
        ));
    }

    Ok(tool)
}

pub(crate) fn embedded_operands(recipe: &Value) -> impl Iterator<Item = (&str, &Value)> {
    recipe["operations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|operation| {
            let id = operation["id"].as_str()?;
            let mut tool = &operation["tool"];
            while tool["shape"] == "padded" {
                tool = &tool["source"];
            }
            (tool["shape"] == "construction").then_some((id, tool))
        })
}

fn item_index(items: &[Value], id: &str) -> Result<usize, String> {
    items
        .iter()
        .position(|item| item["id"].as_str() == Some(id))
        .ok_or_else(|| format!("No patch target with ID '{id}'"))
}

fn merge_object(target: &mut Value, changes: Map<String, Value>) {
    let Some(old) = target.as_object_mut() else {
        *target = Value::Object(changes);
        return;
    };

    for (key, value) in changes {
        match value {
            Value::Object(fields)
                if !fields.contains_key("param") && !fields.contains_key("expr") =>
            {
                merge_object(old.entry(key).or_insert(Value::Null), fields);
            }
            value => {
                old.insert(key, value);
            }
        }
    }
}

pub(crate) fn trace_parameter(project: &Path, name: &str) -> Result<Value, String> {
    let parameters = Parameters::load(project)?;
    let Some(value) = parameters.values().get(name) else {
        return Err(format!("Unknown parameter '{name}'"));
    };

    let mut uses = Vec::new();
    for (parameter, definition) in parameters.definitions() {
        trace_fields(
            definition,
            "",
            &parameters,
            name,
            &mut |path, expression, value| {
                uses.push(json!({"parameter":parameter,"path":path,"expression":expression,"value":value}));
            },
        )?;
    }
    for session in storage::list_sessions(project) {
        let path = storage::session_dir(project, &session)?.join("part.json");
        if let Some(recipe) = storage::load_parametric_recipe(&path)? {
            trace_fields(
                &recipe,
                "",
                &parameters,
                name,
                &mut |path, expression, value| {
                    uses.push(json!({"session":session,"path":path,"expression":expression,"value":value}));
                },
            )?;
        }
    }
    Ok(json!({"name":name,"value":value,"uses":uses}))
}

fn trace_fields(
    value: &Value,
    path: &str,
    parameters: &Parameters,
    name: &str,
    record: &mut impl FnMut(&str, &Value, &Value),
) -> Result<(), String> {
    match value {
        Value::Object(fields) if crate::parameters::is_recipe_reference(fields) => {
            let (resolved, dependencies) = parameters.resolve_with_names(value)?;
            if dependencies.contains(name) {
                record(path, value, &resolved);
            }
        }
        Value::Object(fields) => {
            for (key, child) in fields {
                let segment = key.replace('~', "~0").replace('/', "~1");
                trace_fields(
                    child,
                    &format!("{path}/{segment}"),
                    parameters,
                    name,
                    record,
                )?;
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                trace_fields(child, &format!("{path}/{index}"), parameters, name, record)?;
            }
        }
        _ => {}
    }
    Ok(())
}
