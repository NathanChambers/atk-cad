use serde_json::{Value, json};
use std::fs;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::var_os("ATK_RUN_PROJECT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = root.join(format!("atk-cad-workflows-{}-{stamp}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(project: &Path, arguments: &[&str], request: &Value) -> (Output, Value) {
    let mut process = Command::new(env!("CARGO_BIN_EXE_atk-cad-cli"))
        .arg("--project")
        .arg(project)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    writeln!(input, "{request}").unwrap();
    drop(input);
    let output = process.wait_with_output().unwrap();
    let reply = serde_json::from_slice(&output.stdout).unwrap();
    (output, reply)
}

#[test]
fn editor_job_can_be_polled_while_waiting_for_the_cad_write_lock() {
    let project = TestDirectory::new();
    let cad = project.0.join(".cad");
    fs::create_dir(&cad).unwrap();
    let lock = fs::File::create(cad.join("workspace.lock")).unwrap();
    lock.lock().unwrap();
    let wait_for_close = || {
        let path = cad.join("editor-sessions/session-default/batch-jobs/editor.lock");
        let editor_lock = fs::File::options().read(true).write(true).open(path).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match editor_lock.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) => {
                    assert!(Instant::now() < deadline, "job editor did not release its lock");
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("Read editor lock: {error}"),
            }
        }
    };

    let commands = json!([{"command":"set_part","part":{
        "name":"Reconnectable part","profile_mm":[[0,0],[20,0],[0,20]],"height_mm":3
    }}]);
    let submit = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"batch_submit","arguments":{"id":"test-job","commands":commands}
    }});
    let (_, acknowledgement) = run(&project.0, &["--mcp"], &submit);
    assert_eq!(acknowledgement["result"]["structuredContent"]["result"]["id"], "test-job");

    let status_request = json!({"command":"batch_status","id":"test-job"});
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, status) = run(&project.0, &[], &status_request);
        if status["result"]["state"] == "running" {
            assert_eq!(status["result"]["current_command"], 1);
            break;
        }
        assert_eq!(status["result"]["state"], "queued", "{status}");
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(20));
    }

    let (_, close) = run(&project.0, &[], &json!({"command":"editor_lease","action":"close_when_idle"}));
    assert_eq!(close["result"]["closing"], true, "{close}");
    drop(lock);
    wait_for_close();

    let (_, receipt) = run(&project.0, &[], &json!({"command":"batch_status","id":"test-job","reply":1}));
    assert_eq!(receipt["result"]["state"], "completed", "{receipt}");
    assert_eq!(receipt["result"]["reply"]["ok"], true, "{receipt}");
    let (_, repeated) = run(&project.0, &[], &json!({"command":"batch_submit","id":"test-job","commands":commands}));
    assert_eq!(repeated["result"]["state"], "completed", "{repeated}");
    let (_, close) = run(&project.0, &[], &json!({"command":"editor_lease","action":"close_when_idle"}));
    assert_eq!(close["ok"], true, "{close}");
    wait_for_close();
}

#[test]
fn datum_bound_damper_fits_both_mounts_and_clearance_alone_misses_a_floating_part() {
    let project = TestDirectory::new();
    let session = ["--session", "damper-review"];
    let command = |request: &Value| {
        let (output, reply) = run(&project.0, &session, request);
        assert!(output.status.success(), "{reply}");
        reply["result"].clone()
    };
    let bore = |id, x: Value, y: Value| json!({"op":"subtract","id":id,"tool":{
        "shape":"cylinder","start_mm":[x,y,-5],"end_mm":[x,y,10],"diameter_mm":4
    }});
    let bracket = |name, x: Value, y: Value| json!({
        "command":"set_solid","solid":{"name":name,
            "base":{"shape":"box",
                "min_mm":[{"expr":["-",x,7]},{"expr":["-",y,6]},4],
                "max_mm":[{"expr":["+",x,7]},{"expr":["+",y,6]},9]},
            "operations":[bore("mount-bore", x, y)]
        }
    });
    let length = json!({"param":"installed_length_mm"});
    let eye_right = json!({"expr":["+",length,4]});
    let assembly = json!({"command":"set_assembly","assembly":{"name":"Damper mount review","items":[
        {"id":"frame-bracket","session":"frame-bracket"},
        {"id":"link-bracket","session":"link-bracket"},
        {"id":"damper","session":"damper","datum_axis":"damper-span",
            "datum_parameters":{"installed_length_mm":"damper-span"}}
    ]}});
    let setup = json!({"command":"project_batch","commands":[
        {"session":"damper-review","request":{"command":"set_parameters","parameters":{"installed_length_mm":120}}},
        {"session":"damper-review","request":{"command":"set_nodes","nodes_mm":{"frame-mount":[0,0,0],"link-mount":[120,0,0]}}},
        {"session":"damper-review","request":{"command":"set_datums","datums":{
            "frame-eye":{"kind":"point","position_mm":{"node":"frame-mount"}},
            "link-eye":{"kind":"point","position_mm":{"node":"link-mount"}},
            "eye-roll":{"kind":"point","position_mm":[0,20,0]},
            "damper-span":{"kind":"axis","from":"frame-eye","to":"link-eye","roll":"eye-roll"}
        }}},
        {"session":"frame-bracket","request":bracket("Frame bracket", json!(0), json!(0))},
        {"session":"link-bracket","request":bracket("Lower link bracket",
            json!({"param":"node__link_mount__x"}),json!({"param":"node__link_mount__y"}))},
        {"session":"damper","request":{"command":"set_solid","solid":{
            "name":"Damper fit envelope","base":{"shape":"box",
                "min_mm":[-4,-4,-4],"max_mm":[eye_right,4,4]},"operations":[
                bore("frame-bore", json!(0), json!(0)),bore("link-bore", length, json!(0))
            ]
        }}},
        {"session":"damper-review","request":assembly}
    ]});
    let (output, reply) = run(&project.0, &session, &setup);
    assert!(output.status.success(), "{reply}");

    let vector = |value: &Value| -> [f64; 3] {
        std::array::from_fn(|index| value[index].as_f64().unwrap())
    };
    let measure_mounts = || {
        let snapshot = command(&json!({"command":"analysis_snapshot"}));
        let placements = snapshot["placements"].as_array().unwrap();
        let feature = |placement, id| {
            let reply = command(&json!({"command":"list_features","placement":placement}));
            let features = reply["features"].as_array().unwrap();
            let bore = features
                .iter()
                .find(|feature| feature["id"] == id)
                .unwrap_or_else(|| {
                    let ids: Vec<_> = features.iter().map(|feature| &feature["id"]).collect();
                    panic!("missing {id} in {placement}; available features: {ids:?}")
                });
            let item = placements.iter().find(|item| item["id"] == placement).unwrap();
            let local_anchor = vector(&bore["anchor_mm"]);
            let transform = &item["transform"];
            let origin = vector(&transform["translation_mm"]);
            let axes: [[f64; 3]; 3] = std::array::from_fn(|axis| vector(&transform["axes"][axis]));
            let center: [f64; 3] = std::array::from_fn(|coordinate| {
                origin[coordinate] + (0..3).map(|axis| axes[axis][coordinate] * local_anchor[axis]).sum::<f64>()
            });
            (center, axes[2])
        };
        let fits = [("frame-bracket", "frame-bore"), ("link-bracket", "link-bore")].map(|(bracket, eye)| {
            let (bracket_center, bracket_axis) = feature(bracket, "mount-bore");
            let (eye_center, eye_axis) = feature("damper", eye);
            (0..3).all(|axis| {
                (bracket_axis[axis] - eye_axis[axis]).abs() < 1e-9
                    && (bracket_center[axis] - eye_center[axis] - 5.0 * bracket_axis[axis]).abs() < 0.001
            })
        });
        let damper = placements.iter().find(|item| item["id"] == "damper").unwrap();
        (fits, damper["parameter_overrides"]["installed_length_mm"].clone())
    };
    let clearance = json!({"command":"check_assembly_clearance","scopes":{
        "left":["damper"],"right":["frame-bracket","link-bracket"]
    }});
    assert_eq!(measure_mounts(), ([true, true], json!(120.0)));
    assert_eq!(command(&clearance)["interference"], false);

    command(&json!({"command":"set_nodes","nodes_mm":{"link-mount":[120,16,0]}}));
    assert_eq!(measure_mounts(), ([true, true], json!(121.062)));
    assert_eq!(command(&clearance)["interference"], false);

    command(&json!({"command":"patch_assembly","items":[
        {"action":"update","id":"damper","changes":{"translation_mm":[0,25,0]}}
    ]}));
    assert_eq!(measure_mounts(), ([false, false], json!(121.062)));
    assert_eq!(command(&clearance)["interference"], false);
}

#[test]
fn project_datums_follow_node_edits_and_reject_invalid_updates_atomically() {
    let project = TestDirectory::new();
    let commands = [
        json!({"command":"set_nodes","nodes_mm":{"pickup":[20,0,0]}}),
        json!({"command":"set_datums","datums":{
            "origin":{"kind":"point","position_mm":[0,0,0]},
            "tip":{"kind":"point","position_mm":{"node":"pickup"}},
            "roll":{"kind":"point","position_mm":[0,0,10]},
            "link":{"kind":"axis","from":"origin","to":"tip","roll":"roll"}
        }}),
        json!({"command":"set_solid","solid":{"name":"Datum tube","base":{
            "shape":"round_tube","diameter_mm":6,"wall_mm":1,
            "start_mm":{"datum_ref":"link","field":"origin_mm"},"end_mm":{"datum_ref":"tip"}
        },"operations":[]}}),
    ];
    for command in commands {
        let (output, reply) = run(&project.0, &[], &command);
        assert!(output.status.success(), "{reply}");
    }

    let move_pickup = json!({"command":"set_nodes","nodes_mm":{"pickup":[30,40,0]}});
    let (output, reply) = run(&project.0, &[], &move_pickup);
    assert!(output.status.success(), "{reply}");
    assert_eq!(reply["result"]["validated_sessions"], json!(["default"]));

    let list = json!({"command":"list_datums"});
    let (output, reply) = run(&project.0, &[], &list);
    assert!(output.status.success(), "{reply}");
    let datums = &reply["result"]["datums"];
    assert_eq!(datums["tip"]["position_mm"], json!([30.0, 40.0, 0.0]));
    assert_eq!(datums["link"]["length_mm"], 50.0);
    let basis = datums["link"]["basis"].as_array().unwrap();
    let expected = [[0.6, 0.8, 0.0], [0.0, 0.0, 1.0], [0.8, -0.6, 0.0]];
    for (actual, expected) in basis.iter().zip(expected) {
        for (actual, expected) in actual.as_array().unwrap().iter().zip(expected) {
            assert!(
                (actual.as_f64().unwrap() - expected).abs() < 1e-9,
                "{reply}"
            );
        }
    }

    let file = project.0.join(".cad/parameters.json");
    let saved = fs::read(&file).unwrap();
    let cases = [
        (
            json!({"command":"set_nodes","nodes_mm":{"pickup":[0,0,0]}}),
            "coincident",
        ),
        (
            json!({"command":"set_nodes","nodes_mm":{"pickup":[0,0,5]}}),
            "collinear",
        ),
        (
            json!({"command":"set_datums","datums":{"tip":{
                "kind":"point","position_mm":{"datum_ref":"absent"}
            }}}),
            "link -> tip -> absent",
        ),
        (
            json!({"command":"set_datums","datums":{"tip":{
                "kind":"point","position_mm":{"datum_ref":"tip"}
            }}}),
            "link -> tip -> tip",
        ),
    ];
    for (command, expected) in cases {
        let (output, reply) = run(&project.0, &[], &command);
        assert!(!output.status.success(), "{reply}");
        assert!(
            reply["error"].as_str().unwrap().contains(expected),
            "{reply}"
        );
        assert_eq!(fs::read(&file).unwrap(), saved);
    }
}

