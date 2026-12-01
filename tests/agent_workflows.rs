use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("atk-cad-workflows-{}-{stamp}", std::process::id()));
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
fn failed_batch_keeps_earlier_edits_and_skips_later_exports_in_cli_and_mcp() {
    let project = TestDirectory::new();
    let cli_project = project.0.join("cli");
    let mcp_project = project.0.join("mcp");
    fs::create_dir(&cli_project).unwrap();
    fs::create_dir(&mcp_project).unwrap();

    let part: Value =
        serde_json::from_str(include_str!("../examples/stepped-bracket.json")).unwrap();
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
        serde_json::from_str(include_str!("../examples/stepped-bracket.json")).unwrap();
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
        serde_json::from_str(include_str!("../examples/stepped-bracket.json")).unwrap();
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
    let original = fs::read(&path).unwrap();
    let mcp = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"refresh_boolean_operand","arguments":{"id":"opening"}
    }});
    let (_, mcp) = run(&project.0, &["--session", "tray", "--mcp"], &mcp);
    assert_eq!(mcp["result"]["structuredContent"], adopted);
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
