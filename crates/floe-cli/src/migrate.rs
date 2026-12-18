use std::io::Write;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use floe_core::build::{CompiledFile, PackageCompiler};

/// Conversion and Floe validation are independent of API comparison and publication.
pub(crate) fn candidate(path: &Path) -> Result<CompiledFile> {
    let path = path
        .canonicalize()
        .context("cannot open migration source")?;
    if path.extension().and_then(|s| s.to_str()) != Some("ts")
        || path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().ends_with(".d.ts"))
    {
        bail!("migrate requires a TypeScript implementation (.ts) file");
    }
    let output = Command::new("node")
        .args(["-e", include_str!("migrate.cjs")])
        .arg(&path)
        .output()
        .context("migration requires Node.js and consumer-installed TypeScript")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    let source = String::from_utf8(output.stdout).context("invalid converter output")?;
    // A source-only compilation cannot resolve sibling Floe modules or write caches.
    let proposed = path.with_extension("fl");
    let compiler = PackageCompiler::new(
        path.parent()
            .context("migration source has no parent")?
            .to_path_buf(),
    );
    super::compile_checked(&compiler, &proposed, source)
}

/// Compare declarations using a virtual replacement, never a sibling filesystem write.
fn compare(path: &Path, candidate: &CompiledFile) -> Result<()> {
    let path = path.canonicalize()?;
    let root = floe_core::find_project_dir(&path);
    let relative = path.strip_prefix(&root)?.to_string_lossy();
    let baseline = crate::api::invoke(&serde_json::json!({
        "action": "snapshot", "root": root, "entries": {".": relative}
    }))?;
    let overlays = std::collections::BTreeMap::from([(path.to_string_lossy(), &candidate.code)]);
    let replacement = crate::api::invoke(&serde_json::json!({
        "action": "snapshot", "root": root, "entries": {".": relative},
        "overlays": overlays
    }))?;
    let result = crate::api::invoke(&serde_json::json!({
        "action": "check", "root": root, "baseline": baseline, "candidate": replacement
    }))?;
    if result["compatible"] != true {
        bail!(
            "migration changes the public API:\n{}",
            serde_json::to_string_pretty(&result["changes"])?
        );
    }
    Ok(())
}

pub(crate) fn run(path: &Path, dry_run: bool) -> Result<()> {
    let destination = path.with_extension("fl");
    if destination.symlink_metadata().is_ok() {
        bail!("refusing to replace existing {}", destination.display());
    }
    let candidate = candidate(path)?;
    compare(path, &candidate)?;
    if dry_run {
        print!("{}", candidate.source);
    } else {
        publish(&destination, candidate.source.as_bytes())?;
        println!(
            "Created {} (original TypeScript retained)",
            destination.display()
        );
    }
    Ok(())
}

fn publish(destination: &Path, source: &[u8]) -> Result<()> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("cannot prepare {}", destination.display()))?;
    file.write_all(source)
        .with_context(|| format!("cannot write candidate for {}", destination.display()))?;
    file.persist_noclobber(destination)
        .with_context(|| format!("refusing to replace {}", destination.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_keeps_existing_destination_and_cleans_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("candidate.fl");
        publish(&destination, b"complete candidate").unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"complete candidate");
        assert!(publish(&destination, b"replacement").is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), b"complete candidate");
        let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(entries.len(), 1);
    }

    fn fixture(name: &str, text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::Builder::new()
            .prefix(name)
            .tempdir_in(env!("CARGO_MANIFEST_DIR"))
            .unwrap();
        let path = dir.path().join("input.ts");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn converts_and_checks_functions_without_creating_a_sibling() {
        let text = "export interface User { name: string; }\n\
            export function greet(user: User, formal: boolean): string {\n\
              const prefix = \"Hello \";\n\
              if (formal) { return prefix + user.name; } else { return user.name; }\n\
            }\n\
            export const numbers: number[] = [1, 2, 3];";
        let (dir, path) = fixture("supported", text);
        let proposal = candidate(&path).unwrap();
        assert!(proposal.code.contains("greet"));
        assert!(!path.with_extension("fl").exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        drop(dir);
    }

    #[test]
    fn converts_async_objects_and_discriminated_union_types() {
        let text = "export type State = { kind: 'ready'; value: string } | { kind: 'waiting' };\n\
            export interface Item { name: string; }\n\
            export const item: Item = { name: 'sample' };\n\
            export async function echo(value: string): Promise<string> { return value; }\n\
            export function absent(): string | undefined { return undefined; }";
        let (dir, path) = fixture("shapes", text);
        let proposal = candidate(&path).unwrap();
        assert!(proposal.code.contains("echo"));
        assert!(!path.with_extension("fl").exists());
        drop(dir);
    }

    #[test]
    fn refuses_distinct_absence_and_object_identity_with_source_ranges() {
        for (name, text) in [
            ("absence", "export type Maybe = string | null | undefined;"),
            (
                "identity",
                "export function same(a: number[], b: number[]): boolean { return a === b; }",
            ),
            (
                "mutation",
                "export function increment(n: number): number { n++; return n; }",
            ),
        ] {
            let (dir, path) = fixture(name, text);
            let error = match candidate(&path) {
                Ok(_) => panic!("lossy migration accepted"),
                Err(error) => error.to_string(),
            };
            assert!(error.contains("input.ts:1:"), "{error}");
            assert!(!path.with_extension("fl").exists());
            drop(dir);
        }
    }

    #[test]
    fn refuses_existing_sibling_without_touching_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let ts = dir.path().join("input.ts");
        let fl = dir.path().join("input.fl");
        std::fs::write(&ts, "export const value = 1;").unwrap();
        std::fs::write(&fl, "keep me").unwrap();
        assert!(
            run(&ts, false)
                .unwrap_err()
                .to_string()
                .contains("refusing to replace")
        );
        assert_eq!(std::fs::read_to_string(&fl).unwrap(), "keep me");
        assert_eq!(
            std::fs::read_to_string(&ts).unwrap(),
            "export const value = 1;"
        );
    }
}
