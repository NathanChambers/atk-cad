use crate::assembly::{Assembly, AssemblyInput, JointInput};
use crate::checks::{self, Step};
use crate::construction::{self, Patch, Response};
use crate::datum::DatumDefinition;
use crate::model::{Part, PartInput};
use crate::mounting::{self, MountPlacement};
use crate::parameters::{self, Parameters};
use crate::part_spec::{self, PartSpec};
use crate::solid::{MirrorThreadHand, SolidInput, SolidModel};
use crate::step_import::{self, StepUnitPolicy};
use crate::storage::{
    ASSEMBLY_VERSION, Model, PARAMETRIC_SOLID_VERSION, SOLID_VERSION, document_version,
    folder_document, list_sessions, load_model, load_model_and_recipe, load_model_with_parameters,
    load_parametric_recipe, load_part, load_saved_solid_recipe, normalize_folder, open_project,
    session_dir,
};
use crate::{
    drawing, editor_jobs, fastener, library, mcp, measurement, preview, query, recording, step, thumbnail,
    workspace,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, id};
use std::sync::atomic::{AtomicU64, Ordering};

const USAGE: &str = "atk-cad-cli [--project DIR] [--session ID] [--command JSON | --file FILE | --mcp] [--debug]\n\
Read a JSON command, array, or batch object from stdin by default. Use --batch to require an array.\n\
Use project_batch to send commands to explicitly named sessions in this project.\n\
Use batch_submit, batch_status, and editor_lease for persistent background jobs.\n\
Use --commands for machine-readable help and --output FILE for a single export.\n\
Use --replay FILE to read a debug recording, or --version for build identity.";
pub(crate) const MAX_BATCH_COMMANDS: usize = 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Batch {
        commands: Vec<Value>,
    },
    ProjectBatch {
        commands: Vec<Value>,
    },
    SetPart {
        part: PartInput,
    },
    SetSolid {
        solid: Value,
    },
    ImportStep {
        source_path: PathBuf,
        name: String,
        units: StepUnitPolicy,
        rotation_deg: [f64; 3],
        #[serde(default)]
        translation_mm: [f64; 3],
    },
    BooleanSolid {
        op: SolidBoolean,
        other_session: String,
        id: Option<String>,
        padding_mm: Option<Value>,
    },
    CopeTube {
        host_session: String,
        id: String,
        radial_allowance_mm: Value,
    },
    TrimToDatum {
        id: String,
        host_session: String,
        datum: String,
        offset_mm: f64,
        keep_normal_side: bool,
    },
    MirrorSolid {
        source_session: String,
        name: String,
        plane_origin_mm: Value,
        normal: Value,
        thread_hand: MirrorThreadHand,
    },
    RefreshBooleanOperand {
        id: String,
        other_session: Option<String>,
    },
    InspectBooleanOperands {
        #[serde(default)]
        project_wide: bool,
    },
    TubeCutList,
    CheckWeldFit {
        fit: crate::weld_fit::WeldFitInput,
    },
    PadSolid {
        padding_mm: Value,
    },
    SetParameters {
        parameters: serde_json::Map<String, Value>,
    },
    ListParameters,
    SetNodes {
        nodes_mm: std::collections::BTreeMap<String, [f64; 3]>,
    },
    ListNodes,
    SetDatums {
        datums: BTreeMap<String, DatumDefinition>,
    },
    ListDatums,
    SetTubeStock {
        stock: BTreeMap<String, parameters::TubeStockDefinition>,
    },
    ListTubeStock,
    SetAssembly {
        assembly: AssemblyInput,
    },
    SetJoint {
        joint: JointInput,
    },
    SetPose {
        pose: BTreeMap<String, f64>,
    },
    SetCheck {
        id: String,
        steps: Vec<Step>,
    },
    RunChecks {
        id: Option<String>,
    },
    MeshSnapshot,
    AnalysisSnapshot,
    RegisterKinematics {
        id: String,
        bundle: Value,
    },
    ListKinematics,
    InspectKinematics {
        id: String,
    },
    AssemblyBom {
        #[serde(default)]
        placements: Vec<String>,
    },
    QuerySurroundings {
        placement: String,
        radius_mm: f64,
        #[serde(default)]
        within: Vec<String>,
        #[serde(default)]
        pose: BTreeMap<String, f64>,
    },
    CheckAssemblyClearance {
        #[serde(default)]
        pose: BTreeMap<String, f64>,
        scopes: Option<crate::assembly::ClearanceScopes>,
    },
    CheckJointStack {
        stack: crate::joint_stack::JointStackInput,
    },
    CheckServiceAccess {
        access: crate::service_access::ServiceAccessInput,
    },
    CheckMotion {
        joint: String,
        #[serde(default)]
        pose: BTreeMap<String, f64>,
    },
    PatchSolid {
        #[serde(default)]
        response: Response,
        #[serde(default)]
        base: serde_json::Map<String, Value>,
        #[serde(default)]
        operations: Vec<Patch>,
    },
    PatchAssembly {
        #[serde(default)]
        response: Response,
        items: Vec<Patch>,
    },
    PatternHoles {
        pattern: construction::HolePattern,
        response: Option<Response>,
    },
    PlaceByDatum {
        placement: MountPlacement,
    },
    TraceParameter {
        name: String,
    },
    Inspect,
    ListSessions,
    ListViewerSessions,
    ViewerContext { id: Option<String> },
    ListViewerSnapshots,
    ViewerSnapshot { id: String },
    ListFolders,
    SetFolder {
        folder: String,
    },
    SetPartSpec {
        spec: PartSpec,
    },
    PartReport,
    ListTrash,
    TrashWorkspace,
    RestoreWorkspace,
    ListElements,
    InspectElement {
        id: String,
    },
    MeasureElements {
        from: String,
        to: String,
    },
    ListFeatures {
        placement: Option<String>,
    },
    MeasureFeatures {
        from: String,
        to: String,
        placement: Option<String>,
    },
    ExportStep {
        output_path: Option<PathBuf>,
    },
    ExportRender {
        #[serde(default)]
        placements: Vec<String>,
        #[serde(default)]
        assembly_frame: bool,
        output_path: Option<PathBuf>,
    },
    ExportDrawing {
        output_path: Option<PathBuf>,
        section_feature: Option<String>,
        #[serde(default)]
        include_part_spec: bool,
    },
    ExportAssemblySection {
        placements: Vec<String>,
        plane: crate::assembly_section::SectionPlane,
        #[serde(default)]
        pose: BTreeMap<String, f64>,
        #[serde(default)]
        explode_axial_mm: BTreeMap<String, f64>,
        output_path: Option<PathBuf>,
    },
    ExportStl {
        #[serde(default)]
        flip: bool,
        output_path: Option<PathBuf>,
    },
    CheckInterference {
        other_session: String,
    },
    ListFasteners,
    InspectFastener {
        size: String,
    },
    CheckFastenerJoin {
        join: fastener::JoinInput,
    },
    Help {
        topic: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SolidBoolean {
    Union,
    Subtract,
    Intersect,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectBatchStep {
    session: String,
    request: Value,
}

pub fn main() -> ExitCode {
    match run() {
        Ok(status) => status,
        Err(error) => {
            println!("{}", json!({"ok":false,"error":error}));
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|arg| arg == "--replay") {
        args.next();
        let path = args.next().ok_or("--replay requires a recording file")?;
        if args.peek().is_some() {
            return Err("Use --replay FILE as a standalone command".into());
        }
        recording::replay(Path::new(&path)).map_err(|error| error.to_string())?;
        return Ok(ExitCode::SUCCESS);
    }

    let mut project = PathBuf::from(".");
    let mut session = String::from("default");
    let mut source: Option<(&str, OsString)> = None;
    let mut output = None;
    let mut require_batch = false;
    let mut debug = false;
    let mut editor_job_host = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") if args.peek().is_none() => {
                println!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            Some("--version" | "-V") if args.peek().is_none() => {
                println!("atk-cad-cli {}", env!("CARGO_PKG_VERSION"));
                return Ok(ExitCode::SUCCESS);
            }
            Some("--commands") if args.peek().is_none() => {
                println!("{}", json!({"tools":mcp::catalog()}));
                return Ok(ExitCode::SUCCESS);
            }
            Some("--project") => {
                project = PathBuf::from(args.next().ok_or("--project requires a directory")?)
            }
            Some("--session") => {
                session = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or("--session requires a name")?
            }
            Some("--command" | "--file" | "--input" | "-i") if source.is_none() => {
                let kind = if arg == "--command" {
                    "command"
                } else {
                    "file"
                };
                let value = args
                    .next()
                    .ok_or_else(|| format!("--{kind} requires a value"))?;
                source = Some((kind, value));
            }
            Some("--output" | "-o") if output.is_none() => {
                output = Some(args.next().ok_or("--output requires a file path")?);
            }
            Some("--batch") if !require_batch => require_batch = true,
            Some("--debug") if !debug => debug = true,
            Some("--editor-job-host") if !editor_job_host => editor_job_host = true,
            Some("--mcp") if source.is_none() => source = Some(("mcp", OsString::new())),
            _ => return Err(USAGE.into()),
        }
    }

    let project = open_project(&project)?;
    let directory = session_dir(&project, &session)?;
    if editor_job_host {
        if source.is_some() || output.is_some() || require_batch || debug {
            return Err("Editor job host accepts only a project and session".into());
        }

        let job_directory = editor_job_directory(&directory)?;
        editor_jobs::serve(&job_directory, move |request| execute_request(&directory, request, None))?;
        return Ok(ExitCode::SUCCESS);
    }

    if matches!(source, Some(("mcp", _))) && (output.is_some() || require_batch) {
        return Err("--mcp cannot be combined with --output or --batch".into());
    }
    let mut recorder = None;
    if debug {
        recorder = Some(recording::Recording::create(&project, &session)?);
    }
    let input = match source {
        Some(("mcp", _)) => {
            mcp::serve(&directory, recorder.as_mut())?;
            return Ok(ExitCode::SUCCESS);
        }
        Some(("file", file)) => {
            fs::read_to_string(file).map_err(|error| format!("Read command file: {error}"))?
        }
        Some((_, command)) => command.into_string().map_err(|_| "Command must be UTF-8")?,
        None => {
            let mut command = String::new();
            io::stdin()
                .read_to_string(&mut command)
                .map_err(|error| error.to_string())?;
            command
        }
    };

    let mut request: Value =
        serde_json::from_str(&input).map_err(|error| format!("Read command JSON: {error}"))?;
    if require_batch && !request.is_array() {
        return Err("--batch requires a JSON command array".into());
    }
    if let Some(output) = output {
        add_output_path(&mut request, output)?;
    }
    let reply = execute_client_request(&directory, request, recorder.as_mut());
    println!("{reply}");
    Ok(if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn editor_job_directory(directory: &Path) -> Result<PathBuf, String> {
    let session = session_id(directory)?;
    let project = project_directory(directory)?;
    Ok(project.join(".cad").join("editor-sessions").join(format!("session-{session}")))
}

pub(crate) fn execute_client_request(
    directory: &Path,
    request: Value,
    recorder: Option<&mut recording::Recording>,
) -> Value {
    if request["command"].as_str().is_some_and(editor_jobs::is_control) {
        return editor_job_directory(directory).and_then(|job_directory| {
            let project = project_directory(directory)?;
            let session = session_id(directory)?;
            let arguments = [
                OsString::from("--project"),
                project.as_os_str().to_owned(),
                OsString::from("--session"),
                OsString::from(session),
            ];
            editor_jobs::route(&job_directory, &arguments, &request)
        }).unwrap_or_else(|error| json!({"ok":false,"error":error}));
    }

    execute_request(directory, request, recorder)
}

fn add_output_path(request: &mut Value, output: OsString) -> Result<(), String> {
    if !matches!(
        request["command"].as_str(),
        Some(
            "export_step"
                | "export_stl"
                | "export_drawing"
                | "export_render"
                | "export_assembly_section"
        )
    ) {
        return Err("--output requires a single export command".into());
    }
    if request.get("output_path").is_some() {
        return Err("Specify either --output or output_path once".into());
    }
    request["output_path"] = json!(
        output
            .into_string()
            .map_err(|_| "Output path must be UTF-8")?
    );
    Ok(())
}

pub(crate) fn execute_request(
    directory: &Path,
    request: Value,
    mut recorder: Option<&mut recording::Recording>,
) -> Value {
    if let Some(recorder) = recorder.as_mut() {
        recorder.event("request", &request);
    }
    let reply = match request {
        Value::Array(commands) => execute_batch(directory, commands),
        request => match parse_command(request) {
            Ok(Command::Batch { commands }) => execute_batch(directory, commands),
            Ok(Command::ProjectBatch { commands }) => execute_project_batch(directory, commands),
            Ok(command) => command_reply(execute(directory, command)),
            Err(error) => command_reply(Err(error)),
        },
    };
    if let Some(recorder) = recorder {
        recorder.event("reply", &reply);
    }
    reply
}

fn execute_batch(directory: &Path, commands: Vec<Value>) -> Value {
    if !(1..=MAX_BATCH_COMMANDS).contains(&commands.len()) {
        return json!({"ok":false,"replies":[],"error":format!("Expected 1 to {MAX_BATCH_COMMANDS} commands")});
    }

    for (index, command) in commands.iter().enumerate() {
        match command["command"].as_str() {
            Some("batch" | "project_batch") => {
                return json!({"ok":false,"replies":[],"failed_command":index + 1,"error":"Nested batches are unsupported"});
            }
            None | Some("") => {
                return json!({"ok":false,"replies":[],"failed_command":index + 1,"error":"Expected an object with a command name"});
            }
            _ => {}
        }
    }

    let mut replies = Vec::with_capacity(commands.len());
    for (index, request) in commands.into_iter().enumerate() {
        let result = parse_command(request).and_then(|command| execute(directory, command));
        match result {
            Ok(result) => replies.push(json!({"ok":true,"result":result})),
            Err(error) => {
                return json!({"ok":false,"replies":replies,"failed_command":index + 1,"error":error});
            }
        }
    }
    json!({"ok":true,"replies":replies})
}

fn execute_project_batch(directory: &Path, commands: Vec<Value>) -> Value {
    if !(1..=MAX_BATCH_COMMANDS).contains(&commands.len()) {
        return json!({"ok":false,"replies":[],"error":format!("Expected 1 to {MAX_BATCH_COMMANDS} commands")});
    }

    let project = match project_directory(directory) {
        Ok(project) => project,
        Err(error) => return json!({"ok":false,"replies":[],"error":error}),
    };
    let mut prepared = Vec::with_capacity(commands.len());
    for (index, step) in commands.into_iter().enumerate() {
        let result = prepare_project_step(project, step);
        match result {
            Ok(step) => prepared.push(step),
            Err(error) => {
                return json!({"ok":false,"replies":[],"failed_command":index + 1,"error":error});
            }
        }
    }

    let mut replies = Vec::with_capacity(prepared.len());
    for (index, (directory, session, name, command)) in prepared.into_iter().enumerate() {
        let checks = matches!(command, Command::RunChecks { .. });
        let mut reply = command_reply(execute(&directory, command));
        reply["session"] = json!(session);
        reply["command"] = json!(name);
        if checks && reply["ok"] == true && reply["result"]["passed"] != true {
            reply["ok"] = json!(false);
            reply["error"] = json!("Saved assembly checks did not pass");
        }
        if reply["ok"] == false {
            return json!({"ok":false,"replies":replies,"failed_command":index + 1,
                "failed_session":session,"error":reply["error"],"failed_reply":reply});
        }
        replies.push(reply);
    }

    json!({"ok":true,"replies":replies})
}

fn prepare_project_step(
    project: &Path,
    step: Value,
) -> Result<(PathBuf, String, String, Command), String> {
    let step: ProjectBatchStep =
        serde_json::from_value(step).map_err(|error| format!("Invalid project step: {error}"))?;
    let directory = session_dir(project, &step.session)?;
    let name = step.request["command"]
        .as_str()
        .filter(|name| !name.is_empty())
        .ok_or("Expected a project step request with a command name")?
        .to_string();
    if matches!(name.as_str(), "batch" | "project_batch") {
        return Err("Nested batches are unsupported".into());
    }

    let command = parse_command(step.request)?;
    Ok((directory, step.session, name, command))
}

fn parse_command(request: Value) -> Result<Command, String> {
    serde_json::from_value(request).map_err(|error| format!("Invalid command: {error}"))
}

fn command_reply(result: Result<Value, String>) -> Value {
    match result {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(error) => json!({"ok":false,"error":error}),
    }
}

fn execute(directory: &Path, command: Command) -> Result<Value, String> {
    let model_path = directory.join("part.json");
    match command {
        Command::Batch { .. } | Command::ProjectBatch { .. } => {
            Err("Nested batches are unsupported".into())
        }
        Command::Help { topic: None } => Ok(json!({"commands":mcp::catalog(),"read_topic":{"command":"help","topic":"workflow"}})),
        Command::Help { topic: Some(topic) } if topic == "workflow" => {
            Ok(json!({"topic":topic,"text":include_str!("../docs/workflow.md")}))
        }
        Command::Help { topic: Some(topic) } => mcp::command_schema(&topic),
        Command::ListSessions => {
            Ok(json!({"sessions":list_sessions(project_directory(directory)?)}))
        }
        Command::ListViewerSessions => crate::viewer_context::list(project_directory(directory)?, false),
        Command::ViewerContext { id } => crate::viewer_context::get(project_directory(directory)?, id.as_deref(), false),
        Command::ListViewerSnapshots => crate::viewer_context::list(project_directory(directory)?, true),
        Command::ViewerSnapshot { id } => crate::viewer_context::get(project_directory(directory)?, Some(&id), true),
        Command::ListFolders => library::folders(project_directory(directory)?),
        Command::ListTrash => {
            Ok(json!({"trash":workspace::list_trash(project_directory(directory)?)}))
        }
        Command::TrashWorkspace => workspace::trash(project_directory(directory)?, directory),
        Command::RestoreWorkspace => workspace::restore(project_directory(directory)?, directory),
        Command::SetFolder { folder } => {
            if !model_path.is_file() {
                return Err("Save a model in this session before assigning its folder".into());
            }

            let _lock = workspace::lock_active(project_directory(directory)?, directory)?;
            let folder = normalize_folder(&folder)?;
            let assignment = json!({"folder":folder});
            replace_file(&folder_document(directory), &format!("{assignment}\n"))?;
            Ok(assignment)
        }
        Command::SetPartSpec { spec } => {
            let document = spec.into_document()?;
            let _lock = workspace::lock_active(project_directory(directory)?, directory)?;
            let name = part_spec_name(directory)?;
            let content =
                serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?;
            replace_file(
                &part_spec::document_path(directory),
                &format!("{content}\n"),
            )?;
            Ok(document.report(&name))
        }
        Command::PartReport => {
            let name = part_spec_name(directory)?;
            part_spec::report(directory, &name)
        }
        Command::ListFasteners => Ok(fastener::list()),
        Command::InspectFastener { size } => fastener::inspect(&size),
        Command::CheckFastenerJoin { join } => {
            fastener::check_join(project_directory(directory)?, join)
        }
        Command::SetPart { part } => {
            let part = Part::new(part)?;
            let document = json!({"version":document_version(&part),"part":part.document()});
            let _lock = workspace::lock_session(project_directory(directory)?, directory)?;
            save_model(directory, &model_path, &document)?;
            Ok(inspect(&part))
        }
        Command::SetSolid { solid } => save_solid(directory, &model_path, solid),
        Command::ImportStep {
            source_path,
            name,
            units,
            rotation_deg,
            translation_mm,
        } => {
            let source = project_directory(directory)?.join(source_path);
            let recipe = step_import::recipe(&source, &name, units, rotation_deg, translation_mm)?;
            save_solid(directory, &model_path, recipe)
        }
        Command::BooleanSolid {
            op,
            other_session,
            id,
            padding_mm,
        } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut recipe = load_solid_recipe(&model_path, "Open a constructed target solid")?;
            let other_path = session_dir(project, &other_session)?.join("part.json");
            let other =
                load_solid_recipe(&other_path, "Boolean operands must be constructed solids")
                    .map_err(|error| format!("Operand '{other_session}': {error}"))?;
            let tool = construction_snapshot(other, padding_mm, Some(&other_session));
            let operation = match op {
                SolidBoolean::Union => "add",
                SolidBoolean::Subtract => "subtract",
                SolidBoolean::Intersect => "intersect",
            };
            let id = id.unwrap_or_else(|| construction::next_boolean_id(&recipe));
            let operation = json!({"op":operation,"tool":tool,"id":id});
            recipe["operations"]
                .as_array_mut()
                .ok_or("Missing solid operations")?
                .push(operation);
            save_locked_solid(directory, &model_path, project, recipe)
        }
        Command::RefreshBooleanOperand { id, other_session } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut recipe = load_solid_recipe(&model_path, "Open a constructed target solid")?;
            let snapshot = construction::boolean_operand(&mut recipe, &id)?;
            let session = other_session
                .or_else(|| snapshot["source_session"].as_str().map(str::to_owned))
                .ok_or("This snapshot has no source session. Supply other_session to adopt it.")?;
            let source = session_dir(project, &session)?.join("part.json");
            if snapshot.get("fishmouth_allowance_mm").is_some()
                && same_model_path(&source, &model_path)
            {
                return Err("Cope target and host must be separate sessions".into());
            }
            let other = load_solid_recipe(&source, "Boolean operands must be constructed solids")
                .map_err(|error| format!("Operand '{session}': {error}"))?;
            snapshot["solid"] = other;
            snapshot["source_session"] = json!(session);
            save_locked_solid(directory, &model_path, project, recipe)
        }
        Command::CopeTube {
            host_session,
            id,
            radial_allowance_mm,
        } => {
            if radial_allowance_mm.is_null() {
                return Err(
                    "Fishmouth radial allowance must be a number or numeric expression".into(),
                );
            }

            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut recipe = load_solid_recipe(&model_path, "Open a constructed tube")?;
            if recipe["base"]["shape"] != "round_tube" {
                return Err("Cope target requires a straight round-tube base".into());
            }

            let host_path = session_dir(project, &host_session)?.join("part.json");
            if same_model_path(&host_path, &model_path) {
                return Err("Cope target and host must be separate sessions".into());
            }

            let host = load_solid_recipe(&host_path, "Cope host requires a constructed solid")
                .map_err(|error| format!("Host '{host_session}': {error}"))?;
            let mut tool = construction_snapshot(host, None, Some(&host_session));
            tool["fishmouth_allowance_mm"] = radial_allowance_mm;
            recipe["operations"]
                .as_array_mut()
                .ok_or("Missing solid operations")?
                .push(json!({"op":"subtract","tool":tool,"id":id}));
            save_locked_solid(directory, &model_path, project, recipe)
        }
        Command::TrimToDatum {
            id,
            host_session,
            datum,
            offset_mm,
            keep_normal_side,
        } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut recipe = load_solid_recipe(&model_path, "Open a constructed trim target")?;
            let host_directory = session_dir(project, &host_session)?;
            if same_model_path(&host_directory.join("part.json"), &model_path) {
                return Err("Face trim target and host must be separate sessions".into());
            }
            part_spec_name(&host_directory)?;
            let spec = part_spec::load_document(&host_directory)?
                .ok_or_else(|| format!("Host '{host_session}' has no part specification"))?;
            let Some(part_spec::MountingDatum::Plane { origin_mm, normal }) =
                spec.mounting_datum(&datum)
            else {
                return Err(format!(
                    "Host '{host_session}' has no plane datum '{datum}'"
                ));
            };

            let sign = if keep_normal_side { 1.0 } else { -1.0 };
            let trim = json!({"op":"planar_trim","id":id,"origin_mm":origin_mm,
                "normal":normal.map(|value| value * sign),"offset_mm":offset_mm * sign,
                "face_reference":{"host_session":host_session,"datum":datum}});
            let operations = recipe["operations"]
                .as_array_mut()
                .ok_or("Missing solid operations")?;
            if let Some(existing) = operations
                .iter_mut()
                .find(|operation| operation["id"] == id)
            {
                if existing["op"] != "planar_trim" || existing["face_reference"].is_null() {
                    return Err(format!(
                        "Operation '{id}' already exists and is not a linked face trim"
                    ));
                }
                *existing = trim;
            } else {
                operations.push(trim);
            }
            save_locked_solid(directory, &model_path, project, recipe)
        }
        Command::MirrorSolid {
            source_session,
            name,
            plane_origin_mm,
            normal,
            thread_hand,
        } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let source_path = session_dir(project, &source_session)?.join("part.json");
            if same_model_path(&source_path, &model_path) {
                return Err("Mirror source and target must be separate sessions".into());
            }
            let solid =
                load_solid_recipe(&source_path, "Mirror source requires a constructed solid")?;
            let recipe = json!({"name":name,"operations":[],"base":{
                "shape":"mirrored_solid","source_session":source_session,"solid":solid,
                "plane_origin_mm":plane_origin_mm,"normal":normal,"thread_hand":thread_hand
            }});
            save_locked_solid(directory, &model_path, project, recipe)
        }
        Command::InspectBooleanOperands { project_wide } => {
            let project = project_directory(directory)?;
            let sessions = if project_wide {
                list_sessions(project)
            } else {
                let session = directory
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_prefix("session-"))
                    .ok_or("Open a saved session")?;
                vec![session.to_owned()]
            };
            inspect_boolean_operands(project, &sessions)
        }
        Command::TubeCutList => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let model = load_model_with_parameters(&model_path, &parameters)?;
            let pieces = match model {
                Model::Assembly(assembly) => assembly.tube_cut_list(project, &parameters)?,
                Model::Solid(solid) => solid.tube_cut_entry()?.into_iter().collect(),
                Model::Part(_) => Vec::new(),
            };
            Ok(json!({"pieces":pieces}))
        }
        Command::CheckWeldFit { fit } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            fit.measure(&assembly, project, &parameters)
        }
        Command::PadSolid { padding_mm } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let recipe = load_solid_recipe(&model_path, "Open a constructed solid to pad it")?;
            let name = recipe["name"].clone();
            let base = construction_snapshot(recipe, Some(padding_mm), None);
            let padded = json!({"name":name,"base":base,"operations":[]});
            save_locked_solid(directory, &model_path, project, padded)
        }
        Command::ListParameters => {
            let parameters = Parameters::load(project_directory(directory)?)?;
            Ok(json!({"parameters":parameter_values(&parameters)}))
        }
        Command::SetParameters { parameters } => {
            set_parameters(project_directory(directory)?, parameters)
        }
        Command::SetNodes { nodes_mm } => {
            let updates = parameters::node_updates(nodes_mm)?;
            let (candidate, validated_sessions) =
                update_parameters(project_directory(directory)?, updates, true)?;
            Ok(json!({"nodes_mm":candidate.nodes(),"validated_sessions":validated_sessions}))
        }
        Command::ListNodes => {
            let parameters = Parameters::load(project_directory(directory)?)?;
            Ok(json!({"nodes_mm":parameters.nodes()}))
        }
        Command::SetDatums { datums } => {
            set_datums(project_directory(directory)?, datums)
        }
        Command::ListDatums => {
            let parameters = Parameters::load(project_directory(directory)?)?;
            Ok(json!({"definitions":parameters.datum_definitions(),"datums":parameters.datums()}))
        }
        Command::SetTubeStock { stock } => {
            if stock.is_empty() {
                return Err("Supply at least one tube stock definition".into());
            }

            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            let current = Parameters::load(project)?;
            let mut updated = current.tube_stock().clone();
            updated.extend(stock);
            let candidate = current
                .with_definitions(current.definitions().clone())?
                .with_tube_stock(updated)?;
            let validated_sessions = save_parameter_candidate(project, &current, &candidate, true)?;
            Ok(json!({"stock":candidate.tube_stock(),"validated_sessions":validated_sessions}))
        }
        Command::ListTubeStock => {
            let parameters = Parameters::load(project_directory(directory)?)?;
            Ok(json!({"stock":parameters.tube_stock()}))
        }
        Command::SetAssembly { assembly } => {
            let assembly = Assembly::new(assembly)?;
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            save_assembly(directory, &model_path, project, assembly)
        }
        Command::SetJoint { joint } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut assembly = load_assembly(&model_path)?;
            assembly.set_joint(joint)?;
            save_assembly(directory, &model_path, project, assembly)
        }
        Command::SetPose { pose } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut assembly = load_assembly(&model_path)?;
            assembly.set_pose(pose)?;
            save_assembly(directory, &model_path, project, assembly)
        }
        Command::SetCheck { id, steps } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut assembly = load_assembly(&model_path)?;
            checks::set(&mut assembly, id, steps)?;
            save_assembly(directory, &model_path, project, assembly)
        }
        Command::RunChecks { id } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            checks::run(&assembly, project, &parameters, id.as_deref())
        }
        Command::AssemblyBom { placements } => {
            let project = project_directory(directory)?;
            let assembly = crate::storage::load_saved_assembly(&model_path)?
                .ok_or("Open an assembly session for a bill of materials")?;
            assembly.input.bill_of_materials(project, &placements)
        }
        Command::MeshSnapshot => {
            crate::mesh_snapshot::snapshot(project_directory(directory)?, session_id(directory)?)
        }
        Command::AnalysisSnapshot => {
            crate::external_analysis::snapshot(project_directory(directory)?, session_id(directory)?)
        }
        Command::RegisterKinematics { id, bundle } => {
            crate::kinematics::register(project_directory(directory)?, session_id(directory)?, &id, bundle)
        }
        Command::ListKinematics => {
            crate::kinematics::list(project_directory(directory)?, session_id(directory)?)
        }
        Command::InspectKinematics { id } => {
            crate::kinematics::inspect(project_directory(directory)?, session_id(directory)?, &id)
        }
        Command::QuerySurroundings { placement, radius_mm, within, pose } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            assembly.surroundings(project, &parameters, &placement, radius_mm, within, &pose)
        }
        Command::CheckAssemblyClearance { pose, scopes } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            match scopes {
                Some(scopes) => {
                    assembly.check_scoped_clearance(project, &parameters, &pose, &scopes)
                }
                None => assembly.check_assembly_clearance(project, &parameters, &pose),
            }
        }
        Command::CheckJointStack { stack } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            stack.measure(&assembly, project, &parameters)
        }
        Command::CheckServiceAccess { access } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            access.check(&assembly, project, &parameters)
        }
        Command::CheckMotion { joint, pose } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            load_assembly(&model_path)?.check_motion(project, &parameters, &joint, &pose)
        }
        Command::PatternHoles { pattern, response } => {
            let operations = pattern.operations()?;
            execute(directory, Command::PatchSolid {
                base: Default::default(), operations, response: response.unwrap_or(Response::Changes)
            })
        }
        Command::PatchSolid { base, operations, response } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let mut recipe = load_solid_recipe(
                &model_path,
                "Patch a constructed solid in its source session",
            )?;
            let mut changes = Vec::new();
            let reporting = response == Response::Changes;
            let old_base = (reporting && !base.is_empty()).then(|| recipe["base"].clone());
            if base
                .get("shape")
                .is_some_and(|shape| *shape != recipe["base"]["shape"])
            {
                recipe["base"] = Value::Object(base);
            } else {
                recipe["base"]
                    .as_object_mut()
                    .ok_or("Missing solid base")?
                    .extend(base);
            }
            if let Some(previous) = old_base && previous != recipe["base"] {
                changes.push(json!({"base":construction::changed_fields(&previous,&recipe["base"])}));
            }
            construction::apply_patches(&mut recipe["operations"], operations, reporting.then_some(&mut changes))?;
            let result = save_locked_solid(directory, &model_path, project, recipe)?;
            Ok(response.report(result, changes))
        }
        Command::PatchAssembly { items, response } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let assembly = load_assembly(&model_path)?;
            let mut input =
                serde_json::to_value(&assembly.input).map_err(|error| error.to_string())?;
            let mut changes = Vec::new();
            let reporting = response == Response::Changes;
            construction::apply_patches(&mut input["items"], items, reporting.then_some(&mut changes))?;
            let input = serde_json::from_value(input)
                .map_err(|error| format!("Invalid assembly patch: {error}"))?;
            let result = save_assembly(directory, &model_path, project, Assembly::new(input)?)?;
            Ok(response.report(result, changes))
        }
        Command::PlaceByDatum { placement } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock_session(project, directory)?;
            let assembly = load_assembly(&model_path)?;
            let (assembly, report) = mounting::place(assembly, project, placement)?;
            save_assembly(directory, &model_path, project, assembly)?;
            Ok(json!({"placement":report}))
        }
        Command::TraceParameter { name } => {
            construction::trace_parameter(project_directory(directory)?, &name)
        }
        Command::Inspect => match load_model_and_recipe(&model_path)? {
            (Model::Part(part), _) => Ok(inspect(&part)),
            (Model::Solid(solid), recipe) => Ok(inspect_solid(&solid, recipe)),
            (Model::Assembly(assembly), _) => Ok(assembly.inspect()),
        },
        Command::ListElements => Ok(query::list(&load_part(&model_path)?)),
        Command::InspectElement { id } => query::inspect(&load_part(&model_path)?, &id),
        Command::MeasureElements { from, to } => {
            query::measure(&load_part(&model_path)?, &from, &to)
        }
        Command::ListFeatures { placement: None } => measurement::list(&load_model(&model_path)?),
        Command::ListFeatures { placement: Some(path) } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            let pose = assembly.pose_with(&BTreeMap::new())?;
            let (model, transform) = assembly.posed_placement(project, &parameters, &path, &pose)?;
            let mut result = measurement::list(&model)?;
            result["source_to_assembly"] = json!(transform);
            Ok(result)
        }
        Command::MeasureFeatures {
            from,
            to,
            placement,
        } => {
            let model = measurement_model(directory, &model_path, placement.as_deref())?;
            measurement::measure(&model, &from, &to)
        }
        Command::ExportStep { output_path } => {
            let path = export_path(directory, output_path, "part.step", &["step", "stp"])?;
            let _lock = workspace::lock(project_directory(directory)?)?;
            let content = match load_model(&model_path)? {
                Model::Part(part) => step::export(&part),
                Model::Solid(solid) => step::export_construction(&solid),
                Model::Assembly(_) => {
                    return Err("Open a source part session to export its STEP file".into());
                }
            };
            replace_file(&path, &content)?;
            Ok(json!({"path":path,"format":"STEP AP214"}))
        }
        Command::ExportDrawing {
            output_path,
            section_feature,
            include_part_spec,
        } => {
            let _lock = workspace::lock(project_directory(directory)?)?;
            let spec_notes = if include_part_spec {
                if section_feature.is_none() {
                    return Err("include_part_spec requires a named section_feature".into());
                }
                let specification = part_spec::load_document(directory)?
                    .ok_or("Save a part specification before including it in a section drawing")?;
                specification.drawing_notes()
            } else {
                Vec::new()
            };
            let content = match (load_model(&model_path)?, section_feature) {
                (Model::Solid(solid), Some(feature)) => {
                    drawing::export_coaxial_section(&solid, &feature, &spec_notes)?
                }
                (_, Some(_)) => {
                    return Err("A coaxial section drawing requires a constructed solid".into());
                }
                (Model::Part(part), None) => drawing::export(&part),
                (Model::Solid(solid), None) => drawing::export_tube(&solid)?,
                (Model::Assembly(_), None) => {
                    return Err("Open a part or straight tube session to export a drawing".into());
                }
            };
            let path = export_path(directory, output_path, "drawing.svg", &["svg"])?;
            replace_file(&path, &content)?;
            Ok(json!({"path":path,"format":"A4 landscape SVG"}))
        }
        Command::ExportAssemblySection {
            placements,
            plane,
            pose,
            explode_axial_mm,
            output_path,
        } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            let path = export_path(directory, output_path, "assembly-section.svg", &["svg"])?;
            let parameters = Parameters::load(project)?;
            let assembly = load_assembly(&model_path)?;
            let bodies = assembly.section_bodies(project, &parameters, placements, &pose)?;
            let (sheet, sections) =
                crate::assembly_section::export(&bodies, &plane, &explode_axial_mm)?;
            replace_file(&path, &sheet)?;
            Ok(json!({"path":path,"format":"SVG","sections":sections}))
        }
        Command::ExportStl { flip, output_path } => {
            let _lock = workspace::lock(project_directory(directory)?)?;
            let Model::Solid(solid) = load_model(&model_path)? else {
                return Err("STL export requires a constructed solid".into());
            };

            let path = export_path(directory, output_path, "part.stl", &["stl"])?;
            let mesh = solid.mesh();
            let content = mesh.stl(&solid.input.name, flip);
            replace_file(&path, &content)?;
            Ok(
                json!({"path":path,"format":"STL","units":"mm","triangle_count":mesh.triangles.len()}),
            )
        }
        Command::ExportRender {
            placements,
            assembly_frame,
            output_path,
        } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            let path = export_path(directory, output_path, "render.png", &["png"])?;
            let parameters = Parameters::load(project)?;
            let model = load_model_with_parameters(&model_path, &parameters)?;
            let meshes = match model {
                Model::Assembly(assembly) => {
                    assembly.render_meshes(project, &parameters, &placements)?
                }
                _ if !placements.is_empty() || assembly_frame => {
                    return Err("Render placements and assembly framing require an assembly".into());
                }
                Model::Part(part) => vec![(preview::geometry(&part)?, true)],
                Model::Solid(solid) => vec![(solid.mesh().preview(), true)],
            };

            let content = thumbnail::render_review(&meshes, assembly_frame)?;
            replace_bytes(&path, &content)?;
            Ok(
                json!({"path":path,"format":"PNG","size_px":thumbnail::REVIEW_SIZE,
                "placements":placements,"assembly_frame":assembly_frame,
                "component_count":meshes.iter().filter(|(_, visible)| *visible).count()}),
            )
        }
        Command::CheckInterference { other_session } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            let Model::Solid(solid) = load_model_with_parameters(&model_path, &parameters)? else {
                return Err("Interference checks start from a constructed solid".into());
            };

            let other = session_dir(project, &other_session)?.join("part.json");
            match load_model_with_parameters(&other, &parameters)? {
                Model::Part(part) => solid.interference_with_part(&part),
                Model::Solid(other) => solid.interference_with_solid(&other),
                Model::Assembly(_) => {
                    Err("Choose a source part session for interference checks".into())
                }
            }
        }
    }
}

