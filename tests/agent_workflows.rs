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
