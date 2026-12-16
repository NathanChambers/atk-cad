#[path = "../web/explorer.rs"]
mod explorer;
use crate::assembly::{Assembly, PreparedCollision};
use crate::parameters::Parameters;
use crate::{cli, drawing, library, preview, storage, viewer_context};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const USAGE: &str = "atk-cad [--project DIR] [--session ID] [--port PORT] [--headless]";
const MAX_MANAGEMENT_BODY: usize = 4096;
const MOTION_ASSEMBLIES: usize = 2;
const MOTION_RESULTS: usize = 32;

#[derive(Default)]
struct MotionCache {
    assemblies: VecDeque<CachedAssembly>,
}

struct CachedAssembly {
    session: String,
    revision: u64,
    assembly: Assembly,
    collision: PreparedCollision,
    results: VecDeque<CachedMotion>,
}

struct CachedMotion {
    joint: String,
    pose: BTreeMap<String, f64>,
    result: Value,
}

#[derive(Default)]
struct ManagementHeaders {
    origin: Option<String>,
    content_type: Option<String>,
    content_length: Option<String>,
    transfer_encoding: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum ManagementRequest {
    SetFolder { session: String, folder: String },
    TrashWorkspace { session: String },
    RestoreWorkspace { session: String },
}

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut project = PathBuf::from(".");
    let mut session = String::from("default");
    let mut port = 0;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--version" | "-V") => {
                println!("atk-cad {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--project") => {
                project = PathBuf::from(args.next().ok_or("--project requires a directory")?)
            }
            Some("--session") => {
                session = args
                    .next()
                    .and_then(|arg| arg.into_string().ok())
                    .ok_or("--session requires a name")?
            }
            Some("--port") => {
                port = args
                    .next()
                    .and_then(|arg| arg.to_str()?.parse::<u16>().ok())
                    .ok_or("--port requires a port number")?
            }
            Some("--headless") => {}
            _ => return Err(USAGE.into()),
        }
    }

    let project = storage::open_project(&project)?;
    storage::session_dir(&project, &session)?;
    viewer_context::prune_live(&project);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let address = listener.local_addr()?;
    println!("CAD viewer at http://{address}/");
    io::stdout().flush()?;

    let mut thumbnails = library::ThumbnailCache::default();
    let mut views = None;
    let mut motions = MotionCache::default();
    for stream in listener.incoming() {
        let stream = stream?;
        match serve(
            stream,
            &project,
            &session,
            address.port(),
            &mut thumbnails,
            &mut motions,
            &mut views,
        ) {
            Err(error) if !quiet_disconnect(&error) => eprintln!("{error}"),
            _ => {}
        }
    }

    Ok(())
}

fn quiet_disconnect(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
    )
}