#[test]
fn datum_authoring_and_inspection_match_over_cli_and_mcp() {
    let cli = TestDirectory::new();
    let mcp = TestDirectory::new();
    let run_both = |session: &str, request: Value| {
        let (cli_output, cli_reply) = run(&cli.0, &["--session", session], &request);
        assert!(cli_output.status.success(), "{cli_reply}");
        let mut arguments = request.as_object().unwrap().clone();
        let name = arguments.remove("command").unwrap();
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":name,"arguments":arguments
        }});
        let (_, mcp_reply) = run(&mcp.0, &["--session", session, "--mcp"], &call);
        let mcp_result = &mcp_reply["result"];
        assert_eq!(mcp_result["isError"], false, "{mcp_reply}");
        let cli_result = &cli_reply["result"];
        let mcp_result = &mcp_result["structuredContent"]["result"];
        if name == "analysis_snapshot" {
            assert_eq!(cli_result["placements"], mcp_result["placements"]);
            return (cli_result.clone(), mcp_result.clone());
        }

        assert_eq!(cli_result, mcp_result, "{request}");
        (cli_result.clone(), mcp_result.clone())
    };
    run_both("layout", json!({"command":"set_nodes","nodes_mm":{"pickup":[10,0,0]}}));
    run_both("layout", json!({"command":"set_datums","datums":{
        "start":{"kind":"point","position_mm":[0,0,0]},
        "end":{"kind":"point","position_mm":{"node":"pickup"}},
        "roll":{"kind":"point","position_mm":[0,1,0]},
        "axis":{"kind":"axis","from":"start","to":"end","roll":"roll"}
    }}));
    run_both("layout", json!({"command":"set_parameters","parameters":{"reach":8}}));
    run_both("member", json!({"command":"set_solid","solid":{"name":"Member","base":{
        "shape":"box","min_mm":[0,0,0],"max_mm":[{"param":"reach"},2,2]
    },"operations":[]}}));
    run_both("witness", json!({"command":"set_solid","solid":{"name":"Witness","base":{
        "shape":"box","min_mm":[14,0,0],"max_mm":[15,2,2]
    },"operations":[]}}));
    run_both("layout", json!({"command":"set_assembly","assembly":{"name":"Layout","items":[
        {"id":"moving","session":"member"},{"id":"fixed","session":"witness"}
    ]}}));
    run_both("layout", json!({"command":"patch_assembly","items":[
        {"action":"update","id":"moving","changes":{
            "datum_axis":"axis","datum_parameters":{"reach":"axis"}
        }}
    ]}));

    let (before_cli, before_mcp) = run_both("layout", json!({"command":"analysis_snapshot"}));
    let (clear, _) = run_both("layout", json!({"command":"check_assembly_clearance"}));
    assert_eq!(clear["interference"], false);
    run_both("layout", json!({"command":"set_nodes","nodes_mm":{"pickup":[18,0,0]}}));
    let (datums, _) = run_both("layout", json!({"command":"list_datums"}));
    assert_eq!(datums["datums"]["axis"]["length_mm"], 18.0);
    let (after_cli, after_mcp) = run_both("layout", json!({"command":"analysis_snapshot"}));
    assert_ne!(before_cli["revision"], after_cli["revision"]);
    assert_ne!(before_mcp["revision"], after_mcp["revision"]);
    let moving = &after_cli["placements"][0];
    assert_eq!(moving["id"], before_cli["placements"][0]["id"]);
    assert_eq!(moving["datum_axis"], "axis");
    assert_eq!(moving["datum_parameters"]["reach"], "axis");
    assert_eq!(moving["parameter_overrides"]["reach"], 18.0);
    assert_eq!(before_cli["placements"][1], after_cli["placements"][1]);
    let (interference, _) = run_both("layout", json!({"command":"check_assembly_clearance"}));
    assert_eq!(interference["interference"], true);
}

#[test]
fn datum_bound_placements_rebuild_only_their_own_geometry_and_hardware() {
    let project = TestDirectory::new();
    let setup = json!({"command":"project_batch","commands":[
        {"session":"link","request":{"command":"set_parameters","parameters":{"span_mm":12}}},
        {"session":"link","request":{"command":"set_nodes","nodes_mm":{"first-pickup":[11,2,3]}}},
        {"session":"link","request":{"command":"set_datums","datums":{
            "first-start":{"kind":"point","position_mm":[1,2,3]},
            "first-end":{"kind":"point","position_mm":{"node":"first-pickup"}},
            "first-roll":{"kind":"point","position_mm":[1,2,4]},
            "first-axis":{"kind":"axis","from":"first-start","to":"first-end","roll":"first-roll"},
            "second-start":{"kind":"point","position_mm":[0,20,0]},
            "second-end":{"kind":"point","position_mm":[0,29,12]},
            "second-roll":{"kind":"point","position_mm":[0,20,1]},
            "second-axis":{"kind":"axis","from":"second-start","to":"second-end","roll":"second-roll"}
        }}},
        {"session":"link","request":{"command":"set_solid","solid":{"name":"Shared link","base":{
            "shape":"round_tube","start_mm":[4,0,0],"end_mm":[{"param":"span_mm"},0,0],
            "diameter_mm":2,"wall_mm":0.25
        },"operations":[]}}},
        {"session":"direct","request":{"command":"set_solid","solid":{"name":"Direct datum length","base":{
            "shape":"round_tube","start_mm":[0,0,0],
            "end_mm":[{"datum_ref":"first-axis","field":"length_mm"},0,0],
            "diameter_mm":2,"wall_mm":0.25
        },"operations":[]}}},
        {"session":"pin","request":{"command":"set_solid","solid":{"name":"Pin","base":{
            "shape":"box","min_mm":[0,0,0],"max_mm":[1,1,1]
        },"operations":[]}}},
        {"session":"sub","request":{"command":"set_assembly","assembly":{"name":"Links","items":[
            {"id":"left","session":"link","datum_axis":"first-axis","datum_parameters":{"span_mm":"first-axis"}},
            {"id":"left-pin","session":"pin","datum_axis":"first-axis","translation_mm":[2,0,0]},
            {"id":"right","session":"link","datum_axis":"second-axis","datum_parameters":{"span_mm":"second-axis"}},
            {"id":"right-pin","session":"pin","datum_axis":"second-axis","translation_mm":[2,0,0]},
            {"id":"numeric","session":"link","translation_mm":[3,-4,7],"parameter_overrides":{"span_mm":18}}
        ]}}},
        {"session":"root","request":{"command":"set_assembly","assembly":{"name":"Root","items":[
            {"id":"loaded","session":"sub","translation_mm":[100,10,0],"rotation_deg":[0,0,90]}
        ]}}}
    ]});
    let (output, reply) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{reply}");

    let root = ["--session", "root"];
    let snapshot = || {
        let (output, reply) = run(&project.0, &root, &json!({"command":"analysis_snapshot"}));
        assert!(output.status.success(), "{reply}");
        reply["result"].clone()
    };
    let left = 0;
    let left_pin = 1;
    let right = 2;
    let right_pin = 3;
    let numeric = 4;
    let checked_xyz = |actual: &Value, expected: [f64; 3]| {
        let actual = actual.as_array().unwrap();
        assert_eq!(actual.len(), 3);
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(
                (actual.as_f64().unwrap() - expected).abs() < 1e-9,
                "{actual} != {expected}"
            );
        }
    };
    let before = snapshot();
    let placed = &before["placements"];
    assert_eq!(placed[left]["id"], "loaded/left");
    assert_eq!(placed[left]["parameter_overrides"]["span_mm"], 10.0);
    assert_eq!(placed[right]["parameter_overrides"]["span_mm"], 15.0);
    assert_eq!(placed[numeric]["id"], "loaded/numeric");
    assert_eq!(placed[numeric]["parameter_overrides"]["span_mm"], 18.0);
    checked_xyz(&placed[left]["transform"]["axes"][0], [0.0, 1.0, 0.0]);
    checked_xyz(&placed[right]["transform"]["axes"][0], [-0.6, 0.0, 0.8]);
    checked_xyz(
        &placed[left_pin]["transform"]["translation_mm"],
        [98.0, 13.0, 3.0],
    );
    checked_xyz(
        &placed[numeric]["transform"]["translation_mm"],
        [104.0, 13.0, 7.0],
    );

    let assembly_path = project.0.join(".cad/session-sub/part.json");
    let saved_assembly = fs::read(&assembly_path).unwrap();
    let move_first = json!({"command":"set_nodes","nodes_mm":{"first-pickup":[1,14,9]}});
    let (output, reply) = run(&project.0, &[], &move_first);
    assert!(output.status.success(), "{reply}");

    let after = snapshot();
    assert_ne!(after["revision"], before["revision"]);
    let moved = &after["placements"];
    assert_eq!(moved[left]["id"], placed[left]["id"]);
    assert_eq!(moved[left]["session"], placed[left]["session"]);
    assert_eq!(moved[left]["parameter_overrides"]["span_mm"], 13.416);
    let exact_length = 180.0_f64.sqrt();
    checked_xyz(
        &moved[left]["transform"]["axes"][0],
        [-12.0 / exact_length, 0.0, 6.0 / exact_length],
    );
    checked_xyz(
        &moved[left_pin]["transform"]["translation_mm"],
        [98.0 - 24.0 / exact_length, 11.0, 3.0 + 12.0 / exact_length],
    );
    assert_eq!(moved[right], placed[right]);
    assert_eq!(moved[right_pin], placed[right_pin]);
    assert_eq!(moved[numeric], placed[numeric]);
    assert_eq!(fs::read(assembly_path).unwrap(), saved_assembly);

    let (output, bom) = run(&project.0, &root, &json!({"command":"assembly_bom"}));
    assert!(output.status.success(), "{bom}");
    let lengths: Vec<_> = bom["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["session"] == "link")
        .map(|row| row["parameter_overrides"]["span_mm"].as_f64().unwrap())
        .collect();
    assert_eq!(lengths, [13.416, 15.0, 18.0]);

    let cut_list = json!({"command":"tube_cut_list"});
    let (output, cut) = run(&project.0, &root, &cut_list);
    assert!(output.status.success(), "{cut}");
    let pieces = cut["result"]["pieces"].as_array().unwrap();
    assert_eq!(pieces.len(), 3);
    assert_eq!(pieces[0]["blank_length_mm"], 9.416);
    assert_eq!(pieces[1]["blank_length_mm"], 11.0);
    assert_eq!(pieces[2]["blank_length_mm"], 14.0);
    let (output, direct_cut) = run(&project.0, &["--session", "direct"], &cut_list);
    assert!(output.status.success(), "{direct_cut}");
    assert_eq!(direct_cut["result"]["pieces"][0]["blank_length_mm"], 13.416);
    let (_, datums) = run(&project.0, &root, &json!({"command":"list_datums"}));
    let raw_length = datums["result"]["datums"]["first-axis"]["length_mm"]
        .as_f64()
        .unwrap();
    assert!((raw_length - exact_length).abs() < 1e-12);

    let parameter_path = project.0.join(".cad/parameters.json");
    let saved_parameters = fs::read(&parameter_path).unwrap();
    let invalid = json!({"command":"set_nodes","nodes_mm":{"first-pickup":[5,2,3]}});
    let (output, reply) = run(&project.0, &[], &invalid);
    assert!(!output.status.success(), "{reply}");
    assert!(
        reply["error"]
            .as_str()
            .unwrap()
            .contains("invalidate placement 'left'")
    );
    assert_eq!(fs::read(parameter_path).unwrap(), saved_parameters);
    assert_eq!(snapshot(), after);
}

#[test]
fn bounded_edge_treatments_cut_only_the_authored_span() {
    let project = TestDirectory::new();
    let mut solid = json!({"name":"Edge fixture","base":{
        "shape":"box","min_mm":[0,0,0],"max_mm":[10,10,10]
    },"operations":[
      {"op":"edge_chamfer","id":"bevel","edge":{"start_mm":[0,0,2],"end_mm":[0,0,8],
        "inward_normals":[[1,0,0],[0,1,0]]},"setbacks_mm":[2,3]},
      {"op":"edge_fillet","id":"round","edge":{"start_mm":[10,10,8],"end_mm":[10,10,2],
        "inward_normals":[[-1,0,0],[0,-1,0]]},"radius_mm":2}
    ]});
    let cmd = |solid: &Value| json!({"command":"set_solid","solid":solid});
    let mcp_cmd = |solid: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"set_solid","arguments":{"solid":solid}}})
    };
    let (output, saved) = run(&project.0, &[], &cmd(&solid));
    assert!(output.status.success(), "{saved}");
    let arc_angle = std::f64::consts::FRAC_PI_2 / 24.0;
    let rounded_loss = 6.0 * (4.0 - 24.0 * 2.0 * arc_angle.sin());
    let volume = saved["result"]["volume_mm3"].as_f64().unwrap();
    assert!(
        (volume - (1000.0 - 18.0 - rounded_loss)).abs() < 0.0001,
        "{saved}"
    );
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_cmd(&solid));
    assert_eq!(mcp["result"]["structuredContent"], saved);

    for (session, z, expected) in [("above", 9, true), ("inside", 5, false)] {
        let witness = json!({"name":"Witness","base":{"shape":"box","min_mm":[0.1,0.1,z],
            "max_mm":[0.2,0.2,z+1]},"operations":[]});
        let (output, witness) = run(&project.0, &["--session", session], &cmd(&witness));
        assert!(output.status.success(), "{witness}");
        let (_, overlap) = run(
            &project.0,
            &[],
            &json!({"command":"check_interference","other_session":session}),
        );
        assert_eq!(overlap["result"]["interference"], expected, "{overlap}");
    }

    let file = project.0.join(".cad/session-default/part.json");
    let bytes = fs::read(&file).unwrap();
    solid["operations"][0]["edge"]["end_mm"][0] = json!(0.1);
    let (output, rejected) = run(&project.0, &[], &cmd(&solid));
    assert!(!output.status.success());
    assert!(
        rejected["error"]
            .as_str()
            .unwrap()
            .contains("perpendicular to the straight edge")
    );
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_cmd(&solid));
    assert_eq!(mcp["result"]["structuredContent"], rejected);
    assert_eq!(fs::read(file).unwrap(), bytes);
}

#[test]
fn assembly_bom_counts_nested_variants_and_reports_procurement() {
    let project = TestDirectory::new();
    let setup = json!({"command":"project_batch","commands":[
        {"session":"part","request":{"command":"set_parameters","parameters":{"span_mm":5}}},
        {"session":"part","request":{"command":"set_solid","solid":{"name":"Bearing envelope","base":{
            "shape":"box","min_mm":[0,0,0],"max_mm":[{"param":"span_mm"},2,3]
        },"operations":[]}}},
        {"session":"part","request":{"command":"set_part_spec","spec":{"representation":"envelope",
            "supplier":{"manufacturer":"Example supplier","part_number":"B-01"}}}},
        {"session":"stack","request":{"command":"set_assembly","assembly":{"name":"Stack","items":[
            {"id":"first","session":"part"},{"id":"second","session":"part"},
            {"id":"variant","session":"part","parameter_overrides":{"span_mm":7}}
        ]}}},
        {"session":"assembly","request":{"command":"set_assembly","assembly":{"name":"Assembly","items":[
            {"id":"stack","session":"stack"},{"id":"other","session":"part"}
        ]}}}
    ]});
    let (output, reply) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{reply}");

    let args = &["--session", "assembly"];
    let request = json!({"command":"assembly_bom","placements":["stack","stack/first"]});
    let (_, cli) = run(&project.0, args, &request);
    let mcp = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"assembly_bom","arguments":{"placements":["stack","stack/first"]}
    }});
    let (_, reply) = run(&project.0, &["--session", "assembly", "--mcp"], &mcp);
    assert_eq!(reply["result"]["structuredContent"], cli);

    let rows = cli["result"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["quantity"], 2);
    assert_eq!(rows[0]["instances"][0]["placement"], "stack/first");
    assert_eq!(rows[0]["details"]["procurement"], "sourced");
    assert_eq!(rows[0]["details"]["representation"], "envelope");
    assert_eq!(rows[1]["parameter_overrides"]["span_mm"], 7.0);
    assert_eq!(rows[1]["quantity"], 1);

    let invalid = json!({"command":"assembly_bom","placements":["stack/missing"]});
    let (output, reply) = run(&project.0, args, &invalid);
    assert!(!output.status.success());
    assert!(reply["error"].as_str().unwrap().contains("stack/missing"));
}