fn part_spec_name(directory: &Path) -> Result<String, String> {
    let document = crate::storage::load_asset_document_from(directory)?;
    if document.assembly.is_some() {
        return Err("Part specifications require an individual part or solid session".into());
    }
    Ok(document.name)
}

fn export_path(
    directory: &Path,
    output_path: Option<PathBuf>,
    default_name: &str,
    extensions: &[&str],
) -> Result<PathBuf, String> {
    let Some(output_path) = output_path else {
        return Ok(directory.join(default_name));
    };
    let extension = output_path.extension().and_then(|value| value.to_str());
    if !extension.is_some_and(|value| {
        extensions
            .iter()
            .any(|valid| value.eq_ignore_ascii_case(valid))
    }) {
        return Err(format!(
            "Output file extension must be {}",
            extensions.join(" or ")
        ));
    }
    Ok(project_directory(directory)?.join(output_path))
}

fn measurement_model(
    directory: &Path,
    path: &Path,
    placement: Option<&str>,
) -> Result<Model, String> {
    let Some(placement) = placement else {
        return load_model(path);
    };
    let project = project_directory(directory)?;
    let parameters = Parameters::load(project)?;
    load_assembly(path)?.placement_source(project, &parameters, placement)
}

fn session_id(directory: &Path) -> Result<&str, String> {
    directory
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("session-"))
        .ok_or_else(|| "Expected a session directory".into())
}

