use crate::{
    assembly::{Assembly, AssemblyInput},
    model::valid_name,
    parameters::Parameters,
    storage::valid_session_id,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub(crate) const MAX_CHECKS: usize = 16;
pub(crate) const MAX_STEPS: usize = 32;

type Pose = BTreeMap<String, f64>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sequence {
    pub(crate) steps: Vec<Step>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Step {
    Motion {
        name: String,
        joint: String,
        target: f64,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        pose: Pose,
    },
    Clearance {
        name: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        pose: Pose,
    },
}

pub(crate) fn validate(input: &AssemblyInput) -> Result<(), String> {
    if input.checks.len() > MAX_CHECKS {
        return Err(format!("An assembly can store at most {MAX_CHECKS} checks"));
    }

    for (id, sequence) in &input.checks {
        validate_sequence(input, id, sequence)?;
    }
    Ok(())
}

pub(crate) fn set(assembly: &mut Assembly, id: String, steps: Vec<Step>) -> Result<(), String> {
    let input = &mut assembly.input;
    if input.checks.len() >= MAX_CHECKS && !input.checks.contains_key(&id) {
        return Err(format!("An assembly can store at most {MAX_CHECKS} checks"));
    }

    let sequence = Sequence { steps };
    validate_sequence(input, &id, &sequence)?;
    input.checks.insert(id, sequence);
    Ok(())
}

fn validate_sequence(input: &AssemblyInput, id: &str, sequence: &Sequence) -> Result<(), String> {
    if !valid_session_id(id) {
        return Err(format!("Invalid assembly check ID '{id}'"));
    }
    if !(1..=MAX_STEPS).contains(&sequence.steps.len()) {
        return Err(format!(
            "Check '{id}' requires between 1 and {MAX_STEPS} steps"
        ));
    }

    let validate_position = |id: &str, position| {
        let joint = input
            .joints
            .iter()
            .find(|joint| joint.id == id)
            .ok_or_else(|| format!("Unknown joint '{id}'"))?;
        joint.validate_position(position)
    };
    for (index, step) in sequence.steps.iter().enumerate() {
        let result = (|| {
            let (name, pose) = match step {
                Step::Motion {
                    name,
                    joint,
                    target,
                    pose,
                } => {
                    validate_position(joint, *target)?;
                    (name, pose)
                }
                Step::Clearance { name, pose } => (name, pose),
            };
            valid_name(name)?;
            for (joint, position) in pose {
                validate_position(joint, *position)?;
            }
            Ok::<(), String>(())
        })();
        result.map_err(|error| format!("Check '{id}' step {}: {error}", index + 1))?;
    }
    Ok(())
}

pub(crate) fn run(
    assembly: &Assembly,
    project: &Path,
    parameters: &Parameters,
    id: Option<&str>,
) -> Result<Value, String> {
    let saved = &assembly.input.checks;
    let selected = if let Some(id) = id {
        let (id, sequence) = saved
            .get_key_value(id)
            .ok_or_else(|| format!("Unknown assembly check '{id}'"))?;
        vec![(id, sequence)]
    } else {
        saved.iter().collect()
    };
    if selected.is_empty() {
        return Err("Assembly has no saved checks".into());
    }

    let prepared = assembly.prepare_collision(project, parameters)?;
    let results = selected
        .into_iter()
        .map(|(id, sequence)| {
            run_sequence(
                id,
                sequence,
                |joint, pose| prepared.check_motion(assembly, joint, pose),
                |pose| prepared.check_clearance(assembly, pose),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let passed = results.iter().all(|result| result["passed"] == true);
    Ok(json!({"passed":passed,"checks":results}))
}

fn run_sequence(
    id: &str,
    sequence: &Sequence,
    motion: impl Fn(&str, &Pose) -> Result<Value, String>,
    clearance: impl Fn(&Pose) -> Result<Value, String>,
) -> Result<Value, String> {
    let mut pose = Pose::new();
    let mut results = Vec::new();
    for (index, step) in sequence.steps.iter().enumerate() {
        let result = match step {
            Step::Motion {
                name,
                joint,
                target,
                pose: overrides,
            } => {
                pose.extend(overrides.iter().map(|(id, value)| (id.clone(), *value)));
                let range = motion(joint, &pose)?;
                let from = range["position"]
                    .as_f64()
                    .ok_or("Missing checked start position")?;
                let minimum = range["min"].as_f64().ok_or("Missing checked lower limit")?;
                let maximum = range["max"].as_f64().ok_or("Missing checked upper limit")?;
                let reached = target.clamp(minimum, maximum);
                let within = range["reachable"] == true && reached == *target;
                let verified = if within {
                    pose.insert(joint.clone(), *target);
                    clearance(&pose)?
                } else {
                    Value::Null
                };
                let passed = within && verified["interference"] == false;
                let contact = if range["reachable"] == false {
                    range["start_contact"].clone()
                } else if *target < minimum {
                    range["lower_contact"].clone()
                } else if *target > maximum {
                    range["upper_contact"].clone()
                } else if verified["interference"] == true {
                    json!({"position":target,"pairs":verified["collisions"]})
                } else {
                    Value::Null
                };
                json!({"type":"motion","name":name,"passed":passed,"joint":joint,"from":from,"target":target,"reached":reached,"range":range,"contact":contact,"end_clearance":verified})
            }
            Step::Clearance {
                name,
                pose: overrides,
            } => {
                pose.extend(overrides.iter().map(|(id, value)| (id.clone(), *value)));
                let verified = clearance(&pose)?;
                json!({"type":"clearance","name":name,"passed":verified["interference"] == false,"clearance":verified})
            }
        };

        let passed = result["passed"] == true;
        results.push(result);
        if !passed {
            return Ok(json!({"id":id,"passed":false,"failed_step":index+1,"steps":results}));
        }
    }
    Ok(json!({"id":id,"passed":true,"steps":results}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_carry_the_last_position_and_verify_end_clearance() {
        let sequence = serde_json::from_value(json!({"steps":[
            {"type":"motion","name":"Release","joint":"clip","target":14,"pose":{"pin":0}},
            {"type":"motion","name":"Open","joint":"lid","target":110},
            {"type":"clearance","name":"Lifted","pose":{"board":36}}
        ]}))
        .unwrap();
        let result = run_sequence(
            "open",
            &sequence,
            |joint, pose| {
                assert_eq!(pose["pin"], 0.0);
                if joint == "lid" {
                    assert_eq!(pose["clip"], 14.0);
                }
                Ok(json!({"position":0,"min":0,"max":110,"reachable":true}))
            },
            |pose| {
                assert_eq!(pose["clip"], 14.0);
                if pose.contains_key("board") {
                    assert_eq!(pose["lid"], 110.0);
                    assert_eq!(pose["board"], 36.0);
                }
                Ok(json!({"interference":false,"collisions":[]}))
            },
        )
        .unwrap();
        assert_eq!(result["passed"], true);
        assert_eq!(result["steps"][1]["end_clearance"]["interference"], false);
    }

    #[test]
    fn stops_at_first_blocked_step() {
        let sequence = serde_json::from_value(json!({"steps":[
            {"type":"motion","name":"Open","joint":"lid","target":110},
            {"type":"clearance","name":"After opening"}
        ]}))
        .unwrap();
        let result = run_sequence(
            "open",
            &sequence,
            |_, _| {
                Ok(json!({"position":0,"min":0,"max":0.2,"reachable":true,
                "upper_contact":{"pairs":[{"stationary":"clip"}]}}))
            },
            |_| panic!("A blocked target or later step must not be checked"),
        )
        .unwrap();
        assert_eq!(result["failed_step"], 1);
        assert_eq!(result["steps"][0]["reached"], 0.2);
        assert_eq!(
            result["steps"][0]["contact"]["pairs"][0]["stationary"],
            "clip"
        );
    }
}
