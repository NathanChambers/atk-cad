use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) struct Recording {
    file: File,
}

impl Recording {
    pub(crate) fn create(project: &Path, session: &str) -> Result<Self, String> {
        let directory = project.join(".cad").join("recordings").join(session);
        fs::create_dir_all(&directory)
            .map_err(|error| format!("Create recording directory: {error}"))?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let path = directory.join(format!("{timestamp}-{}.jsonl", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| format!("Create recording: {error}"))?;
        let header = json!({"type":"start","tool":"atk-cad","version":1,"session":session});
        writeln!(file, "{header}").map_err(|error| format!("Write recording header: {error}"))?;
        eprintln!("Debug recording: {}", path.display());
        Ok(Self { file })
    }

    pub(crate) fn event(&mut self, kind: &str, data: &Value) {
        let event = json!({"type":kind,"data":data});
        if let Err(error) = writeln!(self.file, "{event}") {
            eprintln!("Write debug recording: {error}");
        }
    }
}

pub(crate) fn replay(path: &Path) -> io::Result<()> {
    let file = File::open(path)?;
    let mut lines = BufReader::new(file).lines();
    let header = lines
        .next()
        .transpose()?
        .ok_or_else(|| io::Error::other("Recording is empty"))?;
    let header: Value = serde_json::from_str(&header)?;
    if header["type"] != "start" || header["tool"] != "atk-cad" || header["version"] != 1 {
        return Err(io::Error::other("Unsupported atk-cad debug recording"));
    }

    let mut output = io::stdout().lock();
    writeln!(output, "{header}")?;
    for line in lines {
        let event: Value = serde_json::from_str(&line?)?;
        writeln!(output, "{event}")?;
    }
    Ok(())
}