fn project_directory(directory: &Path) -> Result<&Path, String> {
    directory
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "Invalid session directory".into())
}

pub(crate) fn parameter_values(parameters: &Parameters) -> Value {
    let entries: Vec<_> = parameters
        .values()
        .iter()
        .map(|(name, value)| {
            json!({"name":name,"value":value,"definition":parameters.definitions()[name]})
        })
        .collect();
    json!(entries)
}

fn set_datums(project: &Path, datums: BTreeMap<String, DatumDefinition>) -> Result<Value, String> {
    if datums.is_empty() {
        return Err("Supply at least one project datum definition".into());
    }

    let _lock = workspace::lock(project)?;
    let current = Parameters::load(project)?;
    let mut definitions = current.datum_definitions().clone();
    definitions.extend(datums);
    let candidate = Parameters::new(Value::Object(current.definitions().clone()))?
        .with_tube_stock(current.tube_stock().clone())?
        .with_datums(definitions)?;
    let validated_sessions = save_parameter_candidate(project, &current, &candidate, true)?;
    Ok(json!({"datums":candidate.datums(),"validated_sessions":validated_sessions}))
}

fn set_parameters(
    project: &Path,
    updates: serde_json::Map<String, Value>,
) -> Result<Value, String> {
    let (candidate, validated_sessions) = update_parameters(project, updates, false)?;
    Ok(json!({"parameters":parameter_values(&candidate),"validated_sessions":validated_sessions}))
}

