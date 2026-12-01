use crate::assembly::{Assembly, AssemblyInput, JointInput};
use crate::checks::{self, Step};
use crate::construction::{self, Patch};
use crate::model::{Part, PartInput};
use crate::parameters::{self, Parameters};
use crate::solid::{SolidInput, SolidModel};
use crate::storage::{
    ASSEMBLY_VERSION, Model, PARAMETRIC_SOLID_VERSION, SOLID_VERSION, document_version,
    folder_document, list_sessions, load_model, load_model_and_recipe, load_model_with_parameters,
    load_parametric_recipe, load_part, normalize_folder, open_project, session_dir,
};
use crate::{drawing, fastener, library, mcp, measurement, query, recording, step, workspace};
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
    BooleanSolid {
        op: SolidBoolean,
        other_session: String,
        id: Option<String>,
        padding_mm: Option<Value>,
    },
    RefreshBooleanOperand {
        id: String,
        other_session: Option<String>,
    },
    PadSolid {
        padding_mm: Value,
    },
    SetParameters {
        parameters: serde_json::Map<String, Value>,
    },
    ListParameters,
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
    AnalysisSnapshot,
    CheckAssemblyClearance {
        #[serde(default)]
        pose: BTreeMap<String, f64>,
        scopes: Option<crate::assembly::ClearanceScopes>,
    },
    CheckMotion {
        joint: String,
        #[serde(default)]
        pose: BTreeMap<String, f64>,
    },
    PatchSolid {
        #[serde(default)]
        base: serde_json::Map<String, Value>,
        #[serde(default)]
        operations: Vec<Patch>,
    },
    PatchAssembly {
        items: Vec<Patch>,
    },
    TraceParameter {
        name: String,
    },
    Inspect,
    ListSessions,
    ListFolders,
    SetFolder {
        folder: String,
    },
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
    ExportDrawing {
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
            Some("--mcp") if source.is_none() => source = Some(("mcp", OsString::new())),
            _ => return Err(USAGE.into()),
        }
    }

    let project = open_project(&project)?;
    let directory = session_dir(&project, &session)?;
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
    let reply = execute_request(&directory, request, recorder.as_mut());
    println!("{reply}");
    Ok(if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn add_output_path(request: &mut Value, output: OsString) -> Result<(), String> {
    if !matches!(
        request["command"].as_str(),
        Some("export_step" | "export_stl" | "export_drawing")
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
        Command::Help { topic: None } => Ok(json!({"commands":mcp::catalog()})),
        Command::Help { topic: Some(topic) } => mcp::command_schema(&topic),
        Command::ListSessions => {
            Ok(json!({"sessions":list_sessions(project_directory(directory)?)}))
        }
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
        Command::ListFasteners => Ok(fastener::list()),
        Command::InspectFastener { size } => fastener::inspect(&size),
        Command::CheckFastenerJoin { join } => {
            fastener::check_join(project_directory(directory)?, join)
        }
        Command::SetPart { part } => {
            let part = Part::new(part)?;
            let document = json!({"version":document_version(&part),"part":part.document()});
            let _lock = workspace::lock(project_directory(directory)?)?;
            save_model(directory, &model_path, &document)?;
            Ok(inspect(&part))
        }
        Command::SetSolid { solid } => save_solid(directory, &model_path, solid),
        Command::BooleanSolid {
            op,
            other_session,
            id,
            padding_mm,
        } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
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
            let _lock = workspace::lock(project)?;
            let mut recipe = load_solid_recipe(&model_path, "Open a constructed target solid")?;
            let snapshot = construction::boolean_operand(&mut recipe, &id)?;
            let session = other_session
                .or_else(|| snapshot["source_session"].as_str().map(str::to_owned))
                .ok_or("This snapshot has no source session. Supply other_session to adopt it.")?;
            let source = session_dir(project, &session)?.join("part.json");
            let other = load_solid_recipe(&source, "Boolean operands must be constructed solids")
                .map_err(|error| format!("Operand '{session}': {error}"))?;
            snapshot["solid"] = other;
            snapshot["source_session"] = json!(session);
            save_locked_solid(directory, &model_path, project, recipe)
        }
        Command::PadSolid { padding_mm } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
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
        Command::SetAssembly { assembly } => {
            let assembly = Assembly::new(assembly)?;
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            save_assembly(directory, &model_path, project, assembly)
        }
        Command::SetJoint { joint } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            let mut assembly = load_assembly(&model_path)?;
            assembly.set_joint(joint)?;
            save_assembly(directory, &model_path, project, assembly)
        }
        Command::SetPose { pose } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            let mut assembly = load_assembly(&model_path)?;
            assembly.set_pose(pose)?;
            save_assembly(directory, &model_path, project, assembly)
        }
        Command::SetCheck { id, steps } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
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
        Command::AnalysisSnapshot => {
            let project = project_directory(directory)?;
            let session = directory
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("session-"))
                .ok_or("Expected a session directory")?;
            crate::external_analysis::snapshot(project, session)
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
        Command::CheckMotion { joint, pose } => {
            let project = project_directory(directory)?;
            let parameters = Parameters::load(project)?;
            load_assembly(&model_path)?.check_motion(project, &parameters, &joint, &pose)
        }
        Command::PatchSolid { base, operations } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            let mut recipe = load_solid_recipe(
                &model_path,
                "Patch a constructed solid in its source session",
            )?;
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
            construction::apply_patches(&mut recipe["operations"], operations)?;
            save_locked_solid(directory, &model_path, project, recipe)
        }
        Command::PatchAssembly { items } => {
            let project = project_directory(directory)?;
            let _lock = workspace::lock(project)?;
            let assembly = load_assembly(&model_path)?;
            let mut input =
                serde_json::to_value(&assembly.input).map_err(|error| error.to_string())?;
            construction::apply_patches(&mut input["items"], items)?;
            let input = serde_json::from_value(input)
                .map_err(|error| format!("Invalid assembly patch: {error}"))?;
            save_assembly(directory, &model_path, project, Assembly::new(input)?)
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
        Command::ListFeatures { placement } => measurement::list(&measurement_model(
            directory,
            &model_path,
            placement.as_deref(),
        )?),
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
        Command::ExportDrawing { output_path } => {
            let _lock = workspace::lock(project_directory(directory)?)?;
            let Model::Part(part) = load_model(&model_path)? else {
                return Err("Engineering drawings require a profile-based part".into());
            };
            let path = export_path(directory, output_path, "drawing.svg", &["svg"])?;
            let content = drawing::export(&part);
            replace_file(&path, &content)?;
            Ok(json!({"path":path,"format":"A4 landscape SVG"}))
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

fn set_parameters(
    project: &Path,
    updates: serde_json::Map<String, Value>,
) -> Result<Value, String> {
    if updates.is_empty() {
        return Err("Supply at least one parameter definition".into());
    }

    let _lock = workspace::lock(project)?;
    let current = Parameters::load(project)?;
    let mut definitions = current.definitions().clone();
    definitions.extend(updates);
    let candidate = Parameters::new(Value::Object(definitions))?;

    let mut validated_sessions = Vec::new();
    for session in list_sessions(project) {
        let path = session_dir(project, &session)?.join("part.json");
        let Some(recipe) = load_parametric_recipe(&path)? else {
            continue;
        };

        candidate
            .resolve(&recipe)
            .and_then(build_solid)
            .map_err(|error| {
                format!("Parameter update would invalidate session '{session}': {error}")
            })?;
        validated_sessions.push(session);
    }

    crate::assembly::validate_parameterized_assemblies(project, &candidate)?;
    let document = json!({"version":1,"parameters":candidate.definitions()});
    let content = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?;
    replace_file(&parameters::document_path(project), &format!("{content}\n"))?;
    Ok(json!({"parameters":parameter_values(&candidate),"validated_sessions":validated_sessions}))
}

fn save_solid(directory: &Path, path: &Path, recipe: Value) -> Result<Value, String> {
    let project = project_directory(directory)?;
    let _lock = workspace::lock(project)?;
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

    let result = file
        .write_all(content.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, path));
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Write {}: {error}", path.display()));
    }

    Ok(())
}
