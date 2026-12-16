use serde_json::{json, Value};
use std::path::Path;

pub fn interfaces() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(2);
    let session = args.next().ok_or("expected --interfaces SESSION")?;
    if args.next().is_some()
        || session.is_empty()
        || session == "."
        || session == ".."
        || session.contains(['/', '\\', ':'])
    {
        return Err("expected a single session name".into());
    }
    let root = std::env::current_dir()?.canonicalize()?;
    let path = root
        .join(format!(".cad/session-{session}/part.json"))
        .canonicalize()?;
    if !path.starts_with(&root) {
        return Err("session outside project".into());
    }
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let mut entries = Vec::new();
    fn rows(value: &serde_json::Value) -> impl Iterator<Item = &serde_json::Value> {
        value.as_array().into_iter().flatten()
    }
    for item in rows(&data["assembly"]["items"]) {
        let child = item["session"].as_str().ok_or("missing child session")?;
        entries.push(json!({"kind":"instance","id":item["id"],"target":format!("atk://cad/cad-{child}"),"placement":item}));
    }
    for op in rows(&data["solid"]["operations"]) {
        if op["id"].is_string() {
            entries.push(json!({"kind":"feature","id":op["id"],"operation":op["op"],"shape":op["tool"]["shape"]}));
        }
    }
    println!(
        "{}",
        json!({"schema":1,"resource":format!("atk://cad/cad-{session}"),"entries":entries})
    );
    Ok(())
}

pub fn discover() -> Result<(), Box<dyn std::error::Error>> {
    let mut assets = Vec::new();
    let root = std::env::current_dir()?.canonicalize()?;
    let dir = Path::new(".cad");
    if dir.is_dir() && !dir.is_symlink() && dir.canonicalize()?.starts_with(&root) {
        if dir.join("parameters.json").is_file() {
            assets.push(json!({"id":"cad-project-parameters","path":".cad/parameters.json","kind":"parameters"}));
        }
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(session) = name.strip_prefix("session-") else {
                continue;
            };
            if session.is_empty() || entry.path().is_symlink() {
                continue;
            }
            let path = entry.path().join("part.json");
            if !path.is_file() || path.is_symlink() || !path.canonicalize()?.starts_with(&root) {
                continue;
            }
            let mut uses = std::collections::BTreeSet::<String>::new();
            let data: Value =
                serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(&path)?))?;
            for item in data["assembly"]["items"].as_array().into_iter().flatten() {
                if let Some(child) = item["session"].as_str() {
                    uses.insert(format!("atk://cad/cad-{child}"));
                }
            }
            if dir.join("parameters.json").is_file() {
                uses.insert("atk://cad/cad-project-parameters".into());
            }
            assets.push(json!({"id":format!("cad-{session}"),"path":path.to_string_lossy().replace('\\',"/"),"session":session,"kind":"session","uses":uses}));
        }
    }
    assets.sort_by_key(|a| a["id"].as_str().unwrap_or_default().to_owned());
    println!("{}", json!({"schema":1,"tool":"cad","assets":assets}));
    Ok(())
}