fn update_parameters(
    project: &Path,
    updates: serde_json::Map<String, Value>,
    changed_only: bool,
) -> Result<(Parameters, Vec<String>), String> {
    if updates.is_empty() {
        return Err("Supply at least one parameter definition".into());
    }

    let _lock = workspace::lock(project)?;
    let current = Parameters::load(project)?;
    let mut definitions = current.definitions().clone();
    definitions.extend(updates);
    let candidate = current.with_definitions(definitions)?;
    let validated_sessions = save_parameter_candidate(project, &current, &candidate, changed_only)?;
    Ok((candidate, validated_sessions))
}

fn save_parameter_candidate(
    project: &Path,
    current: &Parameters,
    candidate: &Parameters,
    changed_only: bool,
) -> Result<Vec<String>, String> {
    let mut validated_sessions = Vec::new();
    for session in list_sessions(project) {
        let path = session_dir(project, &session)?.join("part.json");
        let Some(recipe) = load_parametric_recipe(&path)? else {
            continue;
        };

        let session_error =
            |error| format!("Parameter update would invalidate session '{session}': {error}");
        let resolved = candidate.resolve(&recipe).map_err(session_error)?;
        if changed_only && current.resolve(&recipe).is_ok_and(|old| old == resolved) {
            continue;
        }

        build_solid(resolved).map_err(session_error)?;
        validated_sessions.push(session);
    }

    crate::assembly::validate_parameterized_assemblies(project, candidate)?;
    let mut document = json!({"version":1,"parameters":candidate.definitions()});
    if !candidate.tube_stock().is_empty() {
        document["tube_stock"] = json!(candidate.tube_stock());
    }
    if !candidate.datum_definitions().is_empty() {
        document["datums"] = json!(candidate.datum_definitions());
    }
    let content = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?;
    replace_file(&parameters::document_path(project), &format!("{content}\n"))?;
    Ok(validated_sessions)
}

