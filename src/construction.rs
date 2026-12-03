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

pub(crate) fn apply_patches(list: &mut Value, patches: Vec<Patch>) -> Result<(), String> {
    let items = list.as_array_mut().ok_or("Expected a list to patch")?;
    for patch in patches {
        match patch {
            Patch::Append { value } => items.push(value),
            Patch::Update { id, changes } => {
                if changes.contains_key("id") {
                    return Err("A patch cannot change the identifier of an existing item".into());
                }

                let index = item_index(items, &id)?;
                merge_object(&mut items[index], changes);
            }
            Patch::Remove { id } => {
                let index = item_index(items, &id)?;
                items.remove(index);
            }
        }
    }
    Ok(())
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
