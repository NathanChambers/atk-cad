use crate::cli::{MAX_BATCH_COMMANDS, execute_client_request};
use crate::editor_jobs;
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
    tools.extend([
        json!({"name":"list_viewer_sessions","description":"List live CAD viewer tabs for this project. Use when the user refers to an onscreen selection.","inputSchema":{"type":"object","additionalProperties":false}}),
        json!({"name":"viewer_context","description":"Read a CAD viewer tab's current camera, mode, selected placements and region, and visible geometry. Omit id only when one tab is active.","inputSchema":{"type":"object","properties":{"id":{"type":"string"}},"additionalProperties":false}}),
        json!({"name":"list_viewer_snapshots","description":"List named CAD viewer snapshots saved in this project.","inputSchema":{"type":"object","additionalProperties":false}}),
        json!({"name":"viewer_snapshot","description":"Read a named CAD viewer snapshot by its ID and check whether its model revision is stale.","inputSchema":{"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}}),
    ]);
    let session_id =
        json!({"type":"string","minLength":1,"maxLength":64,"pattern":"^[A-Za-z0-9_-]+$"});
    let pose = json!({"type":"object","propertyNames":session_id,"additionalProperties":{"type":"number"}});
    let limits = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}});
    let joint = json!({"type":"object","additionalProperties":false,
        "required":["id","item","kind","origin_mm","axis","limits","step"],
        "properties":{"id":session_id,"item":session_id,"kind":{"enum":["revolute","prismatic"]},
            "origin_mm":point,"axis":point,"limits":limits,"step":{"type":"number","exclusiveMinimum":0}}});
    let step_name = json!({"type":"string","minLength":1});
    let access_paths = json!({"type":"array","minItems":1,"items":step_name});
    let initial_contact = json!({"type":"object","additionalProperties":false,
        "required":["id","moving","obstacle","region_mm","max_volume_mm3"],"properties":{
            "id":session_id,"moving":step_name,"obstacle":step_name,
            "region_mm":{"type":"object","additionalProperties":false,"required":["min","max"],
                "properties":{"min":point,"max":point}},
            "max_volume_mm3":{"type":"number","exclusiveMinimum":0}}});
    tools.push(json!({"name":"check_service_access",
        "description":"Check a continuous straight translation of installed parts or service tool envelopes against selected obstacles at the assembly pose.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["access"],"properties":{
            "access":{"type":"object","additionalProperties":false,
                "required":["moving","obstacles","translation_mm"],"properties":{
                    "moving":access_paths,"obstacles":access_paths,"translation_mm":point,"pose":pose,
                    "pose_cases":{"type":"object","maxProperties":32,"propertyNames":session_id,"additionalProperties":pose},
                    "initial_contacts":{"type":"array","items":initial_contact}}}
        }}
    }));
    tools.push(json!({"name":"import_step","description":"Import one watertight STEP solid as tessellated geometry. Requires a configured local ParaView pvpython provider.",
        "inputSchema":{"type":"object","additionalProperties":false,
            "required":["source_path","name","units","rotation_deg"],"properties":{
                "source_path":step_name,"name":{"type":"string","minLength":1,"maxLength":48},
                "units":{"const":"step_context"},"rotation_deg":point,"translation_mm":point
            }}}));
    let stack_member = json!({"type":"object","additionalProperties":false,"required":["id","placement"],
        "properties":{"id":session_id,"placement":step_name,"span_feature":session_id,
            "bore_feature":session_id,"support":{"type":"boolean"}}});
    tools.push(json!({"name":"check_joint_stack","description":"Measure an installed stack of named solid placements along the pin grip axis, including bore alignment, ordered seating gaps, support span and thread projection.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["stack"],"properties":{
            "stack":{"type":"object","additionalProperties":false,"required":["pin","stack","locknut"],
                "properties":{"pin":{"type":"object","additionalProperties":false,"required":["placement","thread_feature"],
                    "properties":{"placement":step_name,"grip_feature":session_id,"thread_feature":session_id}},
                    "stack":{"type":"array","minItems":1,"maxItems":64,"items":stack_member},"locknut":stack_member,
                    "projection_tolerances":{"type":"object","additionalProperties":false,
                        "required":["tip_offset_mm","locknut_face_offset_mm"],
                        "properties":{"tip_offset_mm":limits,"locknut_face_offset_mm":limits}},
                    "pose":pose}}
        }}
    }));
    let mounting_datum = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind","origin_mm"],
          "properties":{"kind":{"const":"point"},"origin_mm":point}},
        {"type":"object","additionalProperties":false,"required":["kind","origin_mm","direction"],
          "properties":{"kind":{"const":"axis"},"origin_mm":point,"direction":point}},
        {"type":"object","additionalProperties":false,"required":["kind","origin_mm","normal"],
          "properties":{"kind":{"const":"plane"},"origin_mm":point,"normal":point}}
    ]});
    tools.push(json!({"name":"set_part_spec","description":"Replace the manufacturing and sourcing specification for this saved part.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["spec"],"properties":{
            "spec":{"type":"object","additionalProperties":false,"properties":{
                "representation":{"enum":["modeled","envelope"]},"material":step_name,"process":step_name,
                "supplier":{"type":"object","additionalProperties":false,"required":["manufacturer","part_number"],"properties":{
                    "manufacturer":step_name,"part_number":step_name,"revision":step_name,"source":step_name}},
                "mounting_datums":{"type":"object","propertyNames":session_id,"additionalProperties":mounting_datum},
                "critical_dimensions":{"type":"object","propertyNames":session_id,"additionalProperties":{
                    "type":"object","additionalProperties":false,"required":["nominal_mm"],"properties":{
                        "nominal_mm":{"type":"number"},"limits_mm":limits,"fit":step_name,"inspection":step_name}}}
            }}
        }}}));
    tools.push(json!({"name":"part_report","description":"Read the saved part's manufacturing and sourcing specification. Returns null spec when no specification is saved.",
        "inputSchema":{"type":"object","additionalProperties":false}}));
    let check_steps = json!({"type":"array","minItems":1,"maxItems":crate::checks::MAX_STEPS,"items":{"oneOf":[
        {"type":"object","additionalProperties":false,"required":["type","name","joint","target"],
            "properties":{"type":{"const":"motion"},"name":step_name,"joint":session_id,"target":{"type":"number"},"pose":pose}},
        {"type":"object","additionalProperties":false,"required":["type","name"],
            "properties":{"type":{"const":"clearance"},"name":step_name,"pose":pose}}
    ]}});
    tools.push(json!({"name":"mesh_snapshot","description":"Read world-space CAD preview triangles in millimetres per resolved placement with transforms and part specifications. Static geometry only, no editable constraints.","inputSchema":{"type":"object","additionalProperties":false}}));
    tools.push(json!({"name":"analysis_snapshot","description":"Read revisioned assembly inputs for an external analysis tool, including placement paths, resolved transforms, and named datum bindings.","inputSchema":{"type":"object","additionalProperties":false}}));
    tools.push(json!({"name":"register_kinematics","description":"Save a version 1 external kinematics bundle under a run ID for the current assembly snapshot. Identical retries are idempotent.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["id","bundle"],"properties":{
            "id":session_id,"bundle":{"type":"object","description":"Kinematics bundle with source snapshot identity, solver, case, geometry, sweep, metric and overlay definitions, and samples."}}}}));
    tools.push(json!({"name":"list_kinematics","description":"List saved external kinematics runs and their current source status for the selected session.",
        "inputSchema":{"type":"object","additionalProperties":false}}));
    tools.push(json!({"name":"inspect_kinematics","description":"Read a saved kinematics bundle and determine whether its assembly source is current, stale, or unavailable.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["id"],"properties":{"id":session_id}}}));
    tools.push(json!({"name":"assembly_bom","description":"List sourced, custom and unspecified components from an assembly or selected nested placement paths. Count matching source sessions and parameter variants together.",
        "inputSchema":{"type":"object","additionalProperties":false,"properties":{
            "placements":{"type":"array","items":{"type":"string","minLength":1}}}}}));
    let checks = json!({"type":"object","maxProperties":crate::checks::MAX_CHECKS,"propertyNames":session_id,"additionalProperties":{
        "type":"object","additionalProperties":false,"required":["steps"],"properties":{"steps":check_steps}
    }});
    tools.push(json!({"name":"set_assembly","description":"Save the complete assembly, including placements and optional joints, pose, and named checks. Use datum_axis when a placement must follow a named axis defined with set_datums. Use datum_parameters when a source dimension must follow a named axis length. Give each placement its own ID and use parameter_overrides for fixed numeric values.",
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
                        "parameter_overrides":{"type":"object","description":"Numeric values for existing project parameters used by this placement's source solid. Omitted parameters inherit project values.","additionalProperties":{"type":"number"}},
                        "datum_axis":session_id,
                        "datum_parameters":{"type":"object","description":"Maps source parameter names to named datum axes whose lengths are rounded to the 0.001 mm geometry grid.","additionalProperties":session_id}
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
            "query_surroundings",
            "Find neighbours of a leaf placement by minimum solid gap in mm at the saved or supplied pose. Restrict within to placement paths to avoid loading other branches. Returns assembly-space bounds, target frame and overlap flags.",
            json!(["placement","radius_mm"]),
            json!({"pose":pose,"placement":{"type":"string","minLength":1},"radius_mm":{"type":"number","minimum":0},"within":{"type":"array","items":{"type":"string","minLength":1}}}),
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
    tools.push(json!({"name":"patch_assembly","description":"Append, update, or remove assembly placements by stable ID. Use datum_axis to make a placement follow a named project datum axis, datum_parameters to make source dimensions follow named axis lengths, and parameter_overrides for fixed numeric values.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["items"],"properties":{"items":patches,"response":{"enum":["minimal","changes","full"]}}}}));
    tools.push(json!({"name":"place_by_datum","description":"Place a part at a named mounting datum of a direct assembly item at the saved pose. Supply an explicit assembly rotation.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["placement"],"properties":{
            "placement":{"type":"object","additionalProperties":false,
                "required":["id","session","source_datum","target_item","target_datum","rotation_deg"],
                "properties":{"id":session_id,"session":session_id,"label":{"type":"string","minLength":1,"maxLength":48},
                  "source_datum":session_id,"target_item":session_id,"target_datum":session_id,
                  "rotation_deg":point,"alignment":{"enum":["same","opposed"]}}}
        }}}));
    let scalar = json!({"$ref":"#/$defs/scalar"});
    let definitions = json!({"scalar":{"oneOf":[
        {"type":"number"},
        {"type":"object","additionalProperties":false,"required":["param"],
            "properties":{"param":{"type":"string","pattern":"^[A-Za-z_][A-Za-z0-9_]*$"}}},
        {"type":"object","additionalProperties":false,"required":["expr"],
            "properties":{"expr":{"type":"array","prefixItems":[{"enum":["+","-","*","/"]},scalar,scalar],"minItems":3,"maxItems":3,"items":false}}}
    ]}});
    let datum_length_reference = json!({"type":"object","additionalProperties":false,"required":["datum_ref","field"],
        "properties":{"datum_ref":session_id,"field":{"const":"length_mm"}}});
    let geometry_scalar = json!({"oneOf":[scalar,datum_length_reference]});
    let solid_pair = json!({"type":"array","items":geometry_scalar,"minItems":2,"maxItems":2});
    let node_id = json!({"type":"string","pattern":"^[A-Za-z0-9-]{1,64}$"});
    let point_expression = json!({"oneOf":[
        {"type":"array","items":scalar,"minItems":3,"maxItems":3},
        {"type":"object","additionalProperties":false,"required":["node"],"properties":{"node":node_id}}
    ]});
    let datum_point_reference = json!({"type":"object","additionalProperties":false,"required":["datum_ref"],
        "properties":{"datum_ref":session_id,"field":{"enum":["position_mm","origin_mm"]}}});
    let solid_point = json!({"oneOf":[
        {"type":"array","items":geometry_scalar,"minItems":3,"maxItems":3},
        {"type":"object","additionalProperties":false,"required":["node"],"properties":{"node":node_id}},
        datum_point_reference
    ]});
    let nonnegative = json!({"allOf":[geometry_scalar,{"if":{"type":"number"},"then":{"minimum":0}}]});
    let positive = json!({"allOf":[geometry_scalar,{"if":{"type":"number"},"then":{"exclusiveMinimum":0}}]});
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
    let tube_cut = json!({"type":"object","additionalProperties":false,"required":["setback_mm","angle_deg"],
        "properties":{"setback_mm":nonnegative,"angle_deg":scalar,"clock_deg":scalar}});
    let tube_dimensions = json!([
        {"required":["diameter_mm","wall_mm"],"not":{"required":["stock_ref"]}},
        {"required":["stock_ref"],"not":{"anyOf":[{"required":["diameter_mm"]},{"required":["wall_mm"]},{"required":["stock"]}]}}
    ]);
    let tube_stock = json!({"type":"object","additionalProperties":false,"required":["reference","material_grade","condition"],
        "properties":{"reference":{"type":"string","minLength":1},"material_grade":{"type":"string","minLength":1},
            "condition":{"type":"string","minLength":1}}});
    let rod_steps = json!({"type":"array","minItems":1,"maxItems":32,"items":{
    "type":"object","additionalProperties":false,"required":["id","span_mm","diameter_mm"],
    "properties":{"id":session_id,"span_mm":solid_pair,"diameter_mm":positive,
        "finish":{"oneOf":[
            {"type":"object","additionalProperties":false,"required":["kind"],
                    "dependentRequired":{"clock_deg":["across_flats_mm"]},
                    "properties":{"kind":{"const":"grip"},"across_flats_mm":positive,"clock_deg":scalar}},
            {"type":"object","additionalProperties":false,
                "required":["kind","designation","hand","engagement_length_mm"],
                "properties":{"kind":{"const":"thread"},"designation":{"type":"string","minLength":1,"maxLength":80},
                    "hand":{"enum":["left","right"]},"engagement_length_mm":positive}}
        ]}}}});
    let vector = json!({"type":"array","items":scalar,"minItems":3,"maxItems":3});
    let imported_step = json!({"type":"object","additionalProperties":false,"required":["shape","source","rotation_deg","translation_mm","mesh"],"properties":{
        "shape":{"const":"imported_step"},"rotation_deg":point,"translation_mm":point,
        "source":{"type":"object","additionalProperties":false,"required":["file_name","sha256","units"],
            "properties":{"file_name":step_name,"sha256":{"type":"string","pattern":"^[a-f0-9]{64}$"},"units":{"const":"step_context"}}},
        "mesh":{"type":"object","additionalProperties":false,"required":["vertices_mm","triangles"],"properties":{
            "vertices_mm":{"type":"array","minItems":1,"maxItems":600000,"items":point},
            "triangles":{"type":"array","minItems":1,"maxItems":200000,"items":{
                "type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":0}}}
        }}
    }});
    let mirror_hand = json!({"type":"string","enum":["preserve","reverse"]});
    let primitive = json!({"oneOf":[
        imported_step,
        {"type":"object","additionalProperties":false,"required":["shape","min_mm","max_mm"],
          "properties":{"shape":{"const":"box"},"min_mm":solid_point,"max_mm":solid_point,"radius_mm":nonnegative}},
        {"type":"object","additionalProperties":false,"required":["shape","origin_mm","size_mm","x_axis","y_axis"],
          "properties":{"shape":{"const":"oriented_box"},"origin_mm":solid_point,"size_mm":vector,
            "x_axis":vector,"y_axis":vector,"radius_mm":nonnegative}},
        {"type":"object","additionalProperties":false,"required":["shape","center_mm","diameter_mm","z_mm"],
          "properties":{"shape":{"const":"cylinder"},"center_mm":solid_pair,"z_mm":solid_pair,"diameter_mm":positive}},
        {"type":"object","additionalProperties":false,"required":["shape","start_mm","end_mm","diameter_mm"],
          "properties":{"shape":{"const":"cylinder"},"start_mm":solid_point,"end_mm":solid_point,"diameter_mm":positive}},
        {"type":"object","additionalProperties":false,"required":["shape","origin_mm","axis","sections"],
          "properties":{"shape":{"const":"coaxial_profile"},"origin_mm":solid_point,
            "axis":{"type":"array","items":scalar,"minItems":3,"maxItems":3},
            "sections":{"type":"array","minItems":1,"maxItems":32,"items":{
                "type":"object","additionalProperties":false,"required":["id","span_mm","diameter_mm"],
                "properties":{"id":session_id,"span_mm":solid_pair,"diameter_mm":positive}
            }}}},
        {"type":"object","additionalProperties":false,"required":["shape","origin_mm","axis","steps"],
          "properties":{"shape":{"const":"stepped_rod"},"origin_mm":solid_point,
            "axis":{"type":"array","items":scalar,"minItems":3,"maxItems":3},"steps":rod_steps}},
        {"type":"object","additionalProperties":false,"required":["shape","source_session","solid","plane_origin_mm","normal","thread_hand"],
          "properties":{"shape":{"const":"mirrored_solid"},"source_session":session_id,"solid":{"$ref":"#/$defs/solid"},
            "plane_origin_mm":solid_point,"normal":vector,"thread_hand":mirror_hand}},
        {"type":"object","additionalProperties":false,"required":["shape","start_mm","end_mm"],
          "oneOf":tube_dimensions,
          "properties":{"shape":{"const":"round_tube"},"start_mm":solid_point,"end_mm":solid_point,"diameter_mm":positive,"wall_mm":positive,
            "stock_ref":session_id,"start_cut":tube_cut,"end_cut":tube_cut,"stock":tube_stock}},
        {"type":"object","additionalProperties":false,"required":["shape","start_mm","corner_mm","end_mm","bend_radius_mm"],
          "oneOf":tube_dimensions,
          "properties":{"shape":{"const":"bent_round_tube"},"start_mm":solid_point,"corner_mm":solid_point,"end_mm":solid_point,
            "bend_radius_mm":positive,"diameter_mm":positive,"wall_mm":positive,"stock_ref":session_id,"stock":tube_stock}},
        {"type":"object","additionalProperties":false,"required":["shape","loop_mm","thickness_mm"],
          "properties":{"shape":{"const":"planar_panel"},"loop_mm":{"type":"array","minItems":3,"maxItems":24,"items":solid_point},"thickness_mm":positive}},
        {"type":"object","additionalProperties":false,"required":["shape","sections","thickness_mm"],
          "properties":section_properties},
        {"type":"object","additionalProperties":false,"required":["shape","solid"],
          "properties":{"shape":{"const":"construction"},"solid":{"$ref":"#/$defs/solid"},"source_session":session_id,
            "fishmouth_allowance_mm":nonnegative}},
        {"type":"object","additionalProperties":false,"required":["shape","source","padding_mm"],
          "properties":{"shape":{"const":"padded"},"source":{"$ref":"#/$defs/primitive"},"padding_mm":nonnegative}}
    ]});
    let boolean_operation = json!({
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
    let edge = json!({"type":"object","additionalProperties":false,
        "required":["start_mm","end_mm","inward_normals"],
        "properties":{"start_mm":solid_point,"end_mm":solid_point,
            "inward_normals":{"type":"array","items":vector,"minItems":2,"maxItems":2}}});
    let operation = json!({"oneOf":[boolean_operation,{
        "type":"object","additionalProperties":false,"required":["op","id","origin_mm","normal"],
        "properties":{"op":{"const":"planar_trim"},"id":session_id,"origin_mm":solid_point,
            "normal":vector,"offset_mm":scalar,"face_reference":{"type":"object","additionalProperties":false,
                "required":["host_session","datum"],"properties":{"host_session":session_id,"datum":session_id}}}
    },{
        "type":"object","additionalProperties":false,
        "required":["op","id","origin_mm","inward_normals","setbacks_mm"],
        "properties":{"op":{"const":"corner_chamfer"},"id":session_id,"origin_mm":solid_point,
            "inward_normals":{"type":"array","items":vector,"minItems":2,"maxItems":2},
            "setbacks_mm":solid_pair}
    },{
        "type":"object","additionalProperties":false,"required":["op","id","edge","setbacks_mm"],
        "properties":{"op":{"const":"edge_chamfer"},"id":session_id,"edge":edge,"setbacks_mm":solid_pair}
    },{
        "type":"object","additionalProperties":false,"required":["op","id","edge","radius_mm"],
        "properties":{"op":{"const":"edge_fillet"},"id":session_id,"edge":edge,"radius_mm":positive}
    }]});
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
    tools.push(json!({"name":"set_solid","description":"Save an editable solid built by adding, subtracting, or intersecting primitives, embedded recipes, and padded shapes. Use parameters and expressions for dimensions and shared project nodes from set_nodes for points used by solid geometry. To make a component follow a mounting frame, bind its assembly placement with datum_axis and use datum_parameters for dimensions driven by an axis length.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":solid_definitions,"required":["solid"],
            "properties":{"solid":{"$ref":"#/$defs/solid"}}}}));
    let mut solid_patches = patches;
    solid_patches["items"]["oneOf"][0]["properties"]["value"] = json!({"$ref":"#/$defs/operation"});
    let base_patch = json!({"type":"object","description":"Merge fields into the current base. To change its shape, supply a complete replacement primitive.","properties":{
        "shape":{"enum":["box","oriented_box","cylinder","coaxial_profile","stepped_rod","mirrored_solid","imported_step","round_tube","bent_round_tube","planar_panel","section_shell","construction","padded"]},"solid":{"$ref":"#/$defs/solid"},
        "source":{"$ref":"#/$defs/primitive"},"padding_mm":nonnegative,"source_session":session_id,
        "thickness_mm":positive,"size_mm":vector,"x_axis":vector,"y_axis":vector,
        "origin_mm":solid_point,"axis":{"type":"array","items":scalar,"minItems":3,"maxItems":3},"steps":rod_steps,
        "plane_origin_mm":solid_point,"normal":vector,"thread_hand":mirror_hand,
        "start_mm":solid_point,"end_mm":solid_point,"diameter_mm":positive,"wall_mm":positive,
        "corner_mm":solid_point,"bend_radius_mm":positive,
        "loop_mm":{"type":"array","minItems":3,"maxItems":24,"items":solid_point},
        "sections":section_properties["sections"],"subdivisions":section_properties["subdivisions"],"trim_ids":section_properties["trim_ids"]
    }});
    tools.push(json!({"name":"patch_solid","description":"Update base fields or ordered operations by stable ID while preserving unrelated recipe expressions.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":solid_definitions,
            "properties":{"base":base_patch,"operations":solid_patches,"response":{"enum":["minimal","changes","full"]}}}}));
    tools.push(json!({"name":"pattern_holes","description":"Append equally spaced cylindrical cuts to a saved solid. Axis x/y/z uses centre in YZ/ZX/XY respectively. IDs prefix-1 through prefix-count remain independently editable. Defaults to changes.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["pattern"],"properties":{
            "response":{"enum":["minimal","changes","full"]},
            "pattern":{"type":"object","additionalProperties":false,
                "required":["prefix","count","axis","center_mm","span_mm","bolt_circle_mm","diameter_mm"],
                "properties":{"prefix":session_id,"count":{"type":"integer","minimum":2,"maximum":256},
                    "axis":{"enum":["x","y","z"]},"center_mm":limits,"span_mm":limits,
                    "bolt_circle_mm":{"type":"number","exclusiveMinimum":0},"diameter_mm":{"type":"number","exclusiveMinimum":0},"start_deg":{"type":"number"}}
            }
        }}}));
    tools.push(json!({"name":"boolean_solid","description":"Append a union, subtraction, or intersection using a snapshot of another constructed solid in the same XYZ datum. Optional uniform outward padding applies to the operand before the boolean.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,"required":["op","other_session"],
            "properties":{"op":{"enum":["union","subtract","intersect"]},"other_session":session_id,"id":session_id,"padding_mm":nonnegative}}}));
    tools.push(json!({"name":"trim_to_datum","description":"Create or refresh a trim linked to a host part specification's plane datum in a shared frame.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["id","host_session","datum","offset_mm","keep_normal_side"],
            "properties":{"id":session_id,"host_session":session_id,"datum":session_id,"offset_mm":{"type":"number"},
                "keep_normal_side":{"type":"boolean"}}}}));
    tools.push(json!({"name":"mirror_solid","description":"Save a mirrored solid from a reusable source recipe snapshot with explicit thread hand policy.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,
            "required":["source_session","name","plane_origin_mm","normal","thread_hand"],
            "properties":{"source_session":session_id,"name":{"type":"string","minLength":1,"maxLength":48},
                "plane_origin_mm":solid_point,"normal":vector,"thread_hand":mirror_hand}}}));
    tools.push(json!({"name":"cope_tube","description":"Cut a straight tube against the cylindrical outside envelope of a saved host tube or cylinder in the shared datum.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,
            "required":["id","host_session","radial_allowance_mm"],
            "properties":{"id":session_id,"host_session":session_id,"radial_allowance_mm":nonnegative}}}));
    tools.push(json!({"name":"refresh_boolean_operand","description":"Replace an embedded operand by operation ID with its current source recipe while preserving padding and fishmouth allowances. Use other_session to adopt a source for an older snapshot or choose a new source.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["id"],
            "properties":{"id":session_id,"other_session":session_id}}}));
    tools.push(json!({"name":"inspect_boolean_operands",
        "description":"Report current, stale, unavailable and unlinked embedded boolean tools without rebuilding geometry. Set project_wide to scan all saved sessions.",
        "inputSchema":{"type":"object","additionalProperties":false,
            "properties":{"project_wide":{"type":"boolean"}}}}));
    tools.push(json!({"name":"tube_cut_list",
        "description":"List round-tube blanks for the active solid or assembly, including axial extents for straight tubes and developed lengths for bent tubes. Includes nested placement IDs, stock details, and operation IDs.",
        "inputSchema":{"type":"object","additionalProperties":false}}));
    tools.push(json!({"name":"check_weld_fit","description":"Measure geometric gap and overlap between selected weldment placements without applying acceptance thresholds.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["fit"],"properties":{
            "fit":{"type":"object","additionalProperties":false,"required":["pairs","search_mm"],
                "properties":{"pairs":{"type":"array","minItems":1,"maxItems":64,"items":{
                    "type":"array","minItems":2,"maxItems":2,"items":{"type":"string","minLength":1}}},
                    "search_mm":{"type":"number","exclusiveMinimum":0,"maximum":100000},
                    "pose":{"type":"object","additionalProperties":{"type":"number"}}}}
        }}}));
    tools.push(json!({"name":"pad_solid","description":"Wrap the current constructed solid in a uniform outward faceted offset; keep its original recipe and parameter expressions embedded.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,"required":["padding_mm"],
            "properties":{"padding_mm":nonnegative}}}));
    tools.push(json!({"name":"set_tube_stock","description":"Add or update shared tube stock in one save after validating affected geometry.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["stock"],"properties":{
            "stock":{"type":"object","minProperties":1,"propertyNames":session_id,"additionalProperties":{
                "type":"object","additionalProperties":false,"required":["material_grade","condition","diameter_mm","wall_mm"],
                "properties":{"material_grade":{"type":"string","minLength":1},"condition":{"type":"string","minLength":1},
                    "diameter_mm":{"type":"number","exclusiveMinimum":0},"wall_mm":{"type":"number","exclusiveMinimum":0}}}}
        }}}));
    tools.push(
        json!({"name":"list_tube_stock","description":"List project tube stock definitions.",
        "inputSchema":{"type":"object","additionalProperties":false}}),
    );
    tools.push(json!({"name":"set_nodes","description":"Add or move shared project nodes for points used by solid geometry. Validates affected solids before writing. For a live assembly placement frame, define a named axis with set_datums and bind the placement with datum_axis.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["nodes_mm"],"properties":{
            "nodes_mm":{"type":"object","minProperties":1,"propertyNames":node_id,
                "additionalProperties":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}}}
        }}}));
    tools.push(json!({"name":"set_datums","description":"Add or update named project points and axes in one validated save. An axis uses named start, end and roll points.",
        "inputSchema":{"type":"object","additionalProperties":false,"$defs":definitions,"required":["datums"],"properties":{
            "datums":{"type":"object","minProperties":1,"propertyNames":session_id,"additionalProperties":{"oneOf":[
                {"type":"object","additionalProperties":false,"required":["kind","position_mm"],"properties":{
                    "kind":{"const":"point"},"position_mm":{"oneOf":[point_expression,
                        {"type":"object","additionalProperties":false,"required":["datum_ref"],"properties":{"datum_ref":session_id}}]}
                }},
                {"type":"object","additionalProperties":false,"required":["kind","from","to","roll"],"properties":{
                    "kind":{"const":"axis"},"from":session_id,"to":session_id,"roll":session_id
                }}
            ]}}
        }}}));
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
            "list_nodes",
            "List shared node IDs and their XYZ coordinates in millimetres.",
        ),
        (
            "list_datums",
            "List shared datum definitions and resolved point coordinates and axis frames.",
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
    tools.push(json!({"name":"export_assembly_section",
        "description":"Write an installed assembly section through a world-space axis, with labeled bodies and measured axial and radial extents.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["placements","plane"],
            "properties":{"placements":{"type":"array","minItems":1,"items":{"type":"string","minLength":1}},
                "plane":{"type":"object","additionalProperties":false,"required":["origin_mm","axis","radial"],
                    "properties":{"origin_mm":point,"axis":point,"radial":point}},
                "pose":pose,"output_path":output_path,
                "explode_axial_mm":{"type":"object","additionalProperties":{"type":"number"}}}}
    }));
    for (name, description, properties) in [
        (
            "export_step",
            "Write the saved solids to a STEP AP214 file.",
            json!({"output_path":output_path}),
        ),
        (
            "export_drawing",
            "Write an A4 SVG drawing for a profile-based part, straight round tube, or axial section through a coaxial subtraction.",
            json!({"output_path":output_path,"section_feature":session_id,
                "include_part_spec":{"type":"boolean","description":"Include saved manufacturing and inspection notes on a coaxial section drawing."}}),
        ),
        (
            "export_render",
            "Write a transparent isometric PNG for review. Render selected assembly placement paths or the whole saved model.",
            json!({"output_path":output_path,
                "placements":{"type":"array","items":{"type":"string","minLength":1},
                    "description":"Select assembly placement paths from analysis_snapshot. Groups include their descendants. Omit to render all."},
                "assembly_frame":{"type":"boolean","description":"Keep the full assembly framing to compare different selections at the same scale."}
            }),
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
        json!({"name":"help","description":"Read topic workflow for authoring and verification, list CAD commands or look up a command by name.",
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

    tools.extend(editor_jobs::tools());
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
                "instructions":"Batch commands with known inputs. Use batch_submit with a stable ID and batch_status to recover work across client disconnects. Use project_batch for ordered commands across named sessions. Split batches when later inputs depend on returned data. Use list_sessions to discover saved models and help to look up command schemas."})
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

            let reply = execute_client_request(directory, Value::Object(arguments), recorder);
            json!({"content":[{"type":"text","text":reply.to_string()}],
                "structuredContent":reply,"isError":reply["ok"] == false})
        }
        _ => return Some(error(-32601, "Method not found")),
    };

    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