fn serve(
    mut stream: TcpStream,
    project: &Path,
    initial: &str,
    port: u16,
    thumbnails: &mut library::ThumbnailCache,
    motions: &mut MotionCache,
    views: &mut Option<(String, u64, String)>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(750)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    const MAX_CONTEXT_BODY: usize = 128 * 1024;
    let mut reader = BufReader::new(&stream).take(8192);
    let mut request = String::new();
    if reader.read_line(&mut request)? == 0 {
        return Ok(());
    }

    let mut words = request.split_whitespace();
    let method = words.next().unwrap_or("");
    let target = words.next().unwrap_or("");
    let context_write = method == "POST" && target == "/api/viewer-context";
    let management = context_write || (method == "POST" && target == "/api/library/manage");
    if management && (words.next() != Some("HTTP/1.1") || words.next().is_some()) {
        return management_error(&mut stream, "400 Bad Request", "Invalid request line");
    }

    let mut host = None;
    let mut management_headers = ManagementHeaders::default();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            return response(
                &mut stream,
                "400 Bad Request",
                "text/plain",
                "Incomplete request",
            );
        }

        if header.trim_end().is_empty() {
            break;
        }

        if let Some((name, value)) = header.split_once(':') {
            if management && !is_header_name(name) {
                return management_error(
                    &mut stream,
                    "400 Bad Request",
                    "Invalid management header",
                );
            }
            if name.eq_ignore_ascii_case("Host") && host.replace(value.trim().to_owned()).is_some()
            {
                return response(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain",
                    "Duplicate host header",
                );
            }
            if management && !management_headers.record(name, value.trim()) {
                return management_error(
                    &mut stream,
                    "400 Bad Request",
                    "Duplicate management header",
                );
            }
        } else if management {
            return management_error(&mut stream, "400 Bad Request", "Invalid management header");
        }
    }

    let valid_host = host.as_deref().is_some_and(|host| {
        let default_host =
            port == 80 && (host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost"));
        host == format!("127.0.0.1:{port}")
            || host.eq_ignore_ascii_case(&format!("localhost:{port}"))
            || default_host
    });
    if !valid_host {
        return response(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            "Use the local viewer address",
        );
    }

    if management {
        let host = host.as_deref().unwrap_or_default();
        if context_write {
            reader.set_limit(MAX_CONTEXT_BODY as u64);
            let result = match management_headers.read_request(host, port, &mut reader, MAX_CONTEXT_BODY) {
                Ok(request) => viewer_context::update(project, request),
                Err((status, message)) => return management_error(&mut stream, status, &message),
            };
            return context_response(&mut stream, result);
        }
        let result =
            management_headers.read_request(host, port, &mut reader, MAX_MANAGEMENT_BODY);
        return match result {
            Ok(request) => manage(&mut stream, project, request),
            Err((status, message)) => management_error(&mut stream, status, &message),
        };
    }

    if method != "GET" || target == "/api/library/manage" {
        return response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            "This viewer route does not accept the requested method",
        );
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let icon = match path {
        "/icons/camera-isometric.svg" => Some(include_str!("../web/icons/camera-isometric.svg")),
        "/icons/camera-perspective.svg" => {
            Some(include_str!("../web/icons/camera-perspective.svg"))
        }
        "/icons/camera-front.svg" => Some(include_str!("../web/icons/camera-front.svg")),
        "/icons/camera-top.svg" => Some(include_str!("../web/icons/camera-top.svg")),
        "/icons/camera-right.svg" => Some(include_str!("../web/icons/camera-right.svg")),
        "/icons/eye-open.svg" => Some(include_str!("../web/icons/eye-open.svg")),
        "/icons/eye-closed.svg" => Some(include_str!("../web/icons/eye-closed.svg")),
        "/icons/assembly-focus.svg" => Some(include_str!("../web/icons/assembly-focus.svg")),
        "/icons/assembly-isolate.svg" => Some(include_str!("../web/icons/assembly-isolate.svg")),
        "/icons/assembly-restore.svg" => Some(include_str!("../web/icons/assembly-restore.svg")),
        "/icons/assembly-ghost.svg" => Some(include_str!("../web/icons/assembly-ghost.svg")),
        "/icons/assembly-section.svg" => Some(include_str!("../web/icons/assembly-section.svg")),
        "/icons/assembly-copy-review.svg" => Some(include_str!("../web/icons/assembly-copy-review.svg")),
        _ => None,
    };
    if let Some(svg) = icon {
        return response(&mut stream, "200 OK", "image/svg+xml", svg);
    }

    match path {
        "/favicon.ico" => stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"),
        "/" => response(
            &mut stream,
            "200 OK",
            "text/html",
            include_str!("../web/index.html"),
        ),
        "/explorer.js" => response(&mut stream, "200 OK", "text/javascript", include_str!("../web/explorer.js")),
        "/api/explorer" => response(&mut stream, "200 OK", "application/json", &explorer::snapshot(project, "cad")),
        "/viewer.css" => response(
            &mut stream,
            "200 OK",
            "text/css",
            include_str!("../web/viewer.css"),
        ),
        "/viewer.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript",
            include_str!("../web/viewer.js"),
        ),
        "/datums.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript",
            include_str!("../web/datums.js"),
        ),
        "/kinematics.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript; charset=utf-8",
            include_str!("../web/kinematics.js"),
        ),
        "/model.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript",
            include_str!("../web/model.js"),
        ),
        "/measure.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript",
            include_str!("../web/measure.js"),
        ),
        "/interact.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript",
            include_str!("../web/interact.js"),
        ),
        "/measurement-geometry.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript",
            include_str!("../web/measurement-geometry.js"),
        ),
        "/project-browser.js" => response(
            &mut stream,
            "200 OK",
            "text/javascript",
            include_str!("../web/project-browser.js"),
        ),
        "/api/library" => {
            let body = library::catalog(project).to_string();
            response(&mut stream, "200 OK", "application/json", &body)
        }
        "/api/viewer-snapshots" => {
            let result = if let Some(id) = query.strip_prefix("id=") {
                viewer_context::get(project, Some(id), true)
            } else {
                viewer_context::list(project, true)
            };
            context_response(&mut stream, result)
        }
        "/api/thumbnail" => {
            let session = query
                .split('&')
                .find_map(|param| param.strip_prefix("session="))
                .unwrap_or(initial);
            thumbnail_response(&mut stream, project, session, thumbnails)
        }
        "/api/sessions" => {
            let sessions = storage::list_sessions(project);
            let body = json!({"sessions":sessions,"initial":initial}).to_string();
            response(&mut stream, "200 OK", "application/json", &body)
        }
        "/api/view" => {
            let mut fields = query.split('&');
            let session = fields
                .next()
                .and_then(|field| field.strip_prefix("session="))
                .unwrap_or(initial);
            let known = fields.next().and_then(|field| field.strip_prefix("known="));
            let stamp = view_stamp(project, session);
            let token = format!("{stamp:016x}");
            if let Some((saved, revision, body)) = views.as_ref()
                && saved == session
                && *revision == stamp
            {
                if known == Some(token.as_str()) {
                    return stream.write_all(
                        b"HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                    );
                }
                return response_bytes_with_headers(
                    &mut stream,
                    "200 OK",
                    "application/json",
                    body.as_bytes(),
                    &format!("X-CAD-View-Revision: {token}\r\n"),
                );
            }
            let (status, body) = view(project, session);
            if status != "200 OK" || view_stamp(project, session) != stamp {
                return response(&mut stream, status, "application/json", &body);
            }
            let cached = views.insert((session.to_owned(), stamp, body));
            response_bytes_with_headers(
                &mut stream,
                status,
                "application/json",
                cached.2.as_bytes(),
                &format!("X-CAD-View-Revision: {token}\r\n"),
            )
        }
        "/api/kinematics" => {
            let (status, body) = match kinematics_view(project, query) {
                Ok(result) => ("200 OK", json!({"ok":true,"result":result})),
                Err(error) => ("400 Bad Request", json!({"ok":false,"error":error})),
            };
            response(&mut stream, status, "application/json", &body.to_string())
        }
        "/api/motion" => match motion_view(project, query, motions) {
            Ok(reply) => {
                let status = if reply["ok"] == true {
                    "200 OK"
                } else {
                    "422 Unprocessable Content"
                };
                response(&mut stream, status, "application/json", &reply.to_string())
            }
            Err(error) => response(
                &mut stream,
                "400 Bad Request",
                "application/json",
                &json!({"ok":false,"error":error}).to_string(),
            ),
        },
        "/api/measure" => match measure_view(project, query) {
            Ok(reply) => {
                let status = if reply["ok"] == true {
                    "200 OK"
                } else {
                    "422 Unprocessable Content"
                };
                response(&mut stream, status, "application/json", &reply.to_string())
            }
            Err(error) => response(
                &mut stream,
                "400 Bad Request",
                "application/json",
                &json!({"ok":false,"error":error}).to_string(),
            ),
        },
        _ => response(
            &mut stream,
            "404 Not Found",
            "text/plain",
            "Unknown viewer route",
        ),
    }
}

