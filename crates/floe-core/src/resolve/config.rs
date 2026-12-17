use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use tsrs_core::{CompilerOptions, arena::Region, tspath};
use tsrs_tsoptions::tsconfigparsing::{self, ParseConfigHost};
use tsrs_vfs::{Entries, FS, FileInfo};

use super::{ParsedTsconfig, dependency_path, find_tsconfig_from};

// Config parsing must not enumerate the project's source tree. Root file names
// are irrelevant to resolution; all targeted config/package probes still use disk.
struct ConfigHost {
    cwd: String,
    inputs: Mutex<Vec<PathBuf>>,
}

impl ConfigHost {
    fn record(&self, path: &str) {
        self.inputs
            .lock()
            .expect("config input collection poisoned")
            .push(dependency_path(Path::new(path)));
    }
}

impl ParseConfigHost for ConfigHost {
    fn fs(&self) -> &dyn FS {
        self
    }
    fn get_current_directory(&self) -> &str {
        &self.cwd
    }
    fn is_content_mapper_package_allowed(&self, _: &str) -> bool {
        false
    }
}

impl FS for ConfigHost {
    fn use_case_sensitive_file_names(&self) -> bool {
        tsrs_vfs::osvfs::fs().use_case_sensitive_file_names()
    }
    fn file_exists(&self, path: &str) -> bool {
        self.record(path);
        tsrs_vfs::osvfs::fs().file_exists(path)
    }
    fn read_file(&self, path: &str) -> Option<String> {
        self.record(path);
        tsrs_vfs::osvfs::fs().read_file(path)
    }
    fn directory_exists(&self, path: &str) -> bool {
        self.record(path);
        tsrs_vfs::osvfs::fs().directory_exists(path)
    }
    fn get_accessible_entries(&self, _: &str) -> Entries {
        Entries::default()
    }
    fn realpath(&self, path: &str) -> String {
        tsrs_vfs::osvfs::fs().realpath(path)
    }
    fn stat(&self, path: &str) -> Option<FileInfo> {
        self.record(path);
        tsrs_vfs::osvfs::fs().stat(path)
    }
    fn write_file(&self, _: &str, _: &str) -> Result<(), String> {
        Err("read-only config host".into())
    }
    fn append_file(&self, _: &str, _: &str) -> Result<(), String> {
        Err("read-only config host".into())
    }
    fn remove(&self, _: &str) -> Result<(), String> {
        Err("read-only config host".into())
    }
    fn chtimes(&self, _: &str, _: SystemTime, _: SystemTime) -> Result<(), String> {
        Err("read-only config host".into())
    }
}

fn with_config<T>(
    dir: &Path,
    f: impl FnOnce(Option<(&Path, &CompilerOptions)>, Vec<PathBuf>) -> T,
) -> T {
    let region = Region::new(64 * 1024);
    let _scope = region.enter();
    let Some(path) = find_tsconfig_from(dir).map(|p| dependency_path(&p)) else {
        return f(None, Vec::new());
    };
    let host = ConfigHost {
        cwd: path.parent().unwrap_or(dir).to_string_lossy().into_owned(),
        inputs: Mutex::new(Vec::new()),
    };
    let name = path.to_string_lossy();
    let Some(text) = host.read_file(&name) else {
        return f(
            None,
            host.inputs
                .into_inner()
                .expect("config input collection poisoned"),
        );
    };
    let source = tsconfigparsing::new_tsconfig_source_file_from_file_path(
        &name,
        tspath::to_path(&name, &host.cwd, host.use_case_sensitive_file_names()),
        &text,
    );
    let parsed = tsconfigparsing::parse_json_source_file_config_file_content(
        source,
        &host,
        &host.cwd,
        None,
        None,
        &name,
        &[],
        None,
    );
    // No-input diagnostics are expected: this host intentionally does not glob.
    let options = if parsed
        .errors
        .iter()
        .any(|error| !matches!(error.code(), 18002 | 18003))
    {
        None
    } else {
        parsed.parsed_config.compiler_options.as_deref()
    };
    let inputs = host
        .inputs
        .into_inner()
        .expect("config input collection poisoned");
    f(options.map(|options| (path.as_path(), options)), inputs)
}

/// Run with effective TSRS options inside their owning arena region.
/// No config yields defaults. The callback must not return arena pointers or
/// cloned options containing arena pointers; return only independently owned data.
/// Source files are never enumerated by this config-only operation. Invalid
/// configuration returns an error without invoking the callback.
pub fn with_compiler_options<T>(
    dir: &Path,
    f: impl FnOnce(&CompilerOptions) -> T,
) -> Result<T, String> {
    with_config(dir, |config, inputs| match config {
        Some((_, options)) => Ok(f(options)),
        None if inputs.is_empty() => Ok(f(&CompilerOptions {
            module: tsrs_core::ModuleKind::ES_NEXT,
            module_resolution: tsrs_core::ModuleResolutionKind::BUNDLER,
            ..Default::default()
        })),
        None => Err("TSRS could not parse the project's tsconfig".into()),
    })
}

pub(super) fn inputs(dir: &Path) -> Vec<PathBuf> {
    with_config(dir, |_, mut inputs| {
        inputs.sort();
        inputs.dedup();
        inputs
    })
}

pub(super) fn parsed(dir: &Path) -> Option<ParsedTsconfig> {
    with_config(dir, |config, _| {
        let (path, options) = config?;
        let explicit_base_url =
            (!options.base_url.is_empty()).then(|| PathBuf::from(&options.base_url));
        let base_url = explicit_base_url.clone().unwrap_or_else(|| {
            if options.paths_base_path.is_empty() {
                path.parent().unwrap().to_path_buf()
            } else {
                PathBuf::from(&options.paths_base_path)
            }
        });
        let paths = options.paths.as_ref().map(|paths| {
            paths
                .iter()
                .map(|(pattern, targets)| {
                    (
                        pattern.clone(),
                        targets.as_ref().map_or(serde_json::Value::Null, |targets| {
                            serde_json::json!(targets)
                        }),
                    )
                })
                .collect()
        });
        Some(ParsedTsconfig {
            tsconfig_path: path.to_path_buf(),
            base_url,
            explicit_base_url,
            paths,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_extends_preserves_declaring_paths_and_effective_options() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("node_modules/config-base");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("package.json"), r#"{"tsconfig":"base.json"}"#).unwrap();
        std::fs::write(
            package.join("base.json"),
            r#"{
            // inherited JSONC
            "compilerOptions": {"strict": true, "paths": {"@lib/*": ["./lib/*"],},},
        }"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("tsconfig.json"),
            r#"{"extends":"config-base"}"#,
        )
        .unwrap();
        let parsed = parsed(dir.path()).unwrap();
        assert_eq!(parsed.base_url, package);
        assert_eq!(parsed.paths.unwrap()["@lib/*"][0], "./lib/*");
        assert!(with_compiler_options(dir.path(), |options| options.strict.is_true()).unwrap());
        assert!(inputs(dir.path()).contains(&package.join("base.json")));
        std::fs::write(
            package.join("base.json"),
            r#"{"compilerOptions":{"strict":false}}"#,
        )
        .unwrap();
        assert!(!with_compiler_options(dir.path(), |options| options.strict.is_true()).unwrap());
    }

    #[test]
    fn invalid_config_does_not_invoke_options_callback() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("tsconfig.json"),
            r#"{"extends":"./missing"}"#,
        )
        .unwrap();
        assert!(with_compiler_options(dir.path(), |_| panic!("invalid options escaped")).is_err());
    }
}