#[test]
fn named_mounting_datums_place_a_part_at_the_saved_pose() {
    let project = TestDirectory::new();
    let solid = json!({"command":"set_solid","solid":{"name":"Fixture","base":{
        "shape":"box","min_mm":[0,0,0],"max_mm":[2,3,4]
    },"operations":[]}});
    for (session, origin, direction) in [
        ("bracket", [2, 1, 0], [1, 0, 0]),
        ("bearing", [0, 1, 0], [0, 0, 1]),
    ] {
        let (output, saved) = run(&project.0, &["--session", session], &solid);
        assert!(output.status.success(), "{saved}");
        let (_, spec) = run(
            &project.0,
            &["--session", session],
            &json!({"command":"set_part_spec","spec":{"mounting_datums":{
                "mount":{"kind":"axis","origin_mm":origin,"direction":direction}
            }}}),
        );
        assert_eq!(spec["ok"], true, "{spec}");
    }

    let assembly = json!({"command":"set_assembly","assembly":{"name":"Mounting fixture","items":[
        {"id":"seat","session":"bracket","translation_mm":[100,20,0],"rotation_deg":[0,0,90]}
    ],"joints":[{"id":"lift","item":"seat","kind":"prismatic","origin_mm":[0,0,0],
        "axis":[0,0,1],"limits":[0,5],"step":1}],"pose":{"lift":3}}});
    for session in ["cli-mount", "mcp-mount"] {
        let (_, saved) = run(&project.0, &["--session", session], &assembly);
        assert_eq!(saved["ok"], true, "{saved}");
    }

    let mut placement = json!({"id":"new-bearing","session":"bearing","source_datum":"mount",
        "target_item":"seat","target_datum":"mount","rotation_deg":[0,90,90]});
    let mcp_request = |placement: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"place_by_datum","arguments":{"placement":placement}}})
    };
    let (output, placed) = run(
        &project.0,
        &["--session", "cli-mount"],
        &json!({"command":"place_by_datum","placement":placement}),
    );
    assert!(output.status.success(), "{placed}");
    assert_eq!(
        placed["result"]["placement"]["target_origin_mm"],
        json!([99.0, 22.0, 3.0])
    );
    assert_eq!(
        placed["result"]["placement"]["source_origin_mm"],
        json!([99.0, 22.0, 3.0])
    );
    assert_eq!(
        placed["result"]["placement"]["translation_mm"],
        json!([100.0, 22.0, 3.0])
    );

    let (_, mcp) = run(
        &project.0,
        &["--mcp", "--session", "mcp-mount"],
        &mcp_request(&placement),
    );
    assert_eq!(mcp["result"]["structuredContent"], placed);
    let cli_file = project.0.join(".cad/session-cli-mount/part.json");
    let mcp_file = project.0.join(".cad/session-mcp-mount/part.json");
    let saved = fs::read(&cli_file).unwrap();
    assert_eq!(fs::read(&mcp_file).unwrap(), saved);

    placement["id"] = json!("second-bearing");
    placement["rotation_deg"] = json!([0, 0, 90]);
    let (output, failed) = run(
        &project.0,
        &["--session", "cli-mount"],
        &json!({"command":"place_by_datum","placement":placement}),
    );
    assert!(!output.status.success());
    assert!(failed["error"].as_str().unwrap().contains("does not align"));
    let (_, mcp) = run(
        &project.0,
        &["--mcp", "--session", "mcp-mount"],
        &mcp_request(&placement),
    );
    assert_eq!(mcp["result"]["structuredContent"], failed);
    assert_eq!(fs::read(cli_file).unwrap(), saved);
    assert_eq!(fs::read(mcp_file).unwrap(), saved);
}

#[test]
fn part_spec_round_trips_without_changing_geometry_and_rejects_invalid_limits() {
    let project = TestDirectory::new();
    let directory = project.0.join(".cad/session-default");
    let part: Value =
        serde_json::from_str(include_str!("fixtures/stepped-bracket.json")).unwrap();
    let (output, saved) = run(&project.0, &[], &part);
    assert!(output.status.success(), "{saved}");
    let geometry = fs::read(directory.join("part.json")).unwrap();
    let (_, report) = run(&project.0, &[], &json!({"command":"part_report"}));
    assert_eq!(report["ok"], true);
    assert!(report["result"]["spec"].is_null());

    let mut spec = json!({
        "representation":"envelope","material":"Steel per RFQ","process":"Machined",
        "supplier":{"manufacturer":"Fixture Parts","part_number":"B-17","revision":"C","source":"B-17 drawing"},
        "mounting_datums":{
            "center":{"kind":"point","origin_mm":[2,0,0]},
            "bore":{"kind":"axis","origin_mm":[2,0,0],"direction":[1,0,0]},
            "seating":{"kind":"plane","origin_mm":[2,0,0],"normal":[1,0,0]}
        },
        "critical_dimensions":{"bore":{"nominal_mm":10,"limits_mm":[10,10.02],"fit":"Slip fit","inspection":"Bore gauge"}}
    });
    let (output, first) = run(
        &project.0,
        &[],
        &json!({"command":"set_part_spec","spec":spec}),
    );
    assert!(output.status.success(), "{first}");
    let mcp_set = |spec: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"set_part_spec","arguments":{"spec":spec}}})
    };
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_set(&spec));
    assert_eq!(mcp["result"]["structuredContent"], first);
    let (_, reopened) = run(&project.0, &[], &json!({"command":"part_report"}));
    assert_eq!(reopened, first);
    assert_eq!(
        reopened["result"]["spec"]["supplier"]["part_number"],
        "B-17"
    );
    let (_, mcp_report) = run(
        &project.0,
        &["--mcp"],
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"part_report","arguments":{}}}),
    );
    assert_eq!(mcp_report["result"]["structuredContent"], reopened);

    let spec_path = directory.join("part-spec.json");
    let stored = fs::read(&spec_path).unwrap();
    spec["critical_dimensions"]["bore"]["limits_mm"] = json!([10.01, 10.02]);
    let (output, invalid) = run(
        &project.0,
        &[],
        &json!({"command":"set_part_spec","spec":spec}),
    );
    assert!(!output.status.success());
    assert_eq!(
        invalid["error"],
        "Critical dimension 'bore' requires limits containing its nominal value"
    );
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_set(&spec));
    assert_eq!(mcp["result"]["structuredContent"], invalid);
    assert_eq!(fs::read(spec_path).unwrap(), stored);
    assert_eq!(fs::read(directory.join("part.json")).unwrap(), geometry);

    let (output, trashed) = run(&project.0, &[], &json!({"command":"trash_workspace"}));
    assert!(output.status.success(), "{trashed}");
    let (output, restored) = run(&project.0, &[], &json!({"command":"restore_workspace"}));
    assert!(output.status.success(), "{restored}");
    let (_, report) = run(&project.0, &[], &json!({"command":"part_report"}));
    assert_eq!(report, first);
}

#[test]
fn failed_batch_keeps_earlier_edits_and_skips_later_exports_in_cli_and_mcp() {
    let project = TestDirectory::new();
    let cli_project = project.0.join("cli");
    let mcp_project = project.0.join("mcp");
    fs::create_dir(&cli_project).unwrap();
    fs::create_dir(&mcp_project).unwrap();

    let part: Value =
        serde_json::from_str(include_str!("fixtures/stepped-bracket.json")).unwrap();
    let commands = json!([
        part,
        {"command":"inspect"},
        {"command":"export_step","output_path":"part.json"},
        {"command":"export_step","output_path":"skipped.step"}
    ]);
    let (output, cli) = run(&cli_project, &["--batch"], &commands);
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"batch","arguments":{"commands":commands}}});
    let (_, mcp) = run(&mcp_project, &["--mcp"], &request);

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(cli["failed_command"], 3);
    assert_eq!(cli["replies"].as_array().unwrap().len(), 2);
    assert_eq!(cli, mcp["result"]["structuredContent"]);
    assert_eq!(mcp["result"]["isError"], true);
    for root in [cli_project, mcp_project] {
        assert!(root.join(".cad/session-default/part.json").is_file());
        assert!(!root.join("part.json").exists());
        assert!(!root.join("skipped.step").exists());
    }
}

#[test]
fn malformed_batch_is_rejected_before_it_can_write() {
    let project = TestDirectory::new();
    let part: Value =
        serde_json::from_str(include_str!("fixtures/stepped-bracket.json")).unwrap();
    let request = json!({"command":"batch","commands":[part,{}]});
    let (output, reply) = run(&project.0, &[], &request);

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(reply["failed_command"], 2);
    assert_eq!(reply["replies"], json!([]));
    assert!(!project.0.join(".cad").exists());
}

#[test]
fn experimental_surface_shell_recipes_remain_compatible() {
    let project = TestDirectory::new();
    let cli_project = project.0.join("cli");
    let mcp_project = project.0.join("mcp");
    fs::create_dir(&cli_project).unwrap();
    fs::create_dir(&mcp_project).unwrap();
    let part_file = ".cad/session-default/part.json";
    let mut solid = json!({"name":"Sample panel","base":{
        "shape":"surface_shell","points_mm":[[0,0,1],[4,0,2],[4,3,2],[0,3,1]],
        "triangles":[[0,1,2],[0,2,3]],"thickness_mm":1.2,
        "locators":[{"id":"raised-corner","point":2}]
    },"operations":[]});

    let direct = json!({"command":"set_solid","solid":solid});
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"set_solid","arguments":{"solid":solid}}});
    let (output, cli) = run(&cli_project, &[], &direct);
    let (_, mcp) = run(&mcp_project, &["--mcp"], &request);
    assert!(output.status.success());
    assert_eq!(cli, mcp["result"]["structuredContent"]);

    let before = fs::read(cli_project.join(part_file)).unwrap();
    assert_eq!(before, fs::read(mcp_project.join(part_file)).unwrap());
    let (_, features) = run(&cli_project, &[], &json!({"command":"list_features"}));
    let locator = features["result"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["id"] == "raised-corner")
        .unwrap();
    assert_eq!(
        locator["snap_points"][0]["point_mm"],
        json!([4.0, 3.0, 2.0])
    );

    solid["base"]["triangles"][1][0] = json!(100);
    let direct = json!({"command":"set_solid","solid":solid});
    let request = json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"set_solid","arguments":{"solid":solid}}});
    let (output, cli) = run(&cli_project, &[], &direct);
    let (_, mcp) = run(&mcp_project, &["--mcp"], &request);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(cli, mcp["result"]["structuredContent"]);
    assert_eq!(mcp["result"]["isError"], true);
    for root in [&cli_project, &mcp_project] {
        assert_eq!(before, fs::read(root.join(part_file)).unwrap());
    }
}

#[test]
fn section_shell_exposes_named_curves_in_cli_and_mcp() {
    let project = TestDirectory::new();
    let cli_project = project.0.join("cli");
    let mcp_project = project.0.join("mcp");
    fs::create_dir(&cli_project).unwrap();
    fs::create_dir(&mcp_project).unwrap();
    let part_file = ".cad/session-default/part.json";
    let mut solid = json!({"name":"Section panel","base":{
        "shape":"section_shell","sections":[
            {"id":"front","points_mm":[[0,0,0],[2,0,2],[4,0,1]]},
            {"id":"back","points_mm":[[0,4,0],[2,4,4],[4,4,1]]}
        ],"thickness_mm":1.2,
        "trim_ids":{"start":"front-edge","end":"back-edge","left":"left-edge","right":"right-edge"}
    },"operations":[]});
    let direct = json!({"command":"set_solid","solid":solid});
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"set_solid","arguments":{"solid":solid}}});
    let (output, cli) = run(&cli_project, &[], &direct);
    let (_, mcp) = run(&mcp_project, &["--mcp"], &request);
    assert!(output.status.success(), "{cli}");
    assert_eq!(cli, mcp["result"]["structuredContent"]);

    let before = fs::read(cli_project.join(part_file)).unwrap();
    assert_eq!(before, fs::read(mcp_project.join(part_file)).unwrap());
    let (_, reply) = run(&cli_project, &[], &json!({"command":"list_features"}));
    let features = reply["result"]["features"].as_array().unwrap();
    let front = features
        .iter()
        .find(|feature| feature["id"] == "front")
        .unwrap();
    assert_eq!(front["kind"], "surface_section");
    assert_eq!(front["snap_paths"][0]["approximate"], true);
    assert_eq!(
        front["snap_paths"][0]["points_mm"][1],
        json!([1.0, 0.0, 1.25])
    );
    let left = features
        .iter()
        .find(|feature| feature["id"] == "left-edge")
        .unwrap();
    assert_eq!(left["kind"], "surface_trim");
    assert_eq!(
        left["snap_paths"][0]["points_mm"][1],
        json!([0.0, 2.0, 0.0])
    );

    solid["datum_edges"] = json!([{"id":"front-edge","from_mm":[0,0,0],"to_mm":[0,1,0]}]);
    let direct = json!({"command":"set_solid","solid":solid});
    let request = json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"set_solid","arguments":{"solid":solid}}});
    let (output, cli) = run(&cli_project, &[], &direct);
    let (_, mcp) = run(&mcp_project, &["--mcp"], &request);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(cli, mcp["result"]["structuredContent"]);
    assert_eq!(mcp["result"]["isError"], true);
    for root in [&cli_project, &mcp_project] {
        assert_eq!(before, fs::read(root.join(part_file)).unwrap());
    }
}