fn kinematics_view(project: &Path, query: &str) -> Result<Value, String> {
    let mut fields = BTreeMap::new();
    for parameter in query.split('&') {
        let (name, value) = parameter.split_once('=').ok_or("Expected a kinematics query parameter")?;
        if !matches!(name, "session" | "id") || fields.insert(name, decode_query_value(value)?).is_some() {
            return Err("Expected one session and an optional run ID".into());
        }
    }
    let session = fields.remove("session").ok_or("Choose an assembly session")?;
    match fields.remove("id") {
        Some(id) => crate::kinematics::inspect(project, &session, &id),
        None => crate::kinematics::list(project, &session),
    }
}

fn motion_view(project: &Path, query: &str, cache: &mut MotionCache) -> Result<Value, String> {
    let mut fields = BTreeMap::new();
    for parameter in query.split('&') {
        let (name, value) = parameter
            .split_once('=')
            .ok_or("Expected a motion query parameter")?;
        if !matches!(name, "session" | "joint" | "pose")
            || fields.insert(name, decode_query_value(value)?).is_some()
        {
            return Err("Expected one session, one joint, and an optional pose".into());
        }
    }
    let session = fields
        .remove("session")
        .ok_or("Choose an assembly session")?;
    let joint = fields.remove("joint").ok_or("Choose a joint")?;
    let pose: Option<Value> = fields
        .remove("pose")
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(|error| format!("Invalid pose: {error}"))?;
    storage::session_dir(project, &session)?;
    let pose = pose.map(serde_json::from_value).transpose();
    let result = match pose {
        Ok(pose) => cache.check(project, &session, &joint, &pose.unwrap_or_default()),
        Err(error) => Err(format!("Invalid pose: {error}")),
    };
    Ok(match result {
        Ok((result, revision)) => {
            json!({"ok":true,"result":result,"revision":format!("{revision:016x}")})
        }
        Err(error) => json!({"ok":false,"error":error}),
    })
}

impl MotionCache {
    fn check(
        &mut self,
        project: &Path,
        session: &str,
        joint: &str,
        pose: &BTreeMap<String, f64>,
    ) -> Result<(Value, u64), String> {
        let revision = library::read_revision(project, session);
        if let Some(index) = self
            .assemblies
            .iter()
            .position(|entry| entry.session == session && entry.revision == revision)
        {
            let mut entry = self.assemblies.remove(index).unwrap();
            let result = entry.check(joint, pose);
            self.assemblies.push_back(entry);
            return result.map(|result| (result, revision));
        }

        let path = storage::session_dir(project, session)?.join("part.json");
        let parameters = Parameters::load(project)?;
        let model = storage::load_model_with_parameters(&path, &parameters)?;
        let storage::Model::Assembly(assembly) = model else {
            return Err("Open an assembly session".into());
        };
        assembly.joint(joint)?;
        assembly.pose_with(pose)?;
        let collision = assembly.prepare_collision(project, &parameters)?;
        if library::read_revision(project, session) != revision {
            return Err(
                "Assembly changed during the motion check. Reload the workspace and try again."
                    .into(),
            );
        }

        let mut entry = CachedAssembly {
            session: session.to_owned(),
            revision,
            assembly,
            collision,
            results: VecDeque::new(),
        };
        let result = entry.check(joint, pose);
        self.assemblies.retain(|entry| entry.session != session);
        if self.assemblies.len() == MOTION_ASSEMBLIES {
            self.assemblies.pop_front();
        }
        self.assemblies.push_back(entry);
        result.map(|result| (result, revision))
    }
}

