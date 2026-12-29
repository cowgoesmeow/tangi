#[tokio::test]
async fn memory_close_churn_releases_bucket_storage_but_keeps_live_dependency_cache() {
    use tower_lsp::LanguageServer;

    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, keeper) = scheduling_project();
    let dependency = dir.path().join("dep.tg");
    std::fs::write(&dependency, "export fn value(): number { 42 }").unwrap();
    let canonical = dependency.canonicalize().unwrap();
    let source = "import { value } from \"./dep\"\nexport const answer = value()";
    let mut uris = vec![keeper.clone()];
    uris.extend(
        (1..128)
            .map(|index| Url::from_file_path(dir.path().join(format!("open-{index}.tg"))).unwrap()),
    );
    for uri in &uris {
        server.edit_document(uri.clone(), source, 1, true).await;
        let publication = scheduling_diagnostic(&mut wire).await;
        assert_eq!(publication["diagnostics"], serde_json::json!([]));
    }
    let project = server.inputs.lock().await.open[&keeper].project.clone();
    let high_water = [
        server.documents.read().await.capacity(),
        server.inputs.lock().await.open.capacity(),
        server.reverse_deps.read().await[&canonical].capacity(),
    ];
    assert!(high_water.iter().all(|capacity| *capacity >= 128));
    for uri in uris.iter().skip(1) {
        server.forget_document(uri).await;
        scheduling_diagnostic(&mut wire).await;
    }
    let retained = [
        server.documents.read().await.capacity(),
        server.inputs.lock().await.open.capacity(),
        server.reverse_deps.read().await[&canonical].capacity(),
    ];
    assert!(
        retained.iter().all(|capacity| *capacity <= 64),
        "{retained:?}"
    );
    eprintln!(
        "128 -> 1 open documents: document/input/reverse-set bucket capacities {high_water:?} -> {retained:?}"
    );
    assert_eq!(
        scheduling_syntax_paths(&*project.analysis.lock().await),
        HashSet::from([canonical.clone()]),
    );
    assert!(Arc::ptr_eq(
        &project,
        &server.inputs.lock().await.open[&keeper].project
    ));

    // Compaction must not evict live syntax or prevent a later disk edit from
    // invalidating it and publishing fresh expression and navigation answers.
    std::fs::write(&dependency, "export fn value(): string { \"fresh\" }").unwrap();
    server
        .did_change_watched_files(
            serde_json::from_value(serde_json::json!({
                "changes": [{"uri": Url::from_file_path(&dependency).unwrap(), "type": 2}]
            }))
            .unwrap(),
        )
        .await;
    assert_eq!(
        scheduling_diagnostic(&mut wire).await["diagnostics"],
        serde_json::json!([])
    );
    {
        let documents = server.documents.read().await;
        let document = &documents[&keeper];
        assert_eq!(
            document.type_map.get("answer").map(String::as_str),
            Some("string")
        );
        assert_eq!(
            server.reverse_deps.read().await[&canonical],
            HashSet::from([keeper.clone()])
        );
    }
    let definition = server
        .goto_definition(
            serde_json::from_value(serde_json::json!({
                "textDocument": {"uri": keeper},
                "position": offset_to_position(source, source.rfind("value()").unwrap())
            }))
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    let tower_lsp::lsp_types::GotoDefinitionResponse::Scalar(location) = definition else {
        panic!("expected imported definition");
    };
    assert_eq!(location.uri, Url::from_file_path(&dependency).unwrap());
    server.forget_document(&keeper).await;
    scheduling_diagnostic(&mut wire).await;
    assert!(scheduling_syntax_paths(&*project.analysis.lock().await).is_empty());
    assert!(server.projects.lock().await.roots.is_empty());
    assert!(server.reverse_deps.read().await.is_empty());
    transport.abort();
}