fn save_solid(directory: &Path, path: &Path, recipe: Value) -> Result<Value, String> {
    let project = project_directory(directory)?;
    let _lock = workspace::lock_session(project, directory)?;
    save_locked_solid(directory, path, project, recipe)
}

fn load_solid_recipe(path: &Path, wrong_model: &str) -> Result<Value, String> {
    let (model, recipe) = load_model_and_recipe(path)?;
    let Model::Solid(solid) = model else {
        return Err(wrong_model.into());
    };

    match recipe {
        Some(recipe) => Ok(recipe),
        None => serde_json::to_value(&solid.input).map_err(|error| error.to_string()),
    }
}

fn same_model_path(first: &Path, second: &Path) -> bool {
    first
        .to_string_lossy()
        .eq_ignore_ascii_case(&second.to_string_lossy())
}

fn construction_snapshot(
    recipe: Value,
    padding_mm: Option<Value>,
    source_session: Option<&str>,
) -> Value {
    let mut source = json!({"shape":"construction","solid":recipe});
    if let Some(session) = source_session {
        source["source_session"] = json!(session);
    }
    match padding_mm {
        Some(padding_mm) => json!({"shape":"padded","source":source,"padding_mm":padding_mm}),
        None => source,
    }
}

fn inspect_boolean_operands(project: &Path, sessions: &[String]) -> Result<Value, String> {
    let mut sources = BTreeMap::new();
    let mut operands = Vec::new();
    for session in sessions {
        let path = session_dir(project, session)?.join("part.json");
        let Some(recipe) = load_saved_solid_recipe(&path)
            .map_err(|error| format!("Session '{session}': {error}"))?
        else {
            continue;
        };

        for (id, snapshot) in construction::embedded_operands(&recipe) {
            let source_session = snapshot["source_session"].as_str();
            let mut reason = None;
            let status = if let Some(source_session) = source_session {
                let source = sources.entry(source_session.to_owned()).or_insert_with(|| {
                    let path = session_dir(project, source_session)?.join("part.json");
                    load_saved_solid_recipe(&path)?
                        .ok_or_else(|| "Source is not a constructed solid".to_owned())
                });
                match source {
                    Ok(recipe) if *recipe == snapshot["solid"] => "current",
                    Ok(_) => "stale",
                    Err(error) => {
                        reason = Some(error.as_str());
                        "source_unavailable"
                    }
                }
            } else {
                "unlinked"
            };
            operands.push(
                json!({"session":session,"operation_id":id,"source_session":source_session,
                "status":status,"reason":reason}),
            );
        }
    }

    Ok(json!({"operands":operands}))
}