#[test]
fn project_batch_validates_before_writes_and_gates_exports_in_cli_and_mcp() {
    let project = TestDirectory::new();
    let cli_project = project.0.join("cli");
    let mcp_project = project.0.join("mcp");
    fs::create_dir(&cli_project).unwrap();
    fs::create_dir(&mcp_project).unwrap();
    let part: Value =
        serde_json::from_str(include_str!("fixtures/stepped-bracket.json")).unwrap();
    let part_step = json!({"session":"bracket","request":part});
    let malformed =
        json!([part_step, {"session":"enclosure","request":{"command":"set_assembly"}}]);
    let assembly = json!({"command":"set_assembly","assembly":{
        "name":"Collision fixture",
        "items":[{"id":"first","session":"bracket"},{"id":"second","session":"bracket"}],
        "checks":{"preflight":{"steps":[{"type":"clearance","name":"Assembled clearance"}]}}
    }});
    let blocked = json!([
        part_step,
        {"session":"enclosure","request":assembly},
        {"session":"enclosure","request":{"command":"run_checks","id":"preflight"}},
        {"session":"bracket","request":{"command":"export_step","output_path":"skipped.step"}}
    ]);

    for (commands, failed_step, completed) in [(malformed, 2, 0), (blocked, 3, 2)] {
        let direct = json!({"command":"project_batch","commands":commands});
        let mcp_request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"project_batch","arguments":{"commands":commands}}});
        let (output, cli) = run(&cli_project, &[], &direct);
        let (_, mcp) = run(&mcp_project, &["--mcp"], &mcp_request);

        assert_eq!(output.status.code(), Some(1));
        assert_eq!(cli, mcp["result"]["structuredContent"]);
        assert_eq!(mcp["result"]["isError"], true);
        assert_eq!(cli["failed_command"], failed_step);
        assert_eq!(cli["replies"].as_array().unwrap().len(), completed);
        for root in [&cli_project, &mcp_project] {
            assert_eq!(
                root.join(".cad/session-bracket/part.json").is_file(),
                completed != 0
            );
            assert_eq!(
                root.join(".cad/session-enclosure/part.json").is_file(),
                completed != 0
            );
            assert!(!root.join("skipped.step").exists());
        }
        if completed != 0 {
            assert_eq!(cli["replies"][0]["session"], "bracket");
            assert_eq!(cli["replies"][1]["command"], "set_assembly");
            assert_eq!(cli["failed_session"], "enclosure");
            assert_eq!(cli["failed_reply"]["result"]["passed"], false);
        }
    }

    let commands = json!([
        {"session":"bracket","request":{"command":"inspect"}},
        {"session":"enclosure","request":{"command":"inspect"}}
    ]);
    let direct = json!({"command":"project_batch","commands":commands});
    let mcp_request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"project_batch","arguments":{"commands":commands}}});
    let (output, cli) = run(&cli_project, &[], &direct);
    let (_, mcp) = run(&mcp_project, &["--mcp"], &mcp_request);
    assert!(output.status.success());
    assert_eq!(cli, mcp["result"]["structuredContent"]);
    assert_eq!(cli["replies"].as_array().unwrap().len(), 2);
}

#[test]
fn mirrored_solid_reuses_recipe_and_applies_explicit_thread_hand() {
    let project = TestDirectory::new();
    let setup = json!({"command":"project_batch","commands":[
        {"session":"rod","request":{"command":"set_parameters","parameters":{"rod_length":12}}},
        {"session":"rod","request":{"command":"set_solid","solid":{"name":"Drive rod","base":{
            "shape":"stepped_rod","origin_mm":[3,0,0],"axis":[1,0,0],
            "steps":[{"id":"thread","span_mm":[0,{"param":"rod_length"}],"diameter_mm":8,"finish":{
                "kind":"thread","designation":"M8 x 1.25","hand":"right","engagement_length_mm":8
            }}]
        },"operations":[]}}}
    ]});
    let (output, result) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{result}");
    let mut command = json!({"command":"mirror_solid","source_session":"rod","name":"Mirrored rod",
        "plane_origin_mm":[0,0,0],"normal":[2,0,0],"thread_hand":"reverse"});
    let (output, native) = run(&project.0, &[], &command);
    assert!(output.status.success(), "{native}");
    assert_eq!(
        native["result"]["bounds_mm"]["min"],
        json!([-15.0, -4.0, -4.0])
    );
    assert_eq!(
        native["result"]["bounds_mm"]["max"],
        json!([-3.0, 4.0, 4.0])
    );
    assert_eq!(
        native["result"]["mirrored_thread_callouts"][0]["hand"],
        "left"
    );

    let mut arguments = command.clone();
    arguments.as_object_mut().unwrap().remove("command");
    let request = |arguments| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"mirror_solid","arguments":arguments}})
    };
    let (_, mcp) = run(&project.0, &["--mcp"], &request(arguments.clone()));
    assert_eq!(mcp["result"]["structuredContent"], native);
    command["thread_hand"] = json!("preserve");
    let (output, native) = run(&project.0, &[], &command);
    assert!(output.status.success(), "{native}");
    assert_eq!(
        native["result"]["mirrored_thread_callouts"][0]["hand"],
        "right"
    );

    let update = json!({"command":"set_parameters","parameters":{"rod_length":14}});
    let (output, reply) = run(&project.0, &[], &update);
    assert!(output.status.success(), "{reply}");
    let (_, report) = run(&project.0, &[], &json!({"command":"inspect"}));
    assert_eq!(report["result"]["size_mm"][0], 14.0);
    assert_eq!(report["result"]["recipe"]["base"]["source_session"], "rod");

    let path = project.0.join(".cad/session-default/part.json");
    let saved = fs::read(&path).unwrap();
    command["normal"] = json!([0, 0, 0]);
    arguments["normal"] = json!([0, 0, 0]);
    let (output, invalid) = run(&project.0, &[], &command);
    assert!(!output.status.success());
    let (_, mcp) = run(&project.0, &["--mcp"], &request(arguments));
    assert_eq!(mcp["result"]["structuredContent"], invalid);
    assert_eq!(fs::read(&path).unwrap(), saved);
}

#[test]
fn face_trim_refreshes_named_datum_and_weld_report_separates_gap_from_overlap() {
    let project = TestDirectory::new();
    let shell = json!({"name":"Block","base":{"shape":"box","min_mm":[0,0,0],"max_mm":[10,10,10]},"operations":[]});
    let plane = |x| {
        json!({"command":"set_part_spec","spec":{"mounting_datums":{
            "face":{"kind":"plane","origin_mm":[x,0,0],"normal":[2,0,0]}
        }}})
    };
    let setup = json!({"command":"project_batch","commands":[
        {"session":"host","request":{"command":"set_solid","solid":shell}},
        {"session":"host","request":plane(7.125)},
        {"session":"target","request":{"command":"set_solid","solid":shell}}
    ]});
    let (output, reply) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{reply}");

    let trim = json!({"command":"trim_to_datum","id":"host-face","host_session":"host","datum":"face",
        "offset_mm":0.125,"keep_normal_side":false});
    let (output, first) = run(&project.0, &["--session", "target"], &trim);
    assert!(output.status.success(), "{first}");
    assert_eq!(first["result"]["bounds_mm"]["max"][0], 7.25);
    let (output, reply) = run(&project.0, &["--session", "host"], &plane(8.125));
    assert!(output.status.success(), "{reply}");
    let mut arguments = trim.clone();
    arguments.as_object_mut().unwrap().remove("command");
    let mcp = |arguments| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"trim_to_datum","arguments":arguments}})
    };
    let (_, reply) = run(
        &project.0,
        &["--session", "target", "--mcp"],
        &mcp(arguments.clone()),
    );
    let refreshed = &reply["result"]["structuredContent"]["result"];
    assert_eq!(refreshed["bounds_mm"]["max"][0], 8.25);
    assert_eq!(
        refreshed["solid"]["operations"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        refreshed["solid"]["operations"][0]["face_reference"]["datum"],
        "face"
    );
    let path = project.0.join(".cad/session-target/part.json");
    let saved = fs::read(&path).unwrap();
    arguments["datum"] = json!("missing");
    let (_, invalid) = run(
        &project.0,
        &["--session", "target", "--mcp"],
        &mcp(arguments),
    );
    assert_eq!(invalid["result"]["isError"], true);
    assert_eq!(fs::read(&path).unwrap(), saved);

    let assembly = json!({"command":"set_assembly","assembly":{"name":"Fit fixture","items":[
        {"id":"work","session":"target"},
        {"id":"near","session":"host","translation_mm":[8.75,0,0]},
        {"id":"clash","session":"host","translation_mm":[8,0,0]},
        {"id":"far","session":"host","translation_mm":[20,0,0]}
    ]}});
    let (output, reply) = run(&project.0, &[], &assembly);
    assert!(output.status.success(), "{reply}");
    let fit = json!({"pairs":[["work","near"],["work","clash"],["work","far"]],"search_mm":2});
    let (output, reply) = run(
        &project.0,
        &[],
        &json!({"command":"check_weld_fit","fit":fit}),
    );
    assert!(output.status.success(), "{reply}");
    let pairs = &reply["result"]["pairs"];
    assert_eq!(pairs[0]["minimum_gap_mm"], 0.5);
    assert_eq!(pairs[0]["overlap_mm3"], 0.0);
    let overlap = pairs[1]["overlap_mm3"].as_f64().unwrap();
    assert!((overlap - 25.0).abs() < 1e-7);
    assert_eq!(pairs[2]["minimum_gap_mm"], Value::Null);
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"check_weld_fit","arguments":{"fit":fit}}});
    let (_, remote) = run(&project.0, &["--mcp"], &request);
    assert_eq!(remote["result"]["structuredContent"], reply);
}

#[test]
fn bent_round_tube_develops_stock_from_a_tangent_arc() {
    let project = TestDirectory::new();
    let setup = json!({"command":"project_batch","commands":[
        {"session":"bend","request":{"command":"set_tube_stock","stock":{
            "TUBE-12":{"material_grade":"test grade","condition":"test condition","diameter_mm":12,"wall_mm":1}
        }}},
        {"session":"bend","request":{"command":"set_nodes","nodes_mm":{
            "start":[0,0,0],"corner":[100,0,0],"end":[100,60,0]
        }}}
    ]});
    let (output, reply) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{reply}");

    let mut solid = json!({"name":"Bent tube","base":{
        "shape":"bent_round_tube","start_mm":{"node":"start"},"corner_mm":{"node":"corner"},
        "end_mm":{"node":"end"},"bend_radius_mm":20,"stock_ref":"TUBE-12"
    },"operations":[]});
    let set = |solid: &Value| json!({"command":"set_solid","solid":solid});
    let mcp = |solid: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"set_solid","arguments":{"solid":solid}}})
    };
    let arguments = &["--session", "bend"];
    let (output, native) = run(&project.0, arguments, &set(&solid));
    assert!(output.status.success(), "{native}");
    assert_eq!(native["result"]["size_mm"], json!([106.0, 66.0, 12.0]));
    let (_, remote) = run(&project.0, &["--session", "bend", "--mcp"], &mcp(&solid));
    assert_eq!(remote["result"]["structuredContent"], native);

    let assembly = json!({"command":"set_assembly","assembly":{
        "name":"Bent member fixture","items":[{"id":"rail","session":"bend"}]
    }});
    let (output, reply) = run(&project.0, &["--session", "frame"], &assembly);
    assert!(output.status.success(), "{reply}");
    let cut_list = json!({"command":"tube_cut_list"});
    let (_, report) = run(&project.0, &["--session", "frame"], &cut_list);
    let cut = &report["result"]["pieces"][0];
    assert_eq!(cut["placement"], "rail");
    assert_eq!(cut["stock"]["reference"], "TUBE-12");
    assert_eq!(cut["bend"]["angle_deg"], 90.0);
    assert_eq!(cut["bend"]["straight_lengths_mm"], json!([80.0, 40.0]));
    let length = 120.0 + 10.0 * std::f64::consts::PI;
    assert!((cut["developed_length_mm"].as_f64().unwrap() - length).abs() < 1e-6);
    let approximate_volume = native["result"]["volume_mm3"].as_f64().unwrap();
    let analytic_volume = 11.0 * std::f64::consts::PI * length;
    assert!((approximate_volume / analytic_volume - 1.0).abs() < 0.01);

    let movement = json!({"command":"set_nodes","nodes_mm":{"end":[100,70,0]}});
    let (output, reply) = run(&project.0, &[], &movement);
    assert!(output.status.success(), "{reply}");
    let (_, moved) = run(&project.0, &["--session", "frame"], &cut_list);
    let moved_cut = &moved["result"]["pieces"][0];
    assert_eq!(
        moved_cut["bend"]["straight_lengths_mm"],
        json!([80.0, 50.0])
    );
    let moved_length = moved_cut["developed_length_mm"].as_f64().unwrap();
    assert!((moved_length - length - 10.0).abs() < 1e-6);

    let file = project.0.join(".cad/session-bend/part.json");
    let saved = fs::read(&file).unwrap();
    for (radius, expected) in [(6, "exceed"), (71, "does not fit")] {
        solid["base"]["bend_radius_mm"] = json!(radius);
        let (output, native) = run(&project.0, arguments, &set(&solid));
        assert!(!output.status.success());
        assert!(native["error"].as_str().unwrap().contains(expected));
        let (_, remote) = run(&project.0, &["--session", "bend", "--mcp"], &mcp(&solid));
        assert_eq!(remote["result"]["structuredContent"], native);
        assert_eq!(fs::read(&file).unwrap(), saved);
    }
}

