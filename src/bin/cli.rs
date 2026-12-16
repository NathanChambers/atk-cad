#[path = "../discovery.rs"]
mod discovery;
fn main() -> std::process::ExitCode {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--interfaces")) {
        if let Err(error) = discovery::interfaces() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return std::process::ExitCode::SUCCESS;
    }
    if std::env::args_os().skip(1).eq([std::ffi::OsStr::new("--discover")]) {
        if let Err(error) = discovery::discover() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return std::process::ExitCode::SUCCESS;
    }
    if std::env::args_os().skip(1).eq([std::ffi::OsStr::new("--manifest")]) {
        let manifest = serde_json::json!({
            "editor": {"schema":1,"scope":"session","actions":["status","renew","pin","unpin","close_when_idle"],"transport":"editor_lease"},
            "interfaces": {"schema":1,"args":["--interfaces","SESSION"],"root":"cwd"},
            "exchange": {
                "schema": 1,
                "inputs": [],
                "outputs": [{"format":"image/png","command":"export_render","usage":"output_path: preview.png; optional assembly placements"},
                    {"format":"atk/cad-snapshot-v1","command":"mesh_snapshot","usage":"Use checkout adapter: python atk-cad/tools/cad_to_mesh.py --project ROOT --session ID --workspace ROOT/.mesh/workspaces/NEW. Requires checkout release binaries. Freezes placements, not constraints."}]
            },
            "discovery": {"schema":1,"args":["--discover"],"root":"cwd"},
            "schema": 1,
            "id": "cad",
            "version": env!("CARGO_PKG_VERSION"),
            "capabilities": ["solid.model", "solid.export", "mesh.snapshot", "query_surroundings", "pattern_holes", "patch_solid", "patch_assembly"],
            "produces": ["model/step", "image/svg", "image/png", "application/json"],
            "consumes": ["application/json"],
            "usage": "atk-cad-cli --session bracket --file recipes/bracket.json. Send export_step with optional output_path for STEP."
        });
        println!("{manifest}");
        return std::process::ExitCode::SUCCESS;
    }

    atk_cad::cli_main()
}