impl CachedAssembly {
    fn check(&mut self, joint: &str, pose: &BTreeMap<String, f64>) -> Result<Value, String> {
        let pose = self.assembly.pose_with(pose)?;
        if let Some(index) = self
            .results
            .iter()
            .position(|entry| entry.joint == joint && entry.pose == pose)
        {
            let entry = self.results.remove(index).unwrap();
            let result = entry.result.clone();
            self.results.push_back(entry);
            return Ok(result);
        }

        let result = self.collision.check_motion(&self.assembly, joint, &pose)?;
        if self.results.len() == MOTION_RESULTS {
            self.results.pop_front();
        }

        self.results.push_back(CachedMotion {
            joint: joint.to_owned(),
            pose,
            result: result.clone(),
        });
        Ok(result)
    }
}

fn decode_query_value(input: &str) -> Result<String, String> {
    let mut decoded = Vec::new();
    let mut bytes = input.as_bytes().iter();
    while let Some(&byte) = bytes.next() {
        let value = match byte {
            b'+' => b' ',
            b'%' => {
                let mut digit = || {
                    bytes
                        .next()
                        .and_then(|&byte| char::from(byte).to_digit(16))
                        .ok_or("Invalid percent-encoded query value")
                };
                ((digit()? << 4) | digit()?) as u8
            }
            byte => byte,
        };
        decoded.push(value);
    }
    String::from_utf8(decoded).map_err(|_| "Expected a UTF-8 query value".into())
}

fn measure_view(project: &Path, query: &str) -> Result<serde_json::Value, String> {
    let mut session = None;
    let mut placement = None;
    let mut from = None;
    let mut to = None;
    for parameter in query.split('&') {
        let (name, value) = parameter
            .split_once('=')
            .ok_or("Expected a measurement query parameter")?;
        let slot = match name {
            "session" => &mut session,
            "placement" => &mut placement,
            "from" => &mut from,
            "to" => &mut to,
            _ => return Err("Unknown measurement query parameter".into()),
        };
        if value.is_empty() || slot.replace(value).is_some() {
            return Err(format!(
                "Expected one nonempty '{name}' measurement parameter"
            ));
        }
    }

    let session = session.ok_or("Choose a source session to measure")?;
    let directory = storage::session_dir(project, session)?;
    let mut request = match (from, to) {
        (None, None) => json!({"command":"list_features"}),
        (Some(from), Some(to)) => json!({"command":"measure_features","from":from,"to":to}),
        _ => return Err("Provide both feature IDs to measure a pair".into()),
    };
    if let Some(placement) = placement {
        request["placement"] = json!(decode_query_value(placement)?);
    }
    Ok(cli::execute_request(&directory, request, None))
}

impl ManagementHeaders {
    fn record(&mut self, name: &str, value: &str) -> bool {
        let slot = if name.eq_ignore_ascii_case("Origin") {
            &mut self.origin
        } else if name.eq_ignore_ascii_case("Content-Type") {
            &mut self.content_type
        } else if name.eq_ignore_ascii_case("Content-Length") {
            &mut self.content_length
        } else if name.eq_ignore_ascii_case("Transfer-Encoding") {
            &mut self.transfer_encoding
        } else {
            return true;
        };
        slot.replace(value.to_owned()).is_none()
    }

    fn read_request<T: serde::de::DeserializeOwned>(
        self,
        host: &str,
        port: u16,
        reader: &mut io::Take<impl Read>,
        max_body: usize,
    ) -> Result<T, (&'static str, String)> {
        let origin_host = if port == 80 {
            host.strip_suffix(":80").unwrap_or(host)
        } else {
            host
        };
        let expected_origin = format!("http://{origin_host}");
        if !self
            .origin
            .as_deref()
            .is_some_and(|origin| origin.eq_ignore_ascii_case(&expected_origin))
        {
            return Err((
                "403 Forbidden",
                "Management requests require the viewer's own origin".into(),
            ));
        }

        if !self
            .content_type
            .as_deref()
            .is_some_and(is_json_content_type)
        {
            return Err((
                "415 Unsupported Media Type",
                "Use application/json for management requests".into(),
            ));
        }

        if self.transfer_encoding.is_some() {
            return Err((
                "400 Bad Request",
                "Management requests require a fixed body length".into(),
            ));
        }

        let length = self
            .content_length
            .ok_or(("411 Length Required", "Missing Content-Length".into()))?;
        if !length.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(("400 Bad Request", "Invalid Content-Length".into()));
        }
        let length = length
            .parse::<usize>()
            .map_err(|_| ("400 Bad Request", "Invalid Content-Length".into()))?;
        if length > max_body || length as u64 > reader.limit() {
            return Err((
                "413 Content Too Large",
                "Management request body is too large".into(),
            ));
        }

        let mut body = vec![0; length];
        reader.read_exact(&mut body).map_err(|_| {
            (
                "400 Bad Request",
                "Incomplete management request body".into(),
            )
        })?;
        serde_json::from_slice(&body).map_err(|error| {
            (
                "400 Bad Request",
                format!("Invalid management request: {error}"),
            )
        })
    }
}