#[test]
fn stepped_rod_wrench_flats_cut_only_the_clocked_grip() {
    let project = TestDirectory::new();
    let parameters = json!({"command":"set_parameters","parameters":{"width":10,"clock":0}});
    let (status, reply) = run(&project.0, &[], &parameters);
    assert!(status.status.success(), "{reply}");

    let mut rod = json!({"name":"Clocked wrench grip","base":{
        "shape":"stepped_rod","origin_mm":[5,20,30],"axis":[1,0,0],"steps":[
            {"id":"left","span_mm":[-15,0],"diameter_mm":8},
            {"id":"grip","span_mm":[0,18],"diameter_mm":12,"finish":{
                "kind":"grip","across_flats_mm":{"param":"width"},"clock_deg":{"param":"clock"}
            }},
            {"id":"right","span_mm":[18,36],"diameter_mm":8}
        ]
    },"operations":[]});
    let native = |rod: &Value| json!({"command":"set_solid","solid":rod});
    let mcp = |rod: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"set_solid","arguments":{"solid":rod}}})
    };
    let (status, saved) = run(&project.0, &[], &native(&rod));
    assert!(status.status.success(), "{saved}");
    let (_, remote) = run(&project.0, &["--mcp"], &mcp(&rod));
    assert_eq!(remote["result"]["structuredContent"], saved);
    assert_eq!(saved["result"]["size_mm"], json!([51.0, 10.0, 12.0]));
    assert_eq!(
        saved["result"]["solid"]["base"]["steps"][1]["finish"]["across_flats_mm"],
        10.0
    );

    let parameters = json!({"command":"set_parameters","parameters":{"clock":90}});
    let (status, reply) = run(&project.0, &[], &parameters);
    assert!(status.status.success(), "{reply}");
    let (_, rotated) = run(&project.0, &[], &json!({"command":"inspect"}));
    assert_eq!(rotated["result"]["size_mm"], json!([51.0, 12.0, 10.0]));
    assert_eq!(
        rotated["result"]["volume_mm3"],
        saved["result"]["volume_mm3"]
    );

    let mut round = rod.clone();
    round["base"]["steps"][1]["finish"] = json!({"kind":"grip"});
    let (status, uncut) = run(&project.0, &["--session", "round"], &native(&round));
    assert!(status.status.success(), "{uncut}");
    let removed = uncut["result"]["volume_mm3"].as_f64().unwrap()
        - saved["result"]["volume_mm3"].as_f64().unwrap();
    let segment_area = 36.0 * (5.0_f64 / 6.0).acos() - 5.0 * 11.0_f64.sqrt();
    let expected = 2.0 * segment_area * 18.0;
    // The cylinder mesh approximates each circular segment with flat facets.
    assert!((removed - expected).abs() / expected < 0.02);

    let path = project.0.join(".cad/session-default/part.json");
    let initial = fs::read(&path).unwrap();
    rod["base"]["steps"][1]["finish"]["across_flats_mm"] = json!(12);
    let (status, invalid) = run(&project.0, &[], &native(&rod));
    assert!(!status.status.success());
    assert!(invalid["error"].as_str().unwrap().contains("across-flats"));
    let (_, remote) = run(&project.0, &["--mcp"], &mcp(&rod));
    assert_eq!(remote["result"]["structuredContent"], invalid);
    assert_eq!(fs::read(&path).unwrap(), initial);
}

#[test]
fn stepped_rod_round_trips_grips_threads_and_parametric_shoulders() {
    let project = TestDirectory::new();
    let parameters = json!({"command":"set_parameters","parameters":{"rod_length":48}});
    let (status, reply) = run(&project.0, &[], &parameters);
    assert!(status.status.success(), "{reply}");

    let mut solid = json!({"name":"Adjustable rod","base":{
        "shape":"stepped_rod","origin_mm":[18,0,0],"axis":[1,0,0],"steps":[
            {"id":"left-end","span_mm":[-12,0],"diameter_mm":8,"finish":{
                "kind":"thread","designation":"M8 x 1.25","hand":"left","engagement_length_mm":9
            }},
            {"id":"tool-grip","span_mm":[0,24],"diameter_mm":12,"finish":{"kind":"grip"}},
            {"id":"right-end","span_mm":[24,{"param":"rod_length"}],"diameter_mm":8,"finish":{
                "kind":"thread","designation":"M8 x 1.25","hand":"right","engagement_length_mm":16
            }}
        ]
    },"operations":[]});
    let mcp_command = |solid: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"set_solid","arguments":{"solid":solid}}})
    };
    let (status, cli) = run(
        &project.0,
        &[],
        &json!({"command":"set_solid","solid":solid}),
    );
    assert!(status.status.success(), "{cli}");
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_command(&solid));
    assert_eq!(cli, mcp["result"]["structuredContent"]);

    let (_, inspected) = run(&project.0, &[], &json!({"command":"inspect"}));
    assert_eq!(cli["result"], inspected["result"]);
    let result = &inspected["result"];
    assert_eq!(result["size_mm"], json!([60.0, 12.0, 12.0]));
    assert_eq!(
        result["recipe"]["base"]["steps"][2]["span_mm"][1],
        json!({"param":"rod_length"})
    );
    let steps = &result["solid"]["base"]["steps"];
    assert_eq!(steps[1]["finish"]["kind"], "grip");
    assert_eq!(steps[0]["finish"]["hand"], "left");
    assert_eq!(steps[2]["finish"]["hand"], "right");
    assert_eq!(steps[2]["finish"]["engagement_length_mm"], 16.0);

    let update = json!({"command":"set_parameters","parameters":{"rod_length":50}});
    let (status, reply) = run(&project.0, &[], &update);
    assert!(status.status.success(), "{reply}");
    let (_, inspected) = run(&project.0, &[], &json!({"command":"inspect"}));
    assert_eq!(inspected["result"]["size_mm"][0], 62.0);

    let saved = project.0.join(".cad/session-default/part.json");
    let before = fs::read(&saved).unwrap();
    solid["base"]["steps"][0]["finish"]["engagement_length_mm"] = json!(13);
    let (status, cli) = run(
        &project.0,
        &[],
        &json!({"command":"set_solid","solid":solid}),
    );
    assert!(!status.status.success());
    assert!(cli["error"].as_str().unwrap().contains("left-end"));
    assert_eq!(fs::read(&saved).unwrap(), before);
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_command(&solid));
    assert_eq!(mcp["result"]["isError"], true);
    assert_eq!(mcp["result"]["structuredContent"], cli);
    assert_eq!(fs::read(&saved).unwrap(), before);
}

#[test]
fn service_access_detects_intermediate_blockers_and_preserves_open_bores() {
    let project = TestDirectory::new();
    for (session, solid) in [
        (
            "pin",
            json!({"name":"Pin envelope","base":{
            "shape":"box","min_mm":[0,0,0],"max_mm":[2,2,2]
        },"operations":[]}),
        ),
        (
            "wall",
            json!({"name":"Thin wall","base":{
            "shape":"box","min_mm":[5,0,0],"max_mm":[5.1,2,2]
        },"operations":[]}),
        ),
        (
            "tube",
            json!({"name":"Open socket envelope","base":{
                "shape":"cylinder","diameter_mm":8,"start_mm":[0,0,0],"end_mm":[0,0,4]
            },"operations":[{"op":"subtract","id":"socket-bore","tool":{
                "shape":"cylinder","diameter_mm":6,"start_mm":[0,0,-1],"end_mm":[0,0,5]
            }}]}),
        ),
        (
            "shaft",
            json!({"name":"Shaft within socket bore","base":{
            "shape":"box","min_mm":[-1,-1,7],"max_mm":[1,1,8]
        },"operations":[]}),
        ),
        (
            "seat",
            json!({"name":"Contact seat","base":{
                "shape":"box","min_mm":[1.9,0,0],"max_mm":[2.1,2,2]
            },"operations":[]}),
        ),
    ] {
        let (_, saved) = run(
            &project.0,
            &["--session", session],
            &json!({"command":"set_solid","solid":solid}),
        );
        assert_eq!(saved["ok"], true, "{saved}");
    }
    let assembly = json!({"command":"set_assembly","assembly":{"name":"Service envelopes","items":[
        {"id":"wall","session":"wall"},{"id":"pin","session":"pin"},
        {"id":"tube","session":"tube"},{"id":"shaft","session":"shaft"},
        {"id":"seat","session":"seat"}
    ],"joints":[{"id":"move-wall","item":"wall","kind":"prismatic","origin_mm":[0,0,0],
        "axis":[0,1,0],"limits":[0,10],"step":1}]}});
    let (_, saved) = run(&project.0, &[], &assembly);
    assert_eq!(saved["ok"], true, "{saved}");
    let model_path = project.0.join(".cad/session-default/part.json");
    let initial_model = fs::read(&model_path).unwrap();

    let mut request = json!({"command":"check_service_access","access":{
        "moving":["pin"],"obstacles":["wall"],"translation_mm":[10,0,0]
    }});
    let mcp = |request: &Value| {
        let message = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"check_service_access","arguments":{"access":request["access"]}
        }});
        run(&project.0, &["--mcp"], &message).1
    };
    let (_, blocked) = run(&project.0, &[], &request);
    assert_eq!(blocked["ok"], true, "{blocked}");
    assert_eq!(blocked["result"]["clear"], false);
    assert_eq!(blocked["result"]["initial"]["interference"], false);
    let collision = &blocked["result"]["sweep"]["collisions"][0];
    assert_eq!(collision["moving"], "pin");
    assert_eq!(collision["stationary"], "wall");
    assert!((collision["volume_mm3"].as_f64().unwrap() - 0.4).abs() < 1e-9);
    assert_eq!(mcp(&request)["result"]["structuredContent"], blocked);

    request["access"]["pose_cases"] = json!({"installed":{},"wall-away":{"move-wall":5}});
    let (_, series) = run(&project.0, &[], &request);
    assert_eq!(series["result"]["clear"], false, "{series}");
    assert_eq!(series["result"]["cases"]["installed"]["clear"], false);
    assert_eq!(series["result"]["cases"]["wall-away"]["clear"], true);
    assert_eq!(
        series["result"]["cases"]["wall-away"]["pose"]["move-wall"],
        5.0
    );
    assert_eq!(mcp(&request)["result"]["structuredContent"], series);
    request["access"]
        .as_object_mut()
        .unwrap()
        .remove("pose_cases");

    request["access"]["pose"] = json!({"move-wall":5});
    let (_, posed) = run(&project.0, &[], &request);
    assert_eq!(posed["result"]["clear"], true, "{posed}");

    request["access"] = json!({"moving":["pin"],"obstacles":["wall","seat"],"translation_mm":[10,0,0],
        "initial_contacts":[{"id":"pin-seat","moving":"pin","obstacle":"seat",
            "region_mm":{"min":[1.8,-1,-1],"max":[2,1,3]},"max_volume_mm3":0.25}]
    });
    let (_, allowed) = run(&project.0, &[], &request);
    assert_eq!(
        allowed["result"]["initial_contacts"][0]["status"], "allowed",
        "{allowed}"
    );
    let sweeps = allowed["result"]["sweep"]["collisions"].as_array().unwrap();
    let volume = |items: &[Value], target| {
        items
            .iter()
            .find(|hit| hit["stationary"] == target)
            .unwrap()["volume_mm3"]
            .as_f64()
            .unwrap()
    };
    assert!((volume(sweeps, "wall") - 0.4).abs() < 1e-9);
    assert!((volume(sweeps, "seat") - 0.6).abs() < 1e-9);
    let initial = allowed["result"]["initial"]["collisions"]
        .as_array()
        .unwrap();
    assert!((volume(initial, "seat") - 0.2).abs() < 1e-9);
    assert_eq!(mcp(&request)["result"]["structuredContent"], allowed);
    request["access"]["initial_contacts"][0]["max_volume_mm3"] = json!(0.15);
    let (_, limited) = run(&project.0, &[], &request);
    assert_eq!(
        limited["result"]["initial_contacts"][0]["status"],
        "exceeds_limit"
    );
    let initial = limited["result"]["initial"]["collisions"]
        .as_array()
        .unwrap();
    assert!((volume(initial, "seat") - 0.4).abs() < 1e-9);

    request["access"] = json!({"moving":["tube"],"obstacles":["shaft"],"translation_mm":[0,0,10]});
    let (_, hollow) = run(&project.0, &[], &request);
    assert_eq!(hollow["result"]["clear"], true, "{hollow}");

    request["access"]["obstacles"] = json!(["tube"]);
    let (output, invalid) = run(&project.0, &[], &request);
    assert!(!output.status.success());
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("overlap at placement 'tube'"),
        "{invalid}"
    );
    assert_eq!(mcp(&request)["result"]["structuredContent"], invalid);
    assert_eq!(fs::read(model_path).unwrap(), initial_model);
}

