use crate::cli::{MAX_BATCH_COMMANDS, execute_request};
use crate::recording::Recording;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::Path;

pub(crate) fn catalog() -> Value {
    let mut tools = vec![json!({
        "name":"set_part",
        "description":"Save a polygonal extrusion with optional through holes and named component boxes. All dimensions are in millimetres.",
        "inputSchema":{
            "type":"object","additionalProperties":false,
            "properties":{"part":{
                "type":"object","additionalProperties":false,
                "properties":{
                    "name":{"type":"string","minLength":1,"maxLength":48},
                    "profile_mm":{"type":"array","minItems":3,"maxItems":24,"items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}},
                    "height_mm":{"type":"number","exclusiveMinimum":0,"maximum":100000},
                    "through_holes":{"type":"array","maxItems":16,"items":{"type":"object","additionalProperties":false,"properties":{
                        "center_mm":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},
                        "diameter_mm":{"type":"number","minimum":0.064}},"required":["center_mm","diameter_mm"]}},
                    "components":{"type":"array","maxItems":32,"items":{"type":"object","additionalProperties":false,"properties":{
                        "name":{"type":"string","minLength":1,"maxLength":48},
                        "min_mm":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                        "max_mm":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3}},"required":["name","min_mm","max_mm"]}}
                },
                "required":["name","profile_mm","height_mm"]
            }},
            "required":["part"]
        }
    })];

    let point = json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3});
    let session_id =
        json!({"type":"string","minLength":1,"maxLength":64,"pattern":"^[A-Za-z0-9_-]+$"});
    let pose = json!({"type":"object","propertyNames":session_id,"additionalProperties":{"type":"number"}});
    let limits = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}});
    let joint = json!({"type":"object","additionalProperties":false,
        "required":["id","item","kind","origin_mm","axis","limits","step"],
        "properties":{"id":session_id,"item":session_id,"kind":{"enum":["revolute","prismatic"]},
            "origin_mm":point,"axis":point,"limits":limits,"step":{"type":"number","exclusiveMinimum":0}}});
    let step_name = json!({"type":"string","minLength":1});
    let check_steps = json!({"type":"array","minItems":1,"maxItems":crate::checks::MAX_STEPS,"items":{"oneOf":[
        {"type":"object","additionalProperties":false,"required":["type","name","joint","target"],
            "properties":{"type":{"const":"motion"},"name":step_name,"joint":session_id,"target":{"type":"number"},"pose":pose}},
        {"type":"object","additionalProperties":false,"required":["type","name"],
            "properties":{"type":{"const":"clearance"},"name":step_name,"pose":pose}}
    ]}});
    tools.push(json!({"name":"analysis_snapshot","description":"Read versioned assembly inputs for an external analysis tool.","inputSchema":{"type":"object","additionalProperties":false}}));
    let checks = json!({"type":"object","maxProperties":crate::checks::MAX_CHECKS,"propertyNames":session_id,"additionalProperties":{
        "type":"object","additionalProperties":false,"required":["steps"],"properties":{"steps":check_steps}
    }});
    tools.push(json!({"name":"set_assembly","description":"Save the complete assembly in one request, including part placements and optional joints, pose, and named checks.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["assembly"],"properties":{
            "assembly":{"type":"object","additionalProperties":false,"required":["name","items"],"properties":{
                "name":{"type":"string","minLength":1,"maxLength":48},
                "joints":{"type":"array","items":joint},
                "pose":pose,
                "checks":checks,
                "items":{"type":"array","minItems":1,"maxItems":32,"items":{
                    "type":"object","additionalProperties":false,"required":["id","session"],"properties":{
                        "id":session_id,"session":session_id,"label":{"type":"string","minLength":1,"maxLength":48},
                        "translation_mm":point,"rotation_deg":point,
                        "parameter_overrides":{"type":"object","additionalProperties":{"type":"number"}}
                    }
                }}
            }}
        }}
    }));
    for (name, description, required, properties) in [
        (
            "set_joint",
            "Save a hinge or slide on a direct assembly item, including its complete nested branch.",
            json!(["joint"]),
            json!({"joint":joint}),
        ),
        (
            "set_pose",
            "Save joint positions in the active assembly. Omitted joints keep their positions.",
            json!(["pose"]),
            json!({"pose":pose}),
        ),
        (
            "check_assembly_clearance",
            "Check positive-volume overlap at a supplied or saved pose. Optional scopes select two disjoint sets of leaf or group placement paths to compare.",
            json!([]),
            json!({"pose":pose,"scopes":{
                "type":"object","additionalProperties":false,"required":["left","right"],
                "properties":{
                    "left":{"type":"array","minItems":1,"items":{"type":"string","minLength":1}},
                    "right":{"type":"array","minItems":1,"items":{"type":"string","minLength":1}}
                }
            }}),
        ),
        (
            "check_motion",
            "Sample the connected reachable range for a joint, starting at the supplied or saved pose.",
            json!(["joint"]),
            json!({"joint":session_id,"pose":pose}),
        ),
        (
            "set_check",
            "Save or replace an ordered motion and clearance check on the current assembly.",
            json!(["id", "steps"]),
            json!({"id":session_id,"steps":check_steps}),
        ),
        (
            "run_checks",
            "Run a named assembly check, or all saved checks when id is omitted. Reports whether the checks passed.",
            json!([]),
            json!({"id":session_id}),
        ),
        (
            "trace_parameter",
            "Find direct and transitive uses of a project parameter in definitions and saved numeric fields.",
            json!(["name"]),
            json!({"name":{"type":"string"}}),
        ),
    ] {
        tools.push(json!({"name":name,"description":description,"inputSchema":{
            "type":"object","additionalProperties":false,"required":required,"properties":properties}}));
    }
    let patches = json!({"type":"array","items":{"oneOf":[
        {"type":"object","additionalProperties":false,"required":["action","value"],
            "properties":{"action":{"const":"append"},"value":{"type":"object"}}},
        {"type":"object","additionalProperties":false,"required":["action","id","changes"],
            "properties":{"action":{"const":"update"},"id":session_id,"changes":{"type":"object"}}},
        {"type":"object","additionalProperties":false,"required":["action","id"],
            "properties":{"action":{"const":"remove"},"id":session_id}}
    ]}});
    tools.push(json!({"name":"patch_assembly","description":"Append, update, or remove assembly placements by stable ID.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["items"],"properties":{"items":patches}}}));
    let scalar = json!({"$ref":"#/$defs/scalar"});
    let definitions = json!({"scalar":{"oneOf":[
        {"type":"number"},
        {"type":"object","additionalProperties":false,"required":["param"],
            "properties":{"param":{"type":"string","pattern":"^[A-Za-z_][A-Za-z0-9_]*$"}}},
        {"type":"object","additionalProperties":false,"required":["expr"],
            "properties":{"expr":{"type":"array","prefixItems":[{"enum":["+","-","*","/"]},scalar,scalar],"minItems":3,"maxItems":3,"items":false}}}
    ]}});
    let solid_pair = json!({"type":"array","items":scalar,"minItems":2,"maxItems":2});
    let solid_point = json!({"type":"array","items":scalar,"minItems":3,"maxItems":3});
    let nonnegative = json!({"allOf":[scalar,{"if":{"type":"number"},"then":{"minimum":0}}]});
    let positive = json!({"allOf":[scalar,{"if":{"type":"number"},"then":{"exclusiveMinimum":0}}]});
    let section_properties = json!({
        "shape":{"const":"section_shell"},
        "sections":{"type":"array","minItems":2,"maxItems":crate::surface::MAX_SECTION_KNOTS,
            "items":{"type":"object","additionalProperties":false,"required":["id","points_mm"],"properties":{
                "id":session_id,"points_mm":{"type":"array","minItems":2,"maxItems":crate::surface::MAX_SECTION_KNOTS,"items":solid_point}
            }}},
        "subdivisions":{"type":"array","minItems":2,"maxItems":2,"default":[2,2],
            "items":{"type":"integer","minimum":1,"maximum":crate::surface::MAX_SECTION_DIVISIONS}},
        "thickness_mm":positive,
        "trim_ids":{"type":"object","additionalProperties":false,"required":["start","end","left","right"],
            "properties":{"start":session_id,"end":session_id,"left":session_id,"right":session_id}}
    });
    let primitive = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["shape","min_mm","max_mm"],
          "properties":{"shape":{"const":"box"},"min_mm":solid_point,"max_mm":solid_point,"radius_mm":nonnegative}},
        {"type":"object","additionalProperties":false,"required":["shape","center_mm","diameter_mm","z_mm"],
          "properties":{"shape":{"const":"cylinder"},"center_mm":solid_pair,"z_mm":solid_pair,"diameter_mm":positive}},
        {"type":"object","additionalProperties":false,"required":["shape","start_mm","end_mm","diameter_mm"],
          "properties":{"shape":{"const":"cylinder"},"start_mm":solid_point,"end_mm":solid_point,"diameter_mm":positive}},
        {"type":"object","additionalProperties":false,"required":["shape","sections","thickness_mm"],
          "properties":section_properties},
        {"type":"object","additionalProperties":false,"required":["shape","solid"],
          "properties":{"shape":{"const":"construction"},"solid":{"$ref":"#/$defs/solid"},"source_session":session_id}},
        {"type":"object","additionalProperties":false,"required":["shape","source","padding_mm"],
          "properties":{"shape":{"const":"padded"},"source":{"$ref":"#/$defs/primitive"},"padding_mm":nonnegative}}
    ]});
    let operation = json!({
        "type":"object","additionalProperties":false,"required":["op","tool"],
        "properties":{
            "op":{"enum":["add","subtract","intersect"]},"tool":{"$ref":"#/$defs/primitive"},
            "id":session_id,
            "datum_refs":{"type":"object","additionalProperties":false,"required":["x","y"],
                "properties":{"x":session_id,"y":session_id}}
        },
        "if":{"required":["datum_refs"]},
        "then":{"properties":{"op":{"const":"subtract"},"tool":{"properties":{"shape":{"const":"cylinder"}}}}}
    });
    let solid = json!({
        "type":"object","additionalProperties":false,"required":["name","base","operations"],"properties":{
            "name":{"type":"string","minLength":1,"maxLength":48},"base":{"$ref":"#/$defs/primitive"},
            "operations":{"type":"array","maxItems":64,"items":{"$ref":"#/$defs/operation"}},
            "datum_edges":{"type":"array","items":{"type":"object","additionalProperties":false,
                "required":["id","from_mm","to_mm"],"properties":{
                    "id":session_id,"label":{"type":"string","minLength":1,"maxLength":48},
                    "from_mm":solid_point,"to_mm":solid_point
                }
            }}
        }
    });
    let mut solid_definitions = definitions.clone();
    solid_definitions["primitive"] = primitive;
    solid_definitions["operation"] = operation;
    solid_definitions["solid"] = solid;
    tools.push(json!({"name":"set_solid","description":"Save an editable solid built by adding, subtracting, or intersecting primitives, embedded recipes, and padded shapes. Numeric fields accept parameters and expressions.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":solid_definitions,"required":["solid"],
            "properties":{"solid":{"$ref":"#/$defs/solid"}}}}));
    let mut solid_patches = patches;
    solid_patches["items"]["oneOf"][0]["properties"]["value"] = json!({"$ref":"#/$defs/operation"});
    let base_patch = json!({"type":"object","description":"Merge fields into the current base. To change its shape, supply a complete replacement primitive.","properties":{
        "shape":{"enum":["box","cylinder","section_shell","construction","padded"]},"solid":{"$ref":"#/$defs/solid"},
        "source":{"$ref":"#/$defs/primitive"},"padding_mm":nonnegative,"source_session":session_id,
        "thickness_mm":positive,
        "sections":section_properties["sections"],"subdivisions":section_properties["subdivisions"],"trim_ids":section_properties["trim_ids"]
    }});
    tools.push(json!({"name":"patch_solid","description":"Update base fields or ordered operations by stable ID while preserving unrelated recipe expressions.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":solid_definitions,
            "properties":{"base":base_patch,"operations":solid_patches}}}));
    tools.push(json!({"name":"boolean_solid","description":"Append a union, subtraction, or intersection using a snapshot of another constructed solid in the same XYZ datum. Optional uniform outward padding applies to the operand before the boolean.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,"required":["op","other_session"],
            "properties":{"op":{"enum":["union","subtract","intersect"]},"other_session":session_id,"id":session_id,"padding_mm":nonnegative}}}));
    tools.push(json!({"name":"refresh_boolean_operand","description":"Replace an embedded operand by operation ID with its current source recipe while preserving padding. Use other_session to adopt a source for an older snapshot or choose a new source.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["id"],
            "properties":{"id":session_id,"other_session":session_id}}}));
    tools.push(json!({"name":"pad_solid","description":"Wrap the current constructed solid in a uniform outward faceted offset; keep its original recipe and parameter expressions embedded.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,"required":["padding_mm"],
            "properties":{"padding_mm":nonnegative}}}));
    tools.push(json!({"name":"set_parameters","description":"Add or change project-wide parameter definitions. Validates every parameterised source solid before saving.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,"required":["parameters"],"properties":{
            "parameters":{"type":"object","minProperties":1,"propertyNames":{"pattern":"^[A-Za-z_][A-Za-z0-9_]*$"},"additionalProperties":scalar}
        }}
    }));
    tools.push(json!({"name":"check_interference","description":"Check volume overlap between the current constructed solid and another saved session in the same XYZ datum.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["other_session"],
            "properties":{"other_session":{"type":"string","minLength":1,"maxLength":64}}}
    }));
    tools.push(json!({"name":"inspect_fastener","description":"Look up a metric size and its nominal ISO 273 clearance holes plus ISO 4762 socket head dimensions where available.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["size"],
            "properties":{"size":{"type":"string","minLength":1,"examples":["M2.5"]}}}
    }));
    let bore_reference = json!({
        "type":"object","additionalProperties":false,"required":["session","operation"],
        "properties":{"session":session_id,"operation":{"type":"integer","minimum":1,
            "description":"1-based cylinder subtraction index in inspect's solid.operations"}}
    });
    tools.push(json!({"name":"check_fastener_join","description":"Check a socket head screw and pilot bore in two constructed parts in the same XYZ datum. Samples both bores along +Z.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["join"],"properties":{
            "join":{"type":"object","additionalProperties":false,
                "required":["size","clearance","receiver","seat_z_mm","interface_z_mm","screw_length_mm","min_wall_mm"],
                "properties":{
                    "size":{"type":"string","minLength":1,"examples":["M2.5"]},
                    "series":{"enum":["fine","medium","coarse"],"default":"medium"},
                    "clearance":bore_reference,"receiver":bore_reference,
                    "seat_z_mm":{"type":"number"},"interface_z_mm":{"type":"number"},
                    "screw_length_mm":{"type":"number","exclusiveMinimum":0},
                    "min_wall_mm":{"type":"number","exclusiveMinimum":0}
                }
            }
        }}
    }));

    for (name, description) in [
        (
            "inspect",
            "Read the saved part and its overall XYZ dimensions.",
        ),
        (
            "list_parameters",
            "List the shared project parameter definitions and their resolved values.",
        ),
        (
            "list_fasteners",
            "List available metric fastener sizes grouped by reference standard.",
        ),
        (
            "list_elements",
            "List base, through-hole and component IDs and XYZ bounds in the saved model datum.",
        ),
        (
            "list_sessions",
            "List saved CAD session IDs in the current project.",
        ),
        (
            "list_folders",
            "List project browser folder assignments and unfiled CAD sessions.",
        ),
        ("list_trash", "List workspaces in project Trash."),
        (
            "trash_workspace",
            "Move the current workspace and its files to Trash. Refuses workspaces used by active assemblies.",
        ),
        (
            "restore_workspace",
            "Return the current session from Trash to the project. Refuses naming conflicts or unavailable assembly sources.",
        ),
    ] {
        tools.push(json!({"name":name,"description":description,"inputSchema":{"type":"object","additionalProperties":false}}));
    }

    let feature_id =
        json!({"type":"string","minLength":1,"description":"Feature ID returned by list_features"});
    let placement = json!({"type":"string","minLength":1,"description":"Optional leaf placement ID in the current assembly. Results use the evaluated part's local coordinates."});
    tools.push(json!({"name":"list_features","description":"List measurable features, dimensions, witness points, and CAD snap geometry in a part or assembly placement.",
        "inputSchema":{"type":"object","additionalProperties":false,"properties":{"placement":placement}}}));
    tools.push(json!({"name":"measure_features","description":"Measure between two compatible features in a source part, such as hole center spacing or rim-to-edge clearance.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["from","to"],
            "properties":{"from":feature_id,"to":feature_id,"placement":placement}}
    }));

    tools.push(json!({"name":"set_folder","description":"Assign the current saved model to a project browser folder. Use an empty string for Unfiled.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["folder"],
            "properties":{"folder":{"type":"string","maxLength":240,"examples":["Pi 4B/Enclosure",""]}}}
    }));

    for (name, description, fields) in [
        (
            "inspect_element",
            "Read one element's geometry, XYZ bounds and dimensions. Discover IDs with list_elements.",
            &["id"][..],
        ),
        (
            "measure_elements",
            "Compare two elements along X, Y and Z using axis-aligned bounds. Returns signed center and edge deltas plus projected gaps and overlaps.",
            &["from", "to"][..],
        ),
    ] {
        let mut properties = serde_json::Map::new();
        for &field in fields {
            properties.insert(field.into(), json!({"type":"string","minLength":1,"description":"Element ID returned by list_elements"}));
        }

        tools.push(json!({"name":name,"description":description,"inputSchema":{
            "type":"object","additionalProperties":false,"properties":properties,"required":fields
        }}));
    }

    let output_path = json!({"type":"string","minLength":1,
        "description":"Optional export path. Relative paths are resolved from the project directory."});
    for (name, description, properties) in [
        (
            "export_step",
            "Write the saved solids to a STEP AP214 file.",
            json!({"output_path":output_path}),
        ),
        (
            "export_drawing",
            "Write a dimensioned A4 engineering drawing as SVG.",
            json!({"output_path":output_path}),
        ),
        (
            "export_stl",
            "Write a constructed solid to STL in millimetres with its bottom on the print bed.",
            json!({"output_path":output_path,"flip":{"type":"boolean","description":"Rotate 180 degrees around X before placing the solid on the bed"}}),
        ),
    ] {
        tools.push(json!({"name":name,"description":description,
            "inputSchema":{"type":"object","additionalProperties":false,"properties":properties}
        }));
    }

    tools.push(
        json!({"name":"help","description":"List CAD commands or look up one command by name.",
            "inputSchema":{"type":"object","additionalProperties":false,
                "properties":{"topic":{"type":"string","minLength":1}}}
        }),
    );
    tools.push(json!({"name":"batch","description":"Execute 1 to 1024 editor requests in order. Stops on the first failure and retains earlier successful edits.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["commands"],
            "properties":{"commands":{"type":"array","minItems":1,"maxItems":MAX_BATCH_COMMANDS,
                "items":{"type":"object","required":["command"],"properties":{"command":{"type":"string","minLength":1}}}}}}
    }));
    let project_step = json!({"type":"object","additionalProperties":false,"required":["session","request"],
        "properties":{"session":session_id,"request":{"type":"object","required":["command"],
            "properties":{"command":{"type":"string","minLength":1}}}}});
    tools.push(json!({"name":"project_batch","description":"Execute commands across explicitly named sessions of this project. A failed command or failed saved check stops later steps. Earlier edits stay applied.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["commands"],
            "properties":{"commands":{"type":"array","minItems":1,"maxItems":MAX_BATCH_COMMANDS,
                "items":project_step}}}
    }));

    Value::Array(tools)
}

