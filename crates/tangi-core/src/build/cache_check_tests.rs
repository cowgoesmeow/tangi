use super::*;

#[test]
fn cached_checks_validate_all_fifty_dependencies_and_reject_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = CacheStore::new(tmp.path().join("cache"));
    let dependencies: HashMap<_, _> = (0..50)
        .map(|i| {
            let path = tmp.path().join(format!("dep{i}.tg"));
            std::fs::write(&path, "export const value = 1").unwrap();
            (
                path,
                ModuleInterface::fingerprint(b"export const value = 1"),
            )
        })
        .collect();
    let interface = ModuleInterface {
        source_hash: ModuleInterface::fingerprint(b"source"),
        dependency_hashes: dependencies,
        had_errors: false,
        resolved_imports: HashMap::new(),
    };
    let path = Path::new("main.tg");
    cache.write(path, &interface).unwrap();
    assert!(cache.check(path, "source"));
    for dependency in interface.dependency_hashes.keys() {
        std::fs::write(dependency, "export const value = 2").unwrap();
        assert!(!cache.check(path, "source"));
        std::fs::write(dependency, "export const value = 1").unwrap();
    }
    std::fs::remove_file(tmp.path().join("dep49.tg")).unwrap();
    assert!(!cache.check(path, "source"));
    assert!(!cache.check(path, "changed source"));
}