#[test]
fn joint_stack_reports_pose_aware_seating_grip_and_projection_limits() {
    let project = TestDirectory::new();
    let cylinder = |start, end, diameter| json!({"shape":"cylinder","start_mm":[start,0,0],"end_mm":[end,0,0],"diameter_mm":diameter});
    let pin = json!({"command":"set_solid","solid":{
        "name":"Pin","base":cylinder(0,20,8),
        "operations":[{"op":"add","id":"thread","tool":cylinder(19,30,7)}]
    }});
    let washer = json!({"command":"set_solid","solid":{
        "name":"Bored support","base":cylinder(0,5,13),
        "operations":[{"op":"subtract","id":"bore","tool":cylinder(-1,6,9)}]
    }});
    assert_eq!(run(&project.0, &["--session", "pin"], &pin).1["ok"], true);
    assert_eq!(
        run(&project.0, &["--session", "washer"], &washer).1["ok"],
        true
    );
    let assembly = json!({"command":"set_assembly","assembly":{"name":"Pin stack","items":[
        {"id":"pin","session":"pin"},
        {"id":"head-support","session":"washer"},
        {"id":"tail-support","session":"washer","translation_mm":[5,0.2,0]},
        {"id":"nut","session":"washer","translation_mm":[18,0,0]}
    ],"joints":[{"id":"nut-travel","item":"nut","kind":"prismatic","origin_mm":[0,0,0],
        "axis":[1,0,0],"limits":[0,10],"step":1}],"pose":{"nut-travel":2}}});
    let (_, saved) = run(&project.0, &[], &assembly);
    assert_eq!(saved["ok"], true, "{saved}");
    let model_path = project.0.join(".cad/session-default/part.json");
    let initial_model = fs::read(&model_path).unwrap();

    let mut request = json!({"command":"check_joint_stack","stack":{
        "pin":{"placement":"pin","thread_feature":"thread"},
        "stack":[
          {"id":"first","placement":"head-support","bore_feature":"bore","support":true},
          {"id":"last","placement":"tail-support","bore_feature":"bore","support":true}
        ],
        "locknut":{"id":"nut","placement":"nut","bore_feature":"bore"},
        "projection_tolerances":{"tip_offset_mm":[-0.2,0.1],"locknut_face_offset_mm":[-0.1,0.4]}
    }});
    let (_, saved_pose) = run(&project.0, &[], &request);
    assert_eq!(saved_pose["ok"], true, "{saved_pose}");
    let measured = &saved_pose["result"];
    assert_eq!(measured["grip_mm"], 20.0);
    assert_eq!(measured["seating"][1]["gap_mm"], 0.0);
    assert_eq!(measured["support_span"]["centre_span_mm"], 5.0);
    assert_eq!(measured["stack"][1]["bore"]["max_axis_offset_mm"], 0.2);
    assert_eq!(
        measured["stack"][1]["bore"]["estimated_radial_margin_mm"],
        0.3
    );
    assert_eq!(measured["thread_projection_mm"], 5.0);
    assert_eq!(measured["thread_projection_limits_mm"], json!([4.4, 5.2]));

    request["stack"]["pose"] = json!({"nut-travel":4});
    let (_, overridden) = run(&project.0, &[], &request);
    assert_eq!(overridden["result"]["thread_projection_mm"], 3.0);
    assert_eq!(overridden["result"]["grip_shortfall_mm"], 2.0);
    let mcp = |request: &Value| {
        let mut arguments = request.clone();
        arguments.as_object_mut().unwrap().remove("command");
        let message = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"check_joint_stack","arguments":arguments
        }});
        run(&project.0, &["--mcp"], &message).1
    };
    assert_eq!(mcp(&request)["result"]["structuredContent"], overridden);

    request["stack"]["stack"][1]["bore_feature"] = json!("missing");
    let (output, cli) = run(&project.0, &[], &request);
    assert!(!output.status.success());
    assert!(
        cli["error"]
            .as_str()
            .unwrap()
            .contains("Joint stack member 'last'")
    );
    assert_eq!(mcp(&request)["result"]["structuredContent"], cli);
    assert_eq!(fs::read(model_path).unwrap(), initial_model);
}

#[test]
fn installed_section_matches_cli_and_mcp_at_saved_and_overridden_pose() {
    let project = TestDirectory::new();
    let pin = json!({"command":"set_solid","solid":{"name":"Service pin","base":{
        "shape":"box","min_mm":[0,-2,-2],"max_mm":[10,2,2]
    },"operations":[]}});
    let (_, saved) = run(&project.0, &["--session", "pin"], &pin);
    assert_eq!(saved["ok"], true, "{saved}");
    let assembly = json!({"command":"set_assembly","assembly":{"name":"Pin stack","items":[
        {"id":"moving-pin","session":"pin"},
        {"id":"other-pin","session":"pin","translation_mm":[0,0,20]},
        {"id":"fixed-pin","session":"pin","translation_mm":[20,0,0]}
    ],"joints":[{"id":"withdraw","item":"moving-pin","kind":"prismatic","origin_mm":[0,0,0],
        "axis":[1,0,0],"limits":[0,10],"step":1}],"pose":{"withdraw":2}}});
    let (_, saved) = run(&project.0, &[], &assembly);
    assert_eq!(saved["ok"], true, "{saved}");
    let model_path = project.0.join(".cad/session-default/part.json");
    let initial_model = fs::read(&model_path).unwrap();

    let plane = json!({"origin_mm":[0,0,0],"axis":[1,0,0],"radial":[0,1,0]});
    let mut request = json!({"command":"export_assembly_section","plane":plane,
        "placements":["moving-pin","other-pin","fixed-pin"],"output_path":"installed.svg"});
    let (output, cli) = run(&project.0, &[], &request);
    assert!(output.status.success(), "{cli}");
    let sections = &cli["result"]["sections"];
    assert_eq!(sections[0]["axial_bounds_mm"], json!([2.0, 12.0]));
    assert_eq!(sections[0]["radial_bounds_mm"], json!([-2.0, 2.0]));
    assert!(sections[1]["axial_bounds_mm"].is_null());
    let svg_path = project.0.join("installed.svg");
    let sheet = fs::read_to_string(&svg_path).unwrap();
    assert!(sheet.contains("Service pin · moving-pin"));
    assert!(sheet.contains("Outside the section plane"));
    assert!(sheet.contains("fill-rule=\"evenodd\""));

    request["pose"] = json!({"withdraw":5});
    let (_, cli) = run(&project.0, &[], &request);
    assert_eq!(
        cli["result"]["sections"][0]["axial_bounds_mm"],
        json!([5.0, 15.0])
    );
    let mcp = |request: &Value| {
        let mut arguments = request.clone();
        arguments.as_object_mut().unwrap().remove("command");
        let message = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"export_assembly_section","arguments":arguments
        }});
        run(&project.0, &["--mcp"], &message).1
    };
    let reply = mcp(&request);
    assert_eq!(reply["result"]["structuredContent"], cli);

    let assembled_svg = fs::read_to_string(&svg_path).unwrap();
    request["explode_axial_mm"] = json!({"moving-pin":-12});
    let (_, exploded) = run(&project.0, &[], &request);
    let sections = &exploded["result"]["sections"];
    assert_eq!(sections[0]["display_axial_offset_mm"], -12.0);
    assert_eq!(sections[0]["axial_bounds_mm"], json!([5.0, 15.0]));
    assert_eq!(sections[2]["axial_bounds_mm"], json!([20.0, 30.0]));
    assert_eq!(mcp(&request)["result"]["structuredContent"], exploded);
    let exploded_svg = fs::read_to_string(&svg_path).unwrap();
    assert!(exploded_svg.contains("Exploded assembly section"));
    let contours = |svg: &str| {
        svg.lines()
            .filter(|line| line.contains("fill-rule="))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_ne!(contours(&assembled_svg), contours(&exploded_svg));

    let valid_sheet = fs::read(svg_path).unwrap();
    request["placements"] = json!(["unknown-pin"]);
    let (output, cli) = run(&project.0, &[], &request);
    assert!(!output.status.success());
    assert!(
        cli["error"]
            .as_str()
            .unwrap()
            .contains("Unknown section placement path")
    );
    let reply = mcp(&request);
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert_eq!(reply["result"]["structuredContent"], cli);
    assert_eq!(
        fs::read(project.0.join("installed.svg")).unwrap(),
        valid_sheet
    );
    assert_eq!(fs::read(model_path).unwrap(), initial_model);
}

#[test]
fn machining_operations_follow_datums_and_preserve_saved_parts_on_error() {
    let project = TestDirectory::new();
    let setup = json!({"command":"set_nodes","nodes_mm":{"face":[0,0,2],"pocket":[8,2,6]}});
    let (output, reply) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{reply}");

    let mut request = json!({"command":"set_solid","solid":{"name":"Machined block",
    "base":{"shape":"box","min_mm":[0,0,0],"max_mm":[10,10,10]},
    "operations":[
        {"op":"planar_trim","id":"face","origin_mm":{"node":"face"},"normal":[0,0,2]},
        {"op":"subtract","id":"pocket","tool":{"shape":"oriented_box","origin_mm":{"node":"pocket"},
            "size_mm":[4,3,5],"x_axis":[0,2,0],"y_axis":[-1,0,0]}}
    ]}});
    let (output, cli) = run(&project.0, &[], &request);
    assert!(output.status.success(), "{cli}");
    assert_eq!(cli["result"]["volume_mm3"], 752.0);
    assert_eq!(cli["result"]["bounds_mm"]["min"], json!([0.0, 0.0, 2.0]));

    request["solid"]["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "op":"corner_chamfer","id":"chamfer","origin_mm":{"node":"face"},
            "inward_normals":[[2,0,0],[0,3,0]],"setbacks_mm":[2,3]
        }));
    let (output, cli) = run(&project.0, &[], &request);
    assert!(output.status.success(), "{cli}");
    assert_eq!(cli["result"]["volume_mm3"], 728.0);

    let mcp_request = |solid: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"set_solid","arguments":{"solid":solid}}})
    };
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_request(&request["solid"]));
    assert_eq!(mcp["result"]["structuredContent"], cli);
    let path = project.0.join(".cad/session-default/part.json");
    let original = fs::read(&path).unwrap();

    request["solid"]["operations"][1]["tool"]["y_axis"] = json!([0, 1, 0]);
    let (output, invalid) = run(&project.0, &[], &request);
    assert!(!output.status.success());
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("must be perpendicular")
    );
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_request(&request["solid"]));
    assert_eq!(mcp["result"]["structuredContent"], invalid);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn coaxial_profile_matches_separate_overlapping_bore_cuts() {
    let project = TestDirectory::new();
    let mut solid = json!({"name":"Stepped bore","base":{
        "shape":"box","min_mm":[-10,-10,0],"max_mm":[10,10,20]
    },"operations":[
        {"op":"subtract","id":"through","tool":{"shape":"cylinder","center_mm":[0,0],"z_mm":[-1,21],"diameter_mm":8}},
        {"op":"subtract","id":"seat","tool":{"shape":"cylinder","center_mm":[0,0],"z_mm":[15,21],"diameter_mm":12}}
    ]});
    let (output, original) = run(
        &project.0,
        &["--session", "original"],
        &json!({"command":"set_solid","solid":solid}),
    );
    assert!(output.status.success(), "{original}");

    solid["operations"] = json!([{"op":"subtract","id":"bearing-bore","tool":{
        "shape":"coaxial_profile","origin_mm":[0,0,0],"axis":[0,0,2],
        "sections":[{"id":"through","span_mm":[-1,21],"diameter_mm":8},
                    {"id":"seat","span_mm":[15,21],"diameter_mm":12}]
    }}]);
    let (output, combined) = run(
        &project.0,
        &[],
        &json!({"command":"set_solid","solid":solid}),
    );
    assert!(output.status.success(), "{combined}");
    assert_eq!(
        original["result"]["volume_mm3"],
        combined["result"]["volume_mm3"]
    );
    let (_, comparison) = run(
        &project.0,
        &[],
        &json!({"command":"check_interference","other_session":"original"}),
    );
    let common = comparison["result"]["collisions"][0]["overlap_mm3"]
        .as_f64()
        .unwrap();
    let total = combined["result"]["volume_mm3"].as_f64().unwrap();
    assert!((common - total).abs() < 0.000001);

    let drawing = json!({"command":"export_drawing","section_feature":"bearing-bore","output_path":"section.svg"});
    let (output, reply) = run(&project.0, &[], &drawing);
    assert!(output.status.success(), "{reply}");
    let sheet = fs::read_to_string(project.0.join("section.svg")).unwrap();
    let section_path = sheet
        .lines()
        .find(|line| line.contains("fill-rule=\"evenodd\""))
        .unwrap();
    assert_eq!(section_path.matches('Z').count(), 2);
    assert!(sheet.contains("Ø8.000"));
    assert!(sheet.contains("Ø12.000"));

    let spec = json!({"command":"set_part_spec","spec":{
        "material":"Example alloy & condition",
        "critical_dimensions":{"seat":{
            "nominal_mm":12,"limits_mm":[12,12.01],"fit":"example fit",
            "inspection":"Check with bore gauge"
        }}
    }});
    let (output, reply) = run(&project.0, &[], &spec);
    assert!(output.status.success(), "{reply}");

    let drawing = json!({"command":"export_drawing","section_feature":"bearing-bore",
        "include_part_spec":true,"output_path":"section.svg"});
    let (output, cli) = run(&project.0, &[], &drawing);
    assert!(output.status.success(), "{cli}");
    let mcp = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"export_drawing","arguments":{"section_feature":"bearing-bore",
            "include_part_spec":true,"output_path":"section.svg"}
    }});
    let (_, reply) = run(&project.0, &["--mcp"], &mcp);
    assert_eq!(reply["result"]["structuredContent"], cli);
    let sheet = fs::read_to_string(project.0.join("section.svg")).unwrap();
    assert!(sheet.contains("Nominal cutter dimensions"));
    assert!(sheet.contains("Authored part specification"));
    assert!(sheet.contains("Example alloy &amp; condition"));
    assert!(sheet.contains("12 mm nominal · limits 12 to 12.01 mm · fit example fit"));
    assert!(sheet.contains("Check with bore gauge"));

    let long_spec = json!({"command":"set_part_spec","spec":{"process":"long note ".repeat(400)}});
    assert!(run(&project.0, &[], &long_spec).0.status.success());
    let (output, overflow) = run(&project.0, &[], &drawing);
    assert!(!output.status.success());
    assert!(overflow["error"].as_str().unwrap().contains("does not fit"));
    assert_eq!(
        fs::read_to_string(project.0.join("section.svg")).unwrap(),
        sheet
    );

    solid["operations"][0]["tool"]["sections"][0]["span_mm"][1] = json!(15);
    let (output, adjacent) = run(
        &project.0,
        &[],
        &json!({"command":"set_solid","solid":solid}),
    );
    assert!(output.status.success(), "{adjacent}");
    assert_eq!(
        adjacent["result"]["volume_mm3"],
        combined["result"]["volume_mm3"]
    );

    solid["operations"][0]["tool"]["sections"][0]["span_mm"][1] = json!(14);
    let (output, reply) = run(
        &project.0,
        &[],
        &json!({"command":"set_solid","solid":solid}),
    );
    assert!(!output.status.success());
    assert!(
        reply["error"]
            .as_str()
            .unwrap()
            .contains("sections cannot have gaps")
    );
}