fn save_locked_solid(
    directory: &Path,
    path: &Path,
    project: &Path,
    recipe: Value,
) -> Result<Value, String> {
    if parameters::contains_expressions(&recipe) {
        let parameters = Parameters::load(project)?;
        let resolved = parameters.resolve(&recipe)?;
        let solid = build_solid(resolved)?;
        let document = json!({"version":PARAMETRIC_SOLID_VERSION,"solid":recipe});
        save_model(directory, path, &document)?;
        return Ok(inspect_solid(&solid, Some(recipe)));
    }

    let solid = build_solid(recipe)?;
    let document = json!({"version":SOLID_VERSION,"solid":solid.input});
    save_model(directory, path, &document)?;
    Ok(solid.inspect())
}

fn load_assembly(path: &Path) -> Result<Assembly, String> {
    match load_model(path)? {
        Model::Assembly(assembly) => Ok(assembly),
        _ => Err("Open an assembly session".into()),
    }
}

fn save_assembly(
    directory: &Path,
    path: &Path,
    project: &Path,
    assembly: Assembly,
) -> Result<Value, String> {
    // Serialize graph validation and commit so concurrent references cannot form a cycle.
    let _references = workspace::lock_references(project)?;
    assembly.validate_references(project, directory)?;
    let document = json!({"version":ASSEMBLY_VERSION,"assembly":assembly.input});
    save_model(directory, path, &document)?;
    Ok(assembly.inspect())
}