fn is_header_name(name: &str) -> bool {
    const EXTRA_TOKEN_BYTES: &[u8] = b"!#$%&'*+-.^_\x60|~";
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || EXTRA_TOKEN_BYTES.contains(&byte))
}

fn is_json_content_type(value: &str) -> bool {
    let mut parts = value.split(';').map(str::trim);
    if !parts
        .next()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("application/json"))
    {
        return false;
    }

    match parts.next() {
        None => true,
        Some(charset) => parts.next().is_none() && charset.eq_ignore_ascii_case("charset=utf-8"),
    }
}

fn manage(stream: &mut TcpStream, project: &Path, request: ManagementRequest) -> io::Result<()> {
    let (session, request) = match request {
        ManagementRequest::SetFolder { session, folder } => {
            (session, json!({"command":"set_folder","folder":folder}))
        }
        ManagementRequest::TrashWorkspace { session } => {
            (session, json!({"command":"trash_workspace"}))
        }
        ManagementRequest::RestoreWorkspace { session } => {
            (session, json!({"command":"restore_workspace"}))
        }
    };
    let directory = match storage::session_dir(project, &session) {
        Ok(directory) => directory,
        Err(error) => return management_error(stream, "400 Bad Request", &error),
    };

    let result = cli::execute_request(&directory, request, None);
    response(stream, "200 OK", "application/json", &result.to_string())
}

fn management_error(stream: &mut TcpStream, status: &str, message: &str) -> io::Result<()> {
    let body = json!({"ok":false,"error":message});
    response(stream, status, "application/json", &body.to_string())
}

fn context_response(stream: &mut TcpStream, result: Result<Value, String>) -> io::Result<()> {
    match result {
        Ok(result) => response(stream, "200 OK", "application/json", &json!({"ok":true,"result":result}).to_string()),
        Err(error) => management_error(stream, "400 Bad Request", &error),
    }
}

fn thumbnail_response(
    stream: &mut TcpStream,
    project: &Path,
    session: &str,
    thumbnails: &mut library::ThumbnailCache,
) -> io::Result<()> {
    let dir = match storage::session_dir(project, session) {
        Ok(dir) => dir,
        Err(error) => return response(stream, "400 Bad Request", "text/plain", &error),
    };
    if !dir.join("part.json").is_file() {
        return response(
            stream,
            "404 Not Found",
            "text/plain",
            "No saved part in this session",
        );
    }

    match thumbnails.get(project, session) {
        Ok(bytes) => response_bytes(stream, "200 OK", "image/png", &bytes),
        Err(error) => response(stream, "422 Unprocessable Content", "text/plain", &error),
    }
}

pub(crate) fn view_stamp(project: &Path, session: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    library::read_revision(project, session).hash(&mut hasher);
    std::fs::read(crate::parameters::document_path(project))
        .ok()
        .hash(&mut hasher);
    hasher.finish()
}

fn view(project: &Path, session: &str) -> (&'static str, String) {
    let dir = match storage::session_dir(project, session) {
        Ok(dir) => dir,
        Err(error) => return ("400 Bad Request", json!({"error":error}).to_string()),
    };

    let path = dir.join("part.json");
    if !path.is_file() {
        return (
            "404 Not Found",
            json!({"error":"No saved part in this session"}).to_string(),
        );
    }

    let revision = library::read_revision(project, session);
    let result = Parameters::load(project).and_then(|parameters| {
        let model = storage::load_model_with_parameters(&path, &parameters)?;
        let mut view = match model {
        storage::Model::Part(part) => {
            let mesh = preview::geometry(&part)?;
            let drawing = drawing::export(&part);
            json!({"name":part.name(),"size_mm":part.size_mm(),"mesh":mesh,"drawing_svg":drawing})
        }
        storage::Model::Solid(solid) => {
            let mesh = solid.mesh().preview();
            let dimensions = solid.inspect();
            let parameter_geometry = solid.parameter_geometry(&mesh);
            let mut preview = json!({"name":solid.input.name,"size_mm":dimensions["size_mm"],"mesh":mesh,"drawing_svg":null});
            let dependencies = solid.parameter_dependencies();
            if !dependencies.is_empty() {
                preview["parameter_dependencies"] = json!(dependencies);
            }
            if !parameter_geometry.is_empty() {
                preview["parameter_geometry"] = json!(parameter_geometry);
            }
            preview
        }
        storage::Model::Assembly(assembly) => assembly.preview(project, &parameters),
        };
        view["parameters"] = cli::parameter_values(&parameters);
        if !parameters.datums().is_empty() {
            view["datums"] = json!(parameters.datums());
            view["datum_definitions"] = json!(parameters.datum_definitions());
            view["datum_recipe_users"] = json!(datum_recipe_users(project, session, &view)?);
        }
        let mut project_hash = DefaultHasher::new();
        project.hash(&mut project_hash);
        view["project_key"] = json!(format!("{:016x}", project_hash.finish()));
        if library::read_revision(project, session) != revision {
            return Err("Model changed while loading. Reload the workspace and try again.".into());
        }
        view["revision"] = json!(format!("{revision:016x}"));
        Ok(view)
    });

    match result {
        Ok(data) => ("200 OK", data.to_string()),
        Err(error) => (
            "422 Unprocessable Content",
            json!({"error":error}).to_string(),
        ),
    }
}

