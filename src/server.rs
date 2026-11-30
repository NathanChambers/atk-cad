use crate::{cli, drawing, library, preview, storage};
use serde::Deserialize;
use serde_json::json;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const USAGE: &str = "atk-cad [--project DIR] [--session ID] [--port PORT] [--headless]";
const MAX_MANAGEMENT_BODY: usize = 4096;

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
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let address = listener.local_addr()?;
    println!("CAD viewer at http://{address}/");
    io::stdout().flush()?;

    let mut thumbnails = library::ThumbnailCache::default();
    for stream in listener.incoming() {
        let stream = stream?;
        match serve(stream, &project, &session, address.port(), &mut thumbnails) {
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
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(750)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(&stream).take(8192);
    let mut request = String::new();
    if reader.read_line(&mut request)? == 0 {
        return Ok(());
    }

    let mut words = request.split_whitespace();
    let method = words.next().unwrap_or("");
    let target = words.next().unwrap_or("");
    let management = method == "POST" && target == "/api/library/manage";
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
        let result =
            management_headers.read_request(host.as_deref().unwrap_or_default(), port, &mut reader);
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
            let session = query.strip_prefix("session=").unwrap_or(initial);
            let (status, body) = view(project, session);
            response(&mut stream, status, "application/json", &body)
        }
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

fn measure_view(project: &Path, query: &str) -> Result<serde_json::Value, String> {
    let mut session = None;
    let mut from = None;
    let mut to = None;
    for parameter in query.split('&') {
        let (name, value) = parameter
            .split_once('=')
            .ok_or("Expected a measurement query parameter")?;
        let slot = match name {
            "session" => &mut session,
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
    let request = match (from, to) {
        (None, None) => json!({"command":"list_features"}),
        (Some(from), Some(to)) => json!({"command":"measure_features","from":from,"to":to}),
        _ => return Err("Provide both feature IDs to measure a pair".into()),
    };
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

    fn read_request(
        self,
        host: &str,
        port: u16,
        reader: &mut io::Take<impl Read>,
    ) -> Result<ManagementRequest, (&'static str, String)> {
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
        if length > MAX_MANAGEMENT_BODY || length as u64 > reader.limit() {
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

    let result = storage::load_model(&path).and_then(|model| match model {
        storage::Model::Part(part) => {
            let mesh = preview::geometry(&part)?;
            let drawing = drawing::export(&part);
            Ok(json!({"name":part.name(),"size_mm":part.size_mm(),"mesh":mesh,"drawing_svg":drawing}))
        }
        storage::Model::Solid(solid) => {
            let mesh = solid.mesh().preview();
            let dimensions = solid.inspect();
            Ok(json!({"name":solid.input.name,"size_mm":dimensions["size_mm"],"mesh":mesh,"drawing_svg":null}))
        }
        storage::Model::Assembly(assembly) => Ok(assembly.preview(project)),
    });

    match result {
        Ok(data) => ("200 OK", data.to_string()),
        Err(error) => (
            "422 Unprocessable Content",
            json!({"error":error}).to_string(),
        ),
    }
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
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; img-src 'self' blob:; frame-ancestors 'none'\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}