fn build_solid(value: Value) -> Result<SolidModel, String> {
    let input: SolidInput = serde_json::from_value(value)
        .map_err(|error| format!("Invalid solid construction: {error}"))?;
    SolidModel::new(input)
}

fn inspect_solid(solid: &SolidModel, recipe: Option<Value>) -> Value {
    let mut result = solid.inspect();
    if let Some(recipe) = recipe {
        result["recipe"] = recipe;
    }
    result
}

fn save_model(directory: &Path, path: &Path, document: &Value) -> Result<(), String> {
    let mut content = serde_json::to_string_pretty(document).map_err(|error| error.to_string())?;
    content.push('\n');
    fs::create_dir_all(directory).map_err(|error| format!("Create session: {error}"))?;
    replace_file(path, &content)
}

fn inspect(part: &Part) -> Value {
    let size = part.size_mm();
    json!({"part":part.document(),"size_mm":size,"solid_count":part.solid_count()})
}

fn replace_file(path: &Path, content: &str) -> Result<(), String> {
    replace_bytes(path, content.as_bytes())
}

pub(crate) fn replace_bytes(path: &Path, content: &[u8]) -> Result<(), String> {
    let (temporary, mut file) = loop {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_extension(format!("{}-{sequence}.tmp", id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Create staging file: {error}")),
        }
    };

    let result = file.write_all(content).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, path));
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Write {}: {error}", path.display()));
    }

    Ok(())
}