fn datum_recipe_users(
    project: &Path,
    session: &str,
    view: &Value,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    use std::collections::{BTreeMap, BTreeSet};

    let mut sources = BTreeMap::new();
    let mut users = BTreeMap::<String, Vec<String>>::new();
    let leaves = view["assembly_items"].as_array();
    let placements = leaves.into_iter().flatten().filter_map(|item| {
        Some((item["id"].as_str()?, item["session"].as_str()?))
    });
    let standalone = leaves.is_none().then_some(("", session));
    for (id, source) in placements.chain(standalone) {
        if !sources.contains_key(source) {
            let path = storage::session_dir(project, source)?.join("part.json");
            let mut references = BTreeSet::new();
            if let Ok(Some(recipe)) = storage::load_parametric_recipe(&path) {
                let mut pending = vec![&recipe];
                while let Some(value) = pending.pop() {
                    if let Some(fields) = value.as_object() {
                        if let Some(name) = fields.get("datum_ref").and_then(Value::as_str) {
                            references.insert(name.to_owned());
                        }
                        pending.extend(fields.values());
                    } else if let Some(values) = value.as_array() {
                        pending.extend(values);
                    }
                }
            }
            sources.insert(source, references);
        }
        for name in &sources[source] {
            users.entry(name.clone()).or_default().push(id.to_owned());
        }
    }

    Ok(users)
}

fn response(stream: &mut TcpStream, status: &str, mime: &str, body: &str) -> io::Result<()> {
    response_bytes(
        stream,
        status,
        &format!("{mime}; charset=utf-8"),
        body.as_bytes(),
    )
}

fn response_bytes(stream: &mut TcpStream, status: &str, mime: &str, body: &[u8]) -> io::Result<()> {
    response_bytes_with_headers(stream, status, mime, body, "")
}