#[test]
fn fishmouth_uses_the_host_outside_envelope_and_refreshes_in_place() {
    let project = TestDirectory::new();
    let target = json!({"command":"set_solid","solid":{"name":"Member","base":{
        "shape":"round_tube","diameter_mm":8,"wall_mm":1,"start_mm":[0,0,0],"end_mm":[40,0,0]
    },"operations":[]}});
    let host = |shape, x| {
        let mut base =
            json!({"shape":shape,"diameter_mm":14,"start_mm":[x,0,-20],"end_mm":[x,0,20]});
        if shape == "round_tube" {
            base["wall_mm"] = json!(1);
        }
        json!({"command":"set_solid","solid":{"name":"Host","base":base,"operations":[]}})
    };
    for (session, request) in [
        ("hollow", host("round_tube", 40)),
        ("solid", host("cylinder", 40)),
        ("member-a", target.clone()),
        ("member-b", target),
    ] {
        let (output, reply) = run(&project.0, &["--session", session], &request);
        assert!(output.status.success(), "{reply}");
    }

    let cope = |host| json!({"command":"cope_tube","id":"outboard","host_session":host,"radial_allowance_mm":0.25});
    let (output, hollow) = run(&project.0, &["--session", "member-a"], &cope("hollow"));
    assert!(output.status.success(), "{hollow}");
    let (output, solid) = run(&project.0, &["--session", "member-b"], &cope("solid"));
    assert!(output.status.success(), "{solid}");
    assert_eq!(
        hollow["result"]["volume_mm3"],
        solid["result"]["volume_mm3"]
    );

    let (output, reply) = run(
        &project.0,
        &["--session", "hollow"],
        &host("round_tube", 42),
    );
    assert!(output.status.success(), "{reply}");
    let member = &["--session", "member-a"];
    let (_, stale) = run(
        &project.0,
        member,
        &json!({"command":"inspect_boolean_operands"}),
    );
    assert_eq!(stale["result"]["operands"][0]["status"], "stale");
    let refresh = json!({"command":"refresh_boolean_operand","id":"outboard"});
    let (output, revised) = run(&project.0, member, &refresh);
    assert!(output.status.success(), "{revised}");
    assert_ne!(
        revised["result"]["volume_mm3"],
        hollow["result"]["volume_mm3"]
    );
    let (_, report) = run(&project.0, member, &json!({"command":"tube_cut_list"}));
    let cut = &report["result"]["pieces"][0]["operations"][0];
    assert_eq!(cut["id"], "outboard");
    assert_eq!(cut["treatment"], "fishmouth");
    assert_eq!(cut["host_session"], "hollow");
    assert_eq!(cut["radial_allowance_mm"], 0.25);
}

#[test]
fn shared_tube_stock_updates_linked_members_atomically() {
    let project = TestDirectory::new();
    let stock = |diameter| {
        json!({"TUBE-12":{"material_grade":"test grade","condition":"test condition",
        "diameter_mm":diameter,"wall_mm":1}})
    };
    let setup = json!({"command":"project_batch","commands":[
        {"session":"fore","request":{"command":"set_tube_stock","stock":stock(12)}},
        {"session":"fore","request":{"command":"set_parameters","parameters":{"length_mm":60}}},
        {"session":"fore","request":{"command":"set_solid","solid":{"name":"Fore","base":{
            "shape":"round_tube","stock_ref":"TUBE-12","start_mm":[0,0,0],"end_mm":[{"param":"length_mm"},0,0]
        },"operations":[]}}},
        {"session":"aft","request":{"command":"set_solid","solid":{"name":"Aft","base":{
            "shape":"round_tube","stock_ref":"TUBE-12","start_mm":[0,0,0],"end_mm":[50,0,0],
            "start_cut":{"angle_deg":45,"setback_mm":7}
        },"operations":[]}}},
        {"session":"weldment","request":{"command":"set_assembly","assembly":{"name":"Weldment","items":[
            {"id":"fore","session":"fore","parameter_overrides":{"length_mm":65}},
            {"id":"aft","session":"aft"}
        ]}}}
    ]});
    let (output, reply) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{reply}");

    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"set_tube_stock","arguments":{"stock":stock(13)}
    }});
    let (_, reply) = run(&project.0, &["--mcp"], &request);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert_eq!(
        reply["result"]["structuredContent"]["result"]["validated_sessions"],
        json!(["aft", "fore"])
    );

    let (_, reply) = run(
        &project.0,
        &["--session", "weldment"],
        &json!({"command":"tube_cut_list"}),
    );
    let pieces = &reply["result"]["pieces"];
    assert_eq!(pieces[0]["blank_length_mm"], 65.0);
    assert_eq!(pieces[0]["outside_diameter_mm"], 13.0);
    assert_eq!(pieces[1]["outside_diameter_mm"], 13.0);
    assert_eq!(pieces[1]["stock"]["reference"], "TUBE-12");

    let file = project.0.join(".cad/parameters.json");
    let saved = fs::read(&file).unwrap();
    let invalid = json!({"command":"set_tube_stock","stock":stock(16)});
    let (output, invalid) = run(&project.0, &[], &invalid);
    assert!(!output.status.success());
    assert!(
        invalid["error"].as_str().unwrap().contains("session 'aft'"),
        "{invalid}"
    );
    assert_eq!(fs::read(file).unwrap(), saved);
}

#[test]
fn tube_cut_list_reports_stock_and_nested_instance_lengths() {
    let project = TestDirectory::new();
    let setup = json!({"command":"project_batch","commands":[
        {"session":"tube","request":{"command":"set_parameters","parameters":{"length_mm":60}}},
        {"session":"tube","request":{"command":"set_solid","solid":{"name":"Tube","base":{
            "shape":"round_tube","start_mm":[0,0,0],"end_mm":[{"param":"length_mm"},0,0],
            "diameter_mm":12,"wall_mm":1,"stock":{"reference":"TEST-12","material_grade":"test grade","condition":"test condition"}
        },"operations":[]}}},
        {"session":"group","request":{"command":"set_assembly","assembly":{"name":"Group","items":[
            {"id":"left","session":"tube"},{"id":"right","session":"tube","parameter_overrides":{"length_mm":80}}
        ]}}},
        {"session":"weldment","request":{"command":"set_assembly","assembly":{"name":"Weldment","items":[
            {"id":"members","session":"group"}
        ]}}}
    ]});
    let (output, reply) = run(&project.0, &[], &setup);
    assert!(output.status.success(), "{reply}");

    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"tube_cut_list","arguments":{}
    }});
    let (_, reply) = run(&project.0, &["--session", "weldment", "--mcp"], &request);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let pieces = &reply["result"]["structuredContent"]["result"]["pieces"];
    assert_eq!(pieces[0]["stock"]["reference"], "TEST-12");
    assert_eq!(pieces[0]["placement"], "members/left");
    assert_eq!(pieces[0]["end_treatment"], "square");
    assert_eq!(pieces[0]["blank_length_mm"], 60.0);
    assert_eq!(pieces[1]["placement"], "members/right");
    assert_eq!(pieces[1]["blank_length_mm"], 80.0);
    assert_eq!(pieces[1]["finished_axial_extent_mm"], 80.0);

    let request = json!({"command":"export_drawing","output_path":"tube.svg"});
    let (output, reply) = run(&project.0, &["--session", "tube"], &request);
    assert!(output.status.success(), "{reply}");
    let sheet = fs::read_to_string(project.0.join("tube.svg")).unwrap();
    assert_eq!(sheet.matches("<path class=\"profile\" d=\"M").count(), 3);
    assert!(sheet.contains("TEST-12 / test grade / test condition"));
    assert!(sheet.contains("Nominal blank 60.000 mm"));
    assert!(sheet.contains("Start · square blank face"));

    let mut mitre = setup["commands"][1]["request"].clone();
    mitre["solid"]["base"]["start_cut"] = json!({"angle_deg":45,"setback_mm":10,"clock_deg":0});
    let (output, reply) = run(&project.0, &["--session", "mitre"], &mitre);
    assert!(output.status.success(), "{reply}");
    let (_, reply) = run(
        &project.0,
        &["--session", "mitre"],
        &json!({"command":"tube_cut_list"}),
    );
    let piece = &reply["result"]["pieces"][0];
    assert_eq!(piece["end_treatment"], "mitre");
    assert_eq!(piece["blank_length_mm"], 60.0);
    let extent = piece["finished_axial_extent_mm"].as_f64().unwrap();
    assert!((extent - 56.0).abs() < 0.03, "{piece}");

    mitre["solid"]["base"]["start_cut"]["setback_mm"] = json!(2);
    let (output, reply) = run(&project.0, &["--session", "mitre"], &mitre);
    assert!(!output.status.success());
    assert!(reply["error"].as_str().unwrap().contains("setback"));
}

#[test]
fn cutter_refresh_preserves_snapshot_padding_and_adopts_legacy_sources() {
    let project = TestDirectory::new();
    let cutter = json!({"name":"Old cutter","base":{"shape":"box","min_mm":[2,2,-1],"max_mm":[4,4,9]},"operations":[]});
    let target = json!({"name":"Tray","base":{"shape":"box","min_mm":[0,0,0],"max_mm":[8,8,8]},
        "operations":[{"op":"subtract","id":"opening","tool":{"shape":"padded","padding_mm":0.25,
            "source":{"shape":"construction","solid":cutter}}}]});
    let save = json!({"command":"project_batch","commands":[
        {"session":"cutter","request":{"command":"set_solid","solid":cutter}},
        {"session":"tray","request":{"command":"set_solid","solid":target}}
    ]});
    let (output, reply) = run(&project.0, &[], &save);
    assert!(output.status.success(), "{reply}");
    let tray = &["--session", "tray"];
    let mut updated = cutter;
    updated["base"]["max_mm"][0] = json!(5);
    let save = json!({"command":"set_solid","solid":updated});
    assert!(
        run(&project.0, &["--session", "cutter"], &save)
            .0
            .status
            .success()
    );

    let (_, snapshot) = run(&project.0, tray, &json!({"command":"inspect"}));
    let old_tool = &snapshot["result"]["solid"]["operations"][0]["tool"];
    assert_eq!(old_tool["source"]["solid"]["base"]["max_mm"][0], 4.0);
    assert_eq!(old_tool["source"]["source_session"], Value::Null);
    let refresh = json!({"command":"refresh_boolean_operand","id":"opening"});
    let (_, no_source) = run(&project.0, tray, &refresh);
    assert_eq!(no_source["ok"], false);

    let adopt =
        json!({"command":"refresh_boolean_operand","id":"opening","other_session":"cutter"});
    let (output, adopted) = run(&project.0, tray, &adopt);
    assert!(output.status.success(), "{adopted}");
    let tool = &adopted["result"]["solid"]["operations"][0]["tool"];
    assert_eq!(tool["source"]["source_session"], "cutter");
    assert_eq!(tool["source"]["solid"]["base"]["max_mm"][0], 5.0);
    assert_eq!(tool["padding_mm"], 0.25);
    assert!(
        adopted["result"]["volume_mm3"].as_f64().unwrap()
            < snapshot["result"]["volume_mm3"].as_f64().unwrap()
    );

    let path = project.0.join(".cad/session-tray/part.json");
    let audit = json!({"command":"inspect_boolean_operands","project_wide":true});
    let (_, current) = run(&project.0, &[], &audit);
    assert_eq!(current["result"]["operands"][0]["status"], "current");

    updated["base"]["max_mm"][0] = json!(6);
    let save = json!({"command":"set_solid","solid":updated});
    assert!(
        run(&project.0, &["--session", "cutter"], &save)
            .0
            .status
            .success()
    );
    let before_audit = fs::read(&path).unwrap();
    let (_, stale) = run(&project.0, &[], &audit);
    assert_eq!(stale["result"]["operands"][0]["status"], "stale");
    assert_eq!(stale["result"]["operands"][0]["operation_id"], "opening");
    assert_eq!(fs::read(&path).unwrap(), before_audit);

    let mcp = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"refresh_boolean_operand","arguments":{"id":"opening"}
    }});
    let (_, mcp) = run(&project.0, &["--session", "tray", "--mcp"], &mcp);
    let refreshed = &mcp["result"]["structuredContent"]["result"]["solid"]["operations"][0];
    assert_eq!(refreshed["id"], "opening");
    assert_eq!(refreshed["tool"]["padding_mm"], 0.25);
    assert_eq!(
        refreshed["tool"]["source"]["solid"]["base"]["max_mm"][0],
        6.0
    );
    let (_, current) = run(&project.0, &[], &audit);
    assert_eq!(current["result"]["operands"][0]["status"], "current");
    let original = fs::read(&path).unwrap();
    let invalid =
        json!({"command":"refresh_boolean_operand","id":"opening","other_session":"missing"});
    assert!(!run(&project.0, tray, &invalid).0.status.success());
    assert_eq!(fs::read(path).unwrap(), original);

    let boolean = json!({"command":"boolean_solid","op":"subtract","other_session":"cutter"});
    let (output, reply) = run(&project.0, tray, &boolean);
    assert!(output.status.success(), "{reply}");
    let saved = &reply["result"]["solid"]["operations"][1];
    assert_eq!(saved["id"], "boolean-1");
    assert_eq!(saved["tool"]["source_session"], "cutter");
}