pub(crate) fn command_schema(topic: &str) -> Result<Value, String> {
    let Value::Array(tools) = catalog() else {
        return Err("Could not load command catalog".into());
    };
    tools
        .into_iter()
        .find(|tool| tool["name"] == topic)
        .ok_or_else(|| {
            format!("Unknown command '{topic}'. Call help without a topic to list commands.")
        })
}

pub(crate) fn serve(directory: &Path, mut recorder: Option<&mut Recording>) -> Result<(), String> {
    let catalog = catalog();
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|error| error.to_string())?;
        if line.trim().is_empty() {
            continue;
        }

        let reply = match serde_json::from_str(&line) {
            Ok(request) => dispatch(directory, &catalog, &request, recorder.as_deref_mut()),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };

        if let Some(reply) = reply {
            writeln!(output, "{reply}")
                .and_then(|()| output.flush())
                .map_err(|error| error.to_string())?;
        }
    }

    Ok(())
}

fn dispatch(
    directory: &Path,
    catalog: &Value,
    request: &Value,
    recorder: Option<&mut Recording>,
) -> Option<Value> {
    let id = &request["id"];
    let error =
        |code, message| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return Some(error(-32600, "Invalid request"));
    }

    request.get("id")?;
    if !id.is_string() && !id.is_i64() && !id.is_u64() {
        return Some(error(-32600, "Invalid request ID"));
    }

    let params = &request["params"];
    let result = match request["method"].as_str().unwrap() {
        "initialize" => {
            let version = match params["protocolVersion"].as_str() {
                Some(version @ ("2025-11-25" | "2025-06-18" | "2025-03-26" | "2024-11-05")) => {
                    version
                }
                Some(_) => "2025-11-25",
                None => return Some(error(-32602, "Expected protocolVersion")),
            };
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"atk-cad","version":env!("CARGO_PKG_VERSION")},
                "instructions":"Batch commands with known inputs. Use project_batch for ordered commands across named sessions. Split batches when later inputs depend on returned data. Use list_sessions to discover saved models and help to look up command schemas."})
        }
        "ping" => json!({}),
        "tools/list" if params.get("cursor").is_none() => json!({"tools":catalog}),
        "tools/list" => return Some(error(-32602, "Invalid cursor")),
        "tools/call" => {
            let name = &params["name"];
            let known = catalog
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == *name);
            if !known {
                return Some(error(-32602, "Unknown tool"));
            }

            let mut arguments = match params.get("arguments") {
                Some(Value::Object(arguments)) => arguments.clone(),
                Some(_) => return Some(error(-32602, "Expected an arguments object")),
                None => serde_json::Map::new(),
            };
            if arguments.insert("command".into(), name.clone()).is_some() {
                return Some(error(-32602, "Use the MCP tool name to select the command"));
            }

            let reply = execute_request(directory, Value::Object(arguments), recorder);
            json!({"content":[{"type":"text","text":reply.to_string()}],
                "structuredContent":reply,"isError":reply["ok"] == false})
        }
        _ => return Some(error(-32601, "Method not found")),
    };

    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