fn response_bytes_with_headers(
    stream: &mut TcpStream,
    status: &str,
    mime: &str,
    body: &[u8],
    headers: &str,
) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; img-src 'self' blob:; frame-ancestors 'none'\r\n{headers}Connection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn reuses_motion_for_a_pose_and_invalidates_it_after_a_source_edit() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project =
            std::env::temp_dir().join(format!("atk-cad-motion-{}-{stamp}", std::process::id()));
        let save = |session: &str, document: Value| {
            let directory = storage::session_dir(&project, session).unwrap();
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("part.json"), document.to_string()).unwrap();
        };
        let block = |y| {
            json!({"version":3,"solid":{
                "name":"Block","base":{"shape":"box","min_mm":[0,y,0],"max_mm":[1,y+1,1]},"operations":[]
            }})
        };
        save("moving", block(0));
        save("blocker", block(0));
        save(
            "assembly",
            json!({"version":4,"assembly":{
                "name":"Test","items":[{"id":"moving","session":"moving"},{"id":"blocker","session":"blocker","translation_mm":[5,0,0]}],
                "joints":[{"id":"slide","item":"moving","kind":"prismatic","origin_mm":[0,0,0],"axis":[1,0,0],"limits":[0,10],"step":0.5}]
            }}),
        );

        let request = "session=assembly&joint=slide";
        let mut cache = MotionCache::default();
        let blocked = motion_view(&project, request, &mut cache).unwrap();
        let checked = blocked["result"]["max"].as_f64().unwrap();
        assert!((checked - 4.0).abs() < 0.001);
        assert_eq!(motion_view(&project, request, &mut cache).unwrap(), blocked);
        assert_eq!(cache.assemblies[0].results.len(), 1);
        let (_, body) = view(&project, "assembly");
        let assembly: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(assembly["revision"], blocked["revision"]);

        save("blocker", block(4));
        let clear = motion_view(&project, request, &mut cache).unwrap();
        assert_eq!(clear["result"]["max"], 10.0);
        assert_ne!(clear["revision"], blocked["revision"]);
        assert_eq!(cache.assemblies.len(), 1);
    }

    #[test]
    fn parameter_faces_follow_mesh_indices_and_dimensions_follow_world_placement() {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project = std::env::temp_dir().join(format!(
            "atk-cad-view-parameter-geometry-{}-{timestamp}",
            std::process::id()
        ));
        let cad = project.join(".cad");
        fs::create_dir_all(&cad).unwrap();
        let parameters_path = cad.join("parameters.json");
        let parameters = json!({"version":1,"parameters":{
            "assembly_datum_initial_z_mm":24.6,
            "seat_z_mm":{"param":"assembly_datum_initial_z_mm"},
            "lid_thickness_mm":2.4, "lid_front_y_mm":-6,
            "lip_top_z_mm":{"expr":["+",{"param":"seat_z_mm"},{"param":"lid_thickness_mm"}]},
            "bore_diameter_mm":2.9
        }});
        let lid = json!({"version":5,"solid":{"name":"Raised lid",
            "base":{"shape":"box","min_mm":[-4,{"param":"lid_front_y_mm"},{"param":"seat_z_mm"}],
                "max_mm":[89,62,{"param":"lip_top_z_mm"}],"radius_mm":3},
            "operations":[{"op":"subtract","tool":{"shape":"cylinder","center_mm":[20,20],
                "diameter_mm":{"param":"bore_diameter_mm"},"z_mm":[23,28]}}]
        }});
        let tray = json!({"version":5,"solid":{"name":"Raised tray",
            "base":{"shape":"box","min_mm":[-4,-6,-7.4],
                "max_mm":[89,62,{"param":"seat_z_mm"}],"radius_mm":3},
            "operations":[{"op":"subtract","tool":{"shape":"box","min_mm":[0,0,-5],"max_mm":[85,58,27]}}]
        }});
        let nested = json!({"version":4,"assembly":{"name":"Placed lid","items":[{
            "id":"lid","session":"lid","translation_mm":[5,1,2],"rotation_deg":[0,0,90]
        }]}});
        let assembly = json!({"version":4,"assembly":{"name":"Nested lid","items":[{
            "id":"nested","session":"nested","translation_mm":[0,8,4],"rotation_deg":[90,0,0]
        }]}});
        let mut files = vec![(parameters_path, parameters)];
        for (session, document) in [
            ("lid", lid),
            ("tray", tray),
            ("nested", nested),
            ("assembly", assembly),
        ] {
            let directory = storage::session_dir(&project, session).unwrap();
            fs::create_dir(&directory).unwrap();
            files.push((directory.join("part.json"), document));
        }
        for (path, document) in &files {
            fs::write(path, document.to_string()).unwrap();
        }

        let request = |session| {
            let (status, response) = view(&project, session);
            assert_eq!(status, "200 OK");
            serde_json::from_str::<Value>(&response).unwrap()
        };
        let snapshot = crate::external_analysis::snapshot(&project, "assembly").unwrap();
        assert_eq!(request("assembly")["revision"], snapshot["revision"]);
        assert!(snapshot["revision"].is_string());
        let parameter_geometry = |view: &Value, parameter: &str| {
            view["parameter_geometry"]
                .as_array()
                .unwrap()
                .iter()
                .find(|geometry| geometry["name"] == parameter)
                .cloned()
        };
        let api = request("lid");
        let geometry = parameter_geometry(&api, "lid_thickness_mm").unwrap();
        let faces_on_z = |view: &Value, expected_z: f64| -> Vec<_> {
            let mesh = &view["mesh"];
            mesh["triangles"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .filter_map(|(index, triangle)| {
                    let heights = triangle.as_array().unwrap().iter().map(|vertex| {
                        mesh["vertices"][vertex.as_u64().unwrap() as usize][2]
                            .as_f64()
                            .unwrap()
                    });
                    heights
                        .map(|z| (z - expected_z).abs() < 1e-6)
                        .all(|on_top| on_top)
                        .then_some(index)
                })
                .collect()
        };
        let top = faces_on_z(&api, 27.0);
        assert!(!top.is_empty());
        assert!(top.len() < api["mesh"]["triangles"].as_array().unwrap().len());
        assert_eq!(geometry["triangles"], json!(top));
        let thickness = &geometry["dimensions"][0];
        assert_eq!(thickness["kind"], "thickness");
        assert_eq!(thickness["value_mm"], 2.4);
        assert_eq!(thickness["from_mm"], json!([42.5, -6.0, 24.6]));
        assert_eq!(thickness["to_mm"], json!([42.5, -6.0, 27.0]));

        let seat = parameter_geometry(&api, "seat_z_mm").unwrap();
        assert_eq!(seat["triangles"], json!(faces_on_z(&api, 24.6)));
        assert_eq!(
            seat["dimensions"],
            json!([{"kind":"coordinate","axis":"Z","label":"Z coordinate",
            "value_mm":24.6,"from_mm":[42.5,-6.0,0.0],"to_mm":[42.5,-6.0,24.6]}])
        );

        let lip = parameter_geometry(&api, "lip_top_z_mm").unwrap();
        assert_eq!(lip["triangles"], json!(top));
        assert_eq!(lip["dimensions"][0]["kind"], "coordinate");
        assert_eq!(lip["dimensions"][0]["axis"], "Z");
        assert_eq!(lip["dimensions"][0]["value_mm"], 27.0);

        let front = parameter_geometry(&api, "lid_front_y_mm").unwrap();
        assert_eq!(front["dimensions"][0]["kind"], "coordinate");
        assert_eq!(front["dimensions"][0]["axis"], "Y");
        assert_eq!(front["dimensions"][0]["value_mm"], -6.0);

        let tray = request("tray");
        let tray_seat = parameter_geometry(&tray, "seat_z_mm").unwrap();
        assert_eq!(tray_seat["triangles"], json!(faces_on_z(&tray, 24.6)));
        assert_eq!(tray_seat["dimensions"], seat["dimensions"]);

        let translation = parameter_geometry(&api, "assembly_datum_initial_z_mm").unwrap();
        assert!(translation["triangles"].as_array().unwrap().len() > top.len());
        assert!(translation["dimensions"].as_array().unwrap().is_empty());
        assert!(parameter_geometry(&api, "bore_diameter_mm").is_none());
        assert!(
            api["parameter_dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .any(|name| name == "bore_diameter_mm")
        );

        let placed = request("assembly");
        assert_eq!(placed["assembly_items"][0]["id"], "nested/lid");
        let geometry =
            parameter_geometry(&placed["assembly_items"][0], "lid_thickness_mm").unwrap();
        assert_eq!(geometry["triangles"], json!(top));
        let thickness = &geometry["dimensions"][0];
        assert_eq!(thickness["from_mm"], json!([11.0, -18.6, 47.5]));
        assert_eq!(thickness["to_mm"], json!([11.0, -21.0, 47.5]));
        let placed_seat = parameter_geometry(&placed["assembly_items"][0], "seat_z_mm").unwrap();
        assert_eq!(placed_seat["triangles"], seat["triangles"]);
        let coordinate = &placed_seat["dimensions"][0];
        assert_eq!(coordinate["axis"], "Z");
        assert_eq!(coordinate["value_mm"], 24.6);
        assert_eq!(coordinate["from_mm"], json!([11.0, 6.0, 47.5]));
        assert_eq!(coordinate["to_mm"], json!([11.0, -18.6, 47.5]));

        for (path, document) in &files {
            assert_eq!(fs::read_to_string(path).unwrap(), document.to_string());
            fs::remove_file(path).unwrap();
        }
        for session in ["lid", "tray", "nested", "assembly"] {
            fs::remove_dir(storage::session_dir(&project, session).unwrap()).unwrap();
        }
        fs::remove_dir(cad).unwrap();
        fs::remove_dir(project).unwrap();
    }

    #[test]
    fn view_reports_dependencies_from_the_evaluated_recipe_without_writing() {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project = std::env::temp_dir().join(format!(
            "atk-cad-view-parameters-{}-{timestamp}",
            std::process::id()
        ));
        let cad = project.join(".cad");
        fs::create_dir_all(&cad).unwrap();
        let parameters_path = cad.join("parameters.json");

        let mut documents = vec![(
            parameters_path,
            json!({"version":1,"parameters":{
                "stock_mm":16,
                "half_stock_mm":{"expr":["/",{"param":"stock_mm"},2]},
                "width_mm":{"param":"half_stock_mm"},
                "unused_mm":7
            }}),
        )];
        let numeric = json!({"name":"Plain","base":{"shape":"box","min_mm":[0,0,0],"max_mm":[3,2,1]},"operations":[]});
        let mut recipe = numeric.clone();
        recipe["name"] = json!("Depends on shared parameters");
        recipe["base"]["max_mm"][0] = json!({"expr":["+",{"param":"width_mm"},0]});

        for (session, document) in [
            ("dependent", json!({"version":5,"solid":recipe})),
            ("plain", json!({"version":3,"solid":numeric})),
            (
                "nested",
                json!({"version":4,"assembly":{"name":"Nested","items":[{"id":"dependent-leaf","session":"dependent"}]}}),
            ),
            (
                "assembly",
                json!({"version":4,"assembly":{"name":"Assembly","items":[
                    {"id":"parent","session":"nested"},{"id":"plain-leaf","session":"plain"}
                ]}}),
            ),
        ] {
            let directory = storage::session_dir(&project, session).unwrap();
            fs::create_dir(&directory).unwrap();
            documents.push((directory.join("part.json"), document));
        }
        for (path, document) in &documents {
            fs::write(path, document.to_string()).unwrap();
        }

        let request = |session| {
            let (status, response) = view(&project, session);
            assert_eq!(status, "200 OK");
            serde_json::from_str::<Value>(&response).unwrap()
        };
        let expected = json!(["half_stock_mm", "stock_mm", "width_mm"]);
        let dependent = request("dependent");
        assert_eq!(dependent["size_mm"][0], 8.0);
        assert_eq!(dependent["parameter_dependencies"], expected);
        assert!(request("plain").get("parameter_dependencies").is_none());

        let assembly = request("assembly");
        let leaves = assembly["assembly_items"].as_array().unwrap();
        assert_eq!(leaves[0]["id"], "parent/dependent-leaf");
        assert_eq!(leaves[0]["parameter_dependencies"], expected);
        assert_eq!(leaves[1]["id"], "plain-leaf");
        assert!(leaves[1].get("parameter_dependencies").is_none());
        assert_eq!(
            assembly["assembly_tree"][0]["children"][0]["parameter_dependencies"],
            expected
        );

        for (path, document) in &documents {
            assert_eq!(fs::read_to_string(path).unwrap(), document.to_string());
            fs::remove_file(path).unwrap();
        }
        for session in ["dependent", "plain", "nested", "assembly"] {
            fs::remove_dir(storage::session_dir(&project, session).unwrap()).unwrap();
        }
        fs::remove_dir(cad).unwrap();
        fs::remove_dir(project).unwrap();
    }
}