#[test]
fn feature_measurements_match_mcp_and_leave_the_model_unchanged() {
    let project = TestDirectory::new();
    let part = json!({"command":"set_part","part":{
        "name":"Two holes","profile_mm":[[0,0],[30,0],[30,20],[0,20]],"height_mm":2,
        "through_holes":[
            {"center_mm":[5,5],"diameter_mm":3},
            {"center_mm":[20,5],"diameter_mm":3}
        ],
        "components":[{"name":"Connector","min_mm":[27,7,2],"max_mm":[33,13,6]}]
    }});
    let (output, _) = run(&project.0, &[], &part);
    assert!(output.status.success());
    let path = project.0.join(".cad/session-default/part.json");
    let original = fs::read(&path).unwrap();

    let (output, direct) = run(&project.0, &[], &json!({"command":"list_features"}));
    let (_, mcp) = run(
        &project.0,
        &["--mcp"],
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_features","arguments":{}}}),
    );
    assert!(output.status.success());
    assert_eq!(direct, mcp["result"]["structuredContent"]);

    let features = direct["result"]["features"].as_array().unwrap();
    let bounds = features
        .iter()
        .find(|feature| feature["id"] == "part-bounds")
        .unwrap();
    let dimensions: Vec<_> = bounds["dimensions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dimension| dimension["value_mm"].as_f64().unwrap())
        .collect();
    assert_eq!(dimensions, [33.0, 20.0, 6.0]);
    let connector = features
        .iter()
        .find(|feature| feature["id"] == "component-1")
        .unwrap();
    assert_eq!(connector["label"], "Connector");
    assert_eq!(connector["dimensions"][2]["value_mm"], 4.0);

    let hole = features
        .iter()
        .find(|feature| feature["id"] == "hole-1")
        .unwrap();
    let center = hole["snap_points"]
        .as_array()
        .unwrap()
        .iter()
        .find(|point| point["kind"] == "center")
        .unwrap();
    assert_eq!(center["point_mm"], json!([5.0, 5.0, 2.0]));

    for (from, expected) in [("hole-1", true), ("unknown", false)] {
        let (output, direct) = run(
            &project.0,
            &[],
            &json!({"command":"measure_features","from":from,"to":"hole-2"}),
        );
        let (_, mcp) = run(
            &project.0,
            &["--mcp"],
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
                "name":"measure_features","arguments":{"from":from,"to":"hole-2"}
            }}),
        );
        assert_eq!(output.status.success(), expected);
        assert_eq!(direct, mcp["result"]["structuredContent"]);
        assert_eq!(mcp["result"]["isError"], !expected);
        if expected {
            assert_eq!(direct["result"]["value_mm"], 15.0);
        }
    }
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn exports_selected_render_paths_through_cli_and_mcp() {
    let project = TestDirectory::new();
    for (session, request) in [
        (
            "block",
            json!({"command":"set_solid","solid":{
                "name":"Block","base":{"shape":"box","min_mm":[0,0,0],"max_mm":[2,3,4]},"operations":[]
            }}),
        ),
        (
            "group",
            json!({"command":"set_assembly","assembly":{
                "name":"Group","items":[{"id":"left","session":"block"},{"id":"right","session":"block","translation_mm":[12,0,0]}]
            }}),
        ),
        (
            "review",
            json!({"command":"set_assembly","assembly":{
                "name":"Review","items":[{"id":"group","session":"group"}]
            }}),
        ),
    ] {
        let (output, reply) = run(&project.0, &["--session", session], &request);
        assert!(output.status.success(), "{reply}");
    }

    let cli = json!({"command":"export_render","placements":["group/left"],
        "assembly_frame":true,"output_path":"left.png"});
    let (output, reply) = run(&project.0, &["--session", "review"], &cli);
    assert!(output.status.success(), "{reply}");
    assert_eq!(reply["result"]["component_count"], 1);

    let mcp = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"export_render","arguments":{"placements":["group","group/right"],
            "assembly_frame":true,"output_path":"group.png"}
    }});
    let (_, reply) = run(&project.0, &["--session", "review", "--mcp"], &mcp);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert_eq!(
        reply["result"]["structuredContent"]["result"]["component_count"],
        2
    );

    let read_image = |name| {
        let file = fs::File::open(project.0.join(name)).unwrap();
        let mut image = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
        let mut pixels = vec![0; image.output_buffer_size()];
        let info = image.next_frame(&mut pixels).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (1040, 780, png::ColorType::Rgba)
        );
        pixels
    };
    let left = read_image("left.png");
    let group = read_image("group.png");
    assert!(left.chunks_exact(4).any(|pixel| pixel[3] == 255));
    assert!(
        left.chunks_exact(4)
            .zip(group.chunks_exact(4))
            .any(|(a, b)| a[3] == 0 && b[3] == 255)
    );
    assert!(
        left.chunks_exact(4)
            .zip(group.chunks_exact(4))
            .all(|(a, b)| a[3] == 0 || a == b)
    );

    let invalid = json!({"command":"export_render","placements":["group/missing"],"output_path":"invalid.png"});
    let (output, reply) = run(&project.0, &["--session", "review"], &invalid);
    assert!(!output.status.success());
    assert!(reply["error"].as_str().unwrap().contains("group/missing"));
    assert!(!project.0.join("invalid.png").exists());
}

#[test]
fn shared_nodes_move_a_tube_and_panel_and_reject_a_nonplanar_update() {
    let project = TestDirectory::new();
    let request = json!({"command":"set_nodes","nodes_mm":{
        "front-left":[0,0,0],"front-right":[80,0,0],
        "rear-right":[80,40,0],"rear-left":[0,40,0]
    }});
    let (output, reply) = run(&project.0, &[], &request);
    assert!(output.status.success(), "{reply}");

    let start = json!({"node":"front-left"});
    let end = json!({"node":"front-right"});
    let tube = json!({
        "name":"tube","base":{"shape":"round_tube","start_mm":start,"end_mm":end,
            "diameter_mm":10,"wall_mm":1},
        "operations":[],"datum_edges":[{"id":"axis","from_mm":start,"to_mm":end}]
    });
    let panel = json!({
        "name":"panel","base":{"shape":"planar_panel",
            "loop_mm":[start,end,{"node":"rear-right"},{"node":"rear-left"}],"thickness_mm":2},
        "operations":[]
    });
    for (session, solid) in [("tube", tube), ("panel", panel)] {
        let request = json!({"command":"set_solid","solid":solid});
        let (output, reply) = run(&project.0, &["--session", session], &request);
        assert!(output.status.success(), "{reply}");
        assert_eq!(reply["result"]["recipe"], solid);
    }
    let tube_path = project.0.join(".cad/session-tube/part.json");
    let panel_path = project.0.join(".cad/session-panel/part.json");
    let recipes = [
        fs::read(&tube_path).unwrap(),
        fs::read(&panel_path).unwrap(),
    ];

    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"set_nodes","arguments":{"nodes_mm":{"front-right":[100,0,0]}}
    }});
    let (_, reply) = run(&project.0, &["--mcp"], &request);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert_eq!(
        reply["result"]["structuredContent"]["result"]["validated_sessions"],
        json!(["panel", "tube"])
    );
    let (_, tube) = run(
        &project.0,
        &["--session", "tube"],
        &json!({"command":"inspect"}),
    );
    assert_eq!(
        tube["result"]["solid"]["datum_edges"][0]["to_mm"],
        json!([100.0, 0.0, 0.0])
    );
    let (_, panel) = run(
        &project.0,
        &["--session", "panel"],
        &json!({"command":"inspect"}),
    );
    assert_eq!(panel["result"]["bounds_mm"]["max"][0], 100.0);
    let (_, nodes) = run(&project.0, &[], &json!({"command":"list_nodes"}));
    assert_eq!(
        nodes["result"]["nodes_mm"]["front-right"],
        json!([100.0, 0.0, 0.0])
    );

    let node_path = project.0.join(".cad/parameters.json");
    let saved_nodes = fs::read(&node_path).unwrap();
    let request = json!({"command":"set_nodes","nodes_mm":{
        "front-right":[110,0,0],"rear-left":[0,40,10]
    }});
    let (output, reply) = run(&project.0, &[], &request);
    assert!(!output.status.success());
    assert!(
        reply["error"].as_str().unwrap().contains("coplanar"),
        "{reply}"
    );
    assert_eq!(fs::read(node_path).unwrap(), saved_nodes);
    assert_eq!(
        [fs::read(tube_path).unwrap(), fs::read(panel_path).unwrap()],
        recipes
    );
}

#[test]
fn shared_parameters_regenerate_sources_and_reject_invalid_updates_atomically() {
    let project = TestDirectory::new();
    let args = &["--session", "tray"];
    let initial = json!({"command":"set_parameters","parameters":{
        "seat_z_mm":10,
        "lid_top_mm":{"expr":["+",{"param":"seat_z_mm"},2.4]}
    }});
    assert!(run(&project.0, args, &initial).0.status.success());

    for (session, lower, upper) in [
        ("tray", json!(0), json!({"param":"seat_z_mm"})),
        (
            "lid",
            json!({"param":"seat_z_mm"}),
            json!({"param":"lid_top_mm"}),
        ),
    ] {
        let construction = json!({"command":"set_solid","solid":{
            "name":session,"base":{"shape":"box","min_mm":[0,0,lower],"max_mm":[20,15,upper]},
            "operations":[]
        }});
        let (output, reply) = run(&project.0, &["--session", session], &construction);
        assert!(output.status.success(), "{reply}");
        assert_eq!(reply["result"]["recipe"], construction["solid"]);
    }
    let tray_path = project.0.join(".cad/session-tray/part.json");
    let lid_path = project.0.join(".cad/session-lid/part.json");
    let original = [fs::read(&tray_path).unwrap(), fs::read(&lid_path).unwrap()];

    let patch = json!({"parameters":{"seat_z_mm":15}});
    let mcp_request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"set_parameters","arguments":patch}});
    let (_, mcp) = run(&project.0, &["--mcp"], &mcp_request);
    assert_eq!(mcp["result"]["isError"], false);
    assert_eq!(
        mcp["result"]["structuredContent"]["result"]["validated_sessions"],
        json!(["lid", "tray"])
    );
    let (_, tray) = run(&project.0, args, &json!({"command":"inspect"}));
    let (_, lid) = run(
        &project.0,
        &["--session", "lid"],
        &json!({"command":"inspect"}),
    );
    assert_eq!(tray["result"]["bounds_mm"]["max"][2], 15.0);
    assert_eq!(lid["result"]["bounds_mm"]["min"][2], 15.0);
    assert_eq!(lid["result"]["bounds_mm"]["max"][2], 17.4);

    let parameter_path = project.0.join(".cad/parameters.json");
    let updated = fs::read(&parameter_path).unwrap();
    let invalid = json!({"command":"set_parameters","parameters":{"seat_z_mm":-1}});
    let (output, rejected) = run(&project.0, args, &invalid);
    assert!(!output.status.success());
    assert!(rejected["error"].as_str().unwrap().contains("tray"));
    assert_eq!(fs::read(parameter_path).unwrap(), updated);
    assert_eq!(
        [fs::read(tray_path).unwrap(), fs::read(lid_path).unwrap()],
        original
    );
}

#[test]
fn mesh_snapshot_freezes_geometry_and_reports_limits_over_cli_and_mcp() {
    let project = TestDirectory::new();
    let session = ["--session", "fixture"];
    let (out, result) = run(&project.0, &session, &json!({
        "command":"set_solid","solid":{"name":"Block",
            "base":{"shape":"box","min_mm":[0,0,0],"max_mm":[20,30,40]},"operations":[]}
    }));
    assert!(out.status.success(), "{result}");
    let (_, cli) = run(&project.0, &session, &json!({"command":"mesh_snapshot"}));
    let (_, mcp) = run(&project.0, &["--session", "fixture", "--mcp"], &json!({
        "jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"mesh_snapshot","arguments":{}}
    }));
    let result = &cli["result"];
    assert_eq!(result["units"], "mm");
    assert_eq!(result["vertices_frame"], "world");
    assert_eq!(result["parts"][0]["id"], "fixture");
    assert!(result["parts"][0]["spec"].is_null());
    assert!(!result["warnings"].as_array().unwrap().is_empty());
    assert_eq!(result["parts"][0]["mesh"]["triangles"].as_array().unwrap().len(), 12);
    assert_eq!(result, &mcp["result"]["structuredContent"]["result"]);
}
