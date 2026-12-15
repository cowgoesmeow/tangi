mod benchmark;
mod session;
mod types;
mod virtual_files;

use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use session::{Client, Mode};
use std::path::Path;

fn exercise(mode: Mode, root: &Path) -> Result<Value> {
    let local = root.join("local");
    let mut client = Client::new(mode, &local)?;
    let e1 = types::run(&mut client, &local)?;
    client.close()?;
    let workspace = root.join("workspace");
    let mut client = Client::new(mode, &workspace)?;
    let e2 = virtual_files::run(&mut client, &workspace)?;
    client.close()?;
    Ok(json!({"E1": e1, "E2": e2}))
}

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let result = match std::env::args().nth(1).as_deref() {
        Some("native") => exercise(Mode::Native, &root)?,
        Some("process") => exercise(Mode::Process, &root)?,
        Some("reference") => exercise(Mode::Reference, &root)?,
        Some("bench-native") => benchmark::run(Mode::Native, &root)?,
        Some("bench-process") => benchmark::run(Mode::Process, &root)?,
        None => {
            let native = exercise(Mode::Native, &root)?;
            let process = exercise(Mode::Process, &root)?;
            ensure!(
                native == process,
                "transport mismatch: {native} vs {process}"
            );
            let reference = exercise(Mode::Reference, &root)?;
            ensure!(
                native == reference,
                "reference mismatch: {native} vs {reference}"
            );
            json!({"native":native,"process_matches":true,"reference_matches":true})
        }
        _ => bail!("expected native, process, reference, bench-native or bench-process"),
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
