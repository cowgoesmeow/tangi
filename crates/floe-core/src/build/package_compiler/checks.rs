//! Clean check receipts retain hashes, not checked trees or resolved exports.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{ModuleInterface, PackageCompiler, Parser, resolve};

struct Checked {
    source_hash: u64,
    dependencies: HashMap<PathBuf, u64>,
    resolution_edges: resolve::ResolutionEdges,
}

impl Checked {
    fn weight(&self) -> usize {
        1 + self.dependencies.len()
            + self.resolution_edges.len()
            + self.resolution_edges.values().map(Vec::len).sum::<usize>()
    }
}

#[derive(Default)]
pub(super) struct Checks {
    entries: HashMap<PathBuf, Checked>,
    weight: usize,
}

impl Checks {
    fn remove(&mut self, path: &Path) {
        if let Some(checked) = self.entries.remove(path) {
            self.weight -= checked.weight();
        }
    }

    pub(super) fn retain(&mut self, mut live: impl FnMut(&Path) -> bool) {
        self.entries.retain(|path, checked| {
            if live(path) {
                true
            } else {
                self.weight -= checked.weight();
                false
            }
        });
    }
}

impl PackageCompiler {
    pub(super) fn closed_checks(&self) -> bool {
        !self.ambient
            && matches!(self.config, Ok(None))
            && self.tsconfig_paths.mappings.is_empty()
            && self.tsconfig_paths.base_url.is_none()
    }

    pub(super) fn checked(&self, path: &Path, source: &str) -> bool {
        if !self.closed_checks() {
            return false;
        }
        let checks = self.checks.borrow();
        let Some(checked) = checks.entries.get(path) else {
            return false;
        };
        if checked.source_hash != ModuleInterface::fingerprint(source.as_bytes()) {
            return false;
        }
        // A closed module without imports has no discovery inputs to revisit.
        if checked.dependencies.is_empty() {
            return true;
        }
        let Ok(program) = Parser::new(source).parse_program() else {
            return false;
        };
        // Re-run discovery, including negative candidates and symlinks. Hashing
        // only yesterday's positive paths would hide a newly selected module.
        let (paths, diagnostics, resolution_edges) = resolve::discover_imports(
            path,
            &program,
            &self.tsconfig_paths,
            &mut self.syntax.borrow_mut(),
        );
        let syntax = self.syntax.borrow();
        diagnostics.is_empty()
            && resolution_edges == checked.resolution_edges
            && paths.len() == checked.dependencies.len()
            && paths.iter().all(|path| {
                syntax
                    .get(path)
                    .is_some_and(|(hash, _)| checked.dependencies.get(path) == Some(hash))
            })
    }

    pub(super) fn remember_check(&self, path: &Path, source: &str, pass: &mut super::AnalysePass) {
        // Native/package discovery is deliberately excluded. Its consumed input
        // set belongs to TSRS, and cannot be proven fresh by Floe source hashes.
        if !self.closed_checks() || !pass.analysed.diagnostics.is_empty() {
            self.checks.borrow_mut().remove(path);
            return;
        }
        if pass.foreign
            || pass
                .analysed
                .resolved_imports
                .values()
                .any(|module| !module.npm_imports.is_empty())
        {
            return;
        }
        let Some(dependencies) = resolve::dependency_hashes(&self.syntax.borrow(), &pass.dep_paths)
        else {
            return;
        };
        let checked = Checked {
            source_hash: ModuleInterface::fingerprint(source.as_bytes()),
            dependencies,
            resolution_edges: std::mem::take(&mut pass.resolution_edges),
        };
        let weight = checked.weight();
        let mut checks = self.checks.borrow_mut();
        checks.remove(path);
        // Bound module count, dependency fan-out and all retained resolution edges.
        if weight > 16384 {
            return;
        }
        if checks.weight + weight > 16384 {
            checks.entries.clear();
            checks.weight = 0;
        }
        checks.weight += weight;
        checks.entries.insert(path.to_owned(), checked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_retention_releases_closed_receipts_and_their_weight() {
        let tmp = tempfile::tempdir().unwrap();
        let compiler = PackageCompiler::new(tmp.path().into()).in_revision();
        let closed = tmp.path().join("closed.fl");
        let open = tmp.path().join("open.fl");
        for path in [&closed, &open] {
            assert!(
                compiler
                    .check_file(path, "export const value = 1")
                    .is_empty()
            );
        }
        compiler.retain_editor_syntax(|path| path == open);
        let checks = compiler.checks.borrow();
        assert!(!checks.entries.contains_key(&closed));
        assert!(checks.entries.contains_key(&open));
        assert_eq!(checks.weight, checks.entries[&open].weight());
    }

    #[test]
    #[ignore = "small cached discovery comparison"]
    fn profile_cached_diamond_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let declarations: String = (0..24)
            .map(|i| format!("export const value{i}: number = {i}\n"))
            .collect();
        std::fs::write(root.join("leaf.fl"), declarations).unwrap();
        for i in 0..6 {
            std::fs::write(
                root.join(format!("branch{i}.fl")),
                "export { value0 } from \"./leaf\"\n",
            )
            .unwrap();
        }
        let source: String = (0..6)
            .map(|i| format!("import {{ value0 as value{i} }} from \"./branch{i}\"\n"))
            .collect();
        let program = Parser::new(&source).parse_program().unwrap();
        let path = root.join("main.fl");
        let paths = resolve::TsconfigPaths::default();
        let mut cache = resolve::ResolveCache::default();
        let (_, expected_paths, errors, expected_edges) = resolve::resolve_imports_inner_with_cache(
            &path,
            &program,
            &paths,
            Some(&mut cache),
            |_| None,
            None,
            true,
        );
        assert!(errors.is_empty(), "{errors:?}");
        let start = std::time::Instant::now();
        for _ in 0..50 {
            std::hint::black_box(resolve::resolve_imports_inner_with_cache(
                &path,
                &program,
                &paths,
                Some(&mut cache),
                |_| None,
                None,
                true,
            ));
        }
        let full = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..50 {
            let (actual_paths, errors, actual_edges) =
                resolve::discover_imports(&path, &program, &paths, &mut cache);
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(actual_paths, expected_paths);
            assert!(
                actual_edges == expected_edges,
                "discovery must retain every resolution edge"
            );
        }
        eprintln!(
            "50 cached 7-dependency diamond discoveries: full={full:?}; discovery-only={:?}",
            start.elapsed()
        );
    }
}
