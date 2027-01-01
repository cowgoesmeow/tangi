use super::*;

fn member(root: &Path, name: &str, dependencies: Value) -> Member {
    Member {
        root: root.join(name),
        manifest: serde_json::json!({"name":name,"dependencies":dependencies}),
    }
}

#[test]
fn dependency_diamond_orders_each_required_package_once() {
    let root = Path::new("/workspace");
    let members = BTreeMap::from([
        (
            "app".into(),
            member(
                root,
                "app",
                serde_json::json!({"left":"workspace:*","right":"workspace:*"}),
            ),
        ),
        (
            "left".into(),
            member(root, "left", serde_json::json!({"base":"workspace:*"})),
        ),
        (
            "right".into(),
            member(root, "right", serde_json::json!({"base":"workspace:*"})),
        ),
        ("base".into(), member(root, "base", serde_json::json!({}))),
        (
            "unused".into(),
            member(root, "unused", serde_json::json!({})),
        ),
    ]);
    let mut ordered = Vec::new();
    visit(
        "app",
        &members,
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
        &mut ordered,
    )
    .unwrap();
    assert_eq!(ordered, ["base", "left", "right", "app"]);
}

#[test]
fn cyclic_workspace_dependencies_are_rejected() {
    let root = Path::new("/workspace");
    let members = BTreeMap::from([
        (
            "a".into(),
            member(root, "a", serde_json::json!({"b":"workspace:*"})),
        ),
        (
            "b".into(),
            member(root, "b", serde_json::json!({"a":"workspace:*"})),
        ),
    ]);
    let error = visit(
        "a",
        &members,
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("cyclic Tangi workspace dependency")
    );
}

#[test]
fn workspace_container_does_not_inherit_member_sources() {
    let temp = tempfile::tempdir().unwrap();
    let package = temp.path().join("packages/library");
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::write(package.join("package.json"), "{\"name\":\"library\"}").unwrap();
    std::fs::write(
        package.join("src/index.tg"),
        "export fn value() -> number { 1 }",
    )
    .unwrap();
    assert!(!tangi(&Member {
        root: temp.path().to_owned(),
        manifest: serde_json::json!({"name":"root","workspaces":["packages/*"]})
    }));
    assert!(tangi(&Member {
        root: package,
        manifest: serde_json::json!({"name":"library"})
    }));
}

#[test]
fn failed_producer_retains_dependent_output() {
    let temp = tempfile::tempdir().unwrap();
    let mut projects = Vec::new();
    for name in ["producer", "consumer", "independent"] {
        let root = temp.path().join(name);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("package.json"),
            serde_json::json!({"name":name,"tangi":{"source":"src"}}).to_string(),
        )
        .unwrap();
        let source = if name == "independent" {
            "export const available: number = 42\n"
        } else {
            "export fn broken( {"
        };
        std::fs::write(root.join("src/index.tg"), source).unwrap();
        projects.push(Project::build_in(root, None, None, None, None, None).unwrap());
    }
    let output = projects[1].output.join("last-good.ts");
    std::fs::create_dir_all(output.parent().unwrap()).unwrap();
    std::fs::write(&output, "last successful dependent").unwrap();
    let independent = projects[2].output.join("src/index.ts");
    let plan = Plan {
        root: temp.path().to_owned(),
        projects,
        edges: vec![vec![], vec![0], vec![]],
        selection: Selection::default(),
        options: (None, None, None, None),
    };
    assert!(plan.run(false, false, false).is_err());
    assert_eq!(
        std::fs::read_to_string(output).unwrap(),
        "last successful dependent"
    );
    assert!(std::fs::read_to_string(independent).unwrap().contains("42"));
}

#[test]
fn exported_subpath_sources_outside_src_are_discovered() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("extra")).unwrap();
    std::fs::write(
        root.join("src/index.tg"),
        "export fn value() -> number { 1 }",
    )
    .unwrap();
    let extra = root.join("extra/feature.tg");
    std::fs::write(&extra, "export fn feature() -> number { 2 }").unwrap();
    std::fs::write(
        root.join("package.json"),
        serde_json::json!({
            "name":"library",
            "exports":{".":{"tangi":"./src/index.tg"},"./feature":{"tangi":"./extra/feature.tg"}}
        })
        .to_string(),
    )
    .unwrap();
    let project = Project::build_in(root, None, None, None, None, None).unwrap();
    let files =
        crate::discover_fl_files(&project.source, project.implicit, &mut |_| Ok(())).unwrap();
    assert!(
        files
            .iter()
            .any(|file| file.canonicalize().unwrap() == extra)
    );
}

#[test]
fn implementation_edits_explain_codegen_and_contract_invalidation() {
    let paths = BTreeSet::from([PathBuf::from("/workspace/library/src/value.tg")]);
    let reasons = invalidation_reasons(&paths, false);
    assert!(reasons.iter().any(|reason| reason.starts_with("codegen:")));
    assert!(
        reasons
            .iter()
            .any(|reason| reason.starts_with("interface:"))
    );
    let foreign = invalidation_reasons(
        &BTreeSet::from([PathBuf::from("/workspace/node_modules/pkg/index.d.ts")]),
        false,
    );
    assert!(foreign.iter().any(|reason| reason.starts_with("foreign:")));
}

#[test]
fn workspace_watch_keeps_all_paths_in_atomic_rename_revision() {
    let plan = Plan {
        root: PathBuf::from("/workspace"),
        projects: Vec::new(),
        edges: Vec::new(),
        selection: Selection::default(),
        options: (None, None, None, None),
    };
    let old = PathBuf::from("/workspace/src/old.tg");
    let new = PathBuf::from("/workspace/src/new.tg");
    let event = notify::Event::new(notify::EventKind::Modify(notify::event::ModifyKind::Name(
        notify::event::RenameMode::Both,
    )))
    .add_path(old.clone())
    .add_path(new.clone());
    let mut paths = BTreeSet::new();
    let mut rescan = false;
    collect_event(&plan, Ok(event), &mut paths, &mut rescan);
    assert_eq!(paths, BTreeSet::from([old, new]));
}
