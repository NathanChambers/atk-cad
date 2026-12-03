use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "atk-cad-kinematics-{}-{timestamp}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn command(&self, session: &str, request: Value) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_atk-cad-cli"))
            .arg("--project")
            .arg(&self.0)
            .args(["--session", session, "--command", &request.to_string()])
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&output.stderr)))
    }

    fn run(&self, session: &str, request: Value) -> Value {
        let reply = self.command(session, request);
        assert_eq!(reply["ok"], true, "{reply}");
        reply["result"].clone()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn external_results_reopen_without_changing_the_source_and_track_dependency_edits() {
    let project = Project::new();
    let solid = |size| {
        json!({"command":"set_solid","solid":{
            "name":"Lid","base":{"shape":"box","min_mm":[0,0,0],"max_mm":[size,20,2]},"operations":[]
        }})
    };
    project.run("lid", solid(40));
    project.run(
        "hinge",
        json!({"command":"set_assembly","assembly":{
            "name":"Hinge","items":[{"id":"lid","session":"lid"}]
        }}),
    );
    let snapshot = project.run("hinge", json!({"command":"analysis_snapshot"}));
    let bundle = json!({
        "schema_version":1,"source":{"session":"hinge","revision":snapshot["revision"],"snapshot_schema_version":1},
        "solver":{"name":"example","version":"1"},"case":{"id":"hinge","label":"Open lid"},
        "geometry":{"frame":"assembly","length_unit":"mm"},"sweep":{"label":"Angle","unit":"deg"},
        "metrics":{"span":{"label":"Span","unit":"mm"}},"overlays":{"pivot":{"label":"Pivot","kind":"axis"}},
        "samples":[
            {"status":"solved","value":0,"placements":{"lid":snapshot["placements"][0]["transform"]},
                "metrics":{"span":null},"overlays":{"pivot":{"origin_mm":[0,0,0],"direction":[0,1,0]}}},
            {"status":"failed","value":12,"diagnostic":"No solution"}
        ]
    });
    let register =
        |id, bundle: &Value| json!({"command":"register_kinematics","id":id,"bundle":bundle});
    let inspect = json!({"command":"inspect_kinematics","id":"run"});
    let list = json!({"command":"list_kinematics"});
    let initial = project.run("hinge", register("run", &bundle));
    assert_eq!(initial["status"], "current");
    assert_eq!(project.run("hinge", inspect.clone()), initial);
    assert_eq!(project.run("hinge", register("run", &bundle)), initial);
    assert_eq!(
        project.run("hinge", list.clone())["runs"][0]["sample_count"],
        2
    );
    assert_eq!(
        project.run("hinge", json!({"command":"analysis_snapshot"})),
        snapshot
    );

    let mut invalid = bundle.clone();
    invalid["samples"][0]["placements"]["lid"]["axes"][2] = json!([0, 0, -1]);
    assert_eq!(
        project.command("hinge", register("invalid", &invalid))["ok"],
        false
    );
    assert_eq!(
        project.command("hinge", register("run", &invalid))["ok"],
        false
    );
    invalid = bundle.clone();
    invalid["samples"][1]["metrics"] = json!({"span":4});
    assert_eq!(
        project.command("hinge", register("invalid", &invalid))["ok"],
        false
    );

    project.run("lid", solid(41));
    assert_eq!(project.run("hinge", list)["runs"][0]["status"], "stale");
    let stale = project.run("hinge", inspect.clone());
    assert_eq!(stale["status"], "stale");
    assert_eq!(stale["bundle"], bundle);
    assert_eq!(
        project.command("hinge", register("other", &bundle))["ok"],
        false
    );
    assert_eq!(project.run("hinge", register("run", &bundle)), stale);

    let new_snapshot = project.run("hinge", json!({"command":"analysis_snapshot"}));
    let mut new_bundle = bundle.clone();
    new_bundle["source"]["revision"] = new_snapshot["revision"].clone();
    assert_eq!(
        project.run("hinge", register("other", &new_bundle))["status"],
        "current"
    );
    let runs = project.run("hinge", json!({"command":"list_kinematics"}));
    assert_eq!(runs["runs"][0]["status"], "current");
    assert_eq!(runs["runs"][1]["status"], "stale");

    fs::remove_file(project.0.join(".cad/session-hinge/part.json")).unwrap();
    assert_eq!(
        project.run("hinge", inspect)["status"],
        "source_unavailable"
    );
}
