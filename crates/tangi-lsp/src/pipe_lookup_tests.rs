#[test]
fn cross_file_pipe_completion_uses_exported_binding_identity() {
    let source = "export fn shared(value: number): number { value }\nfn hidden(value: number): number { value }\nfn outer(value: number): number { fn shared(value: string): string { value }\nfn nested(value: number): number { value }\nvalue }";
    let uri = Url::from_file_path("/tmp/tangi-pipe-export-source.tg").unwrap();
    let current = Url::from_file_path("/tmp/tangi-pipe-consumer.tg").unwrap();
    let (document, diagnostics) = TangiLsp::analyse_document(
        &mut None,
        &HashMap::new(),
        &uri,
        &Arc::from(source),
        1,
        || false,
    )
    .unwrap();
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity != Some(tower_lsp::lsp_types::DiagnosticSeverity::ERROR)),
        "{diagnostics:?}"
    );
    let documents = HashMap::from([(uri.clone(), document)]);
    let stdlib = tangi_core::stdlib::StdlibRegistry::new();
    let items = TangiLsp::pipe_completions(&stdlib, &documents, &current, "", Some("number"));
    let mut items = items;
    items.extend(completion::workspace::local_imports(&current, "", &documents, Some(Some("number"))).finish());
    let shared: Vec<_> = items.iter().filter(|item| item.label == "shared").collect();
    assert_eq!(shared.len(), 1, "{shared:?}");
    assert!(shared[0].detail.as_ref().unwrap().contains("number"));
    assert!(
        shared[0].additional_text_edits.as_ref().unwrap()[0]
            .new_text
            .contains("import { shared }")
    );
    for private in ["hidden", "outer", "nested"] {
        assert!(
            !items.iter().any(|item| item.label == private),
            "leaked {private}"
        );
    }
    let local = TangiLsp::pipe_completions(&stdlib, &documents, &uri, "", Some("number"));
    assert!(!local.iter().any(|item| item.label == "nested"));
    for name in ["hidden", "outer"] {
        assert!(
            local.iter().any(|item| item.label == name),
            "missing local {name}"
        );
    }
}

#[test]
fn cross_file_pipe_completion_preserves_many_distinct_exports() {
    let mut source = String::new();
    for i in 0..96 {
        source.push_str(&format!(
            "export fn pipeCandidate{i}(value: number): number {{ value }}\n"
        ));
    }
    let uri = Url::from_file_path("/tmp/tangi-many-pipes.tg").unwrap();
    let current = Url::from_file_path("/tmp/tangi-pipe-consumer.tg").unwrap();
    let (document, diagnostics) = TangiLsp::analyse_document(
        &mut None,
        &HashMap::new(),
        &uri,
        &Arc::from(source.as_str()),
        1,
        || false,
    )
    .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let documents = HashMap::from([(uri, document)]);
    let items = TangiLsp::pipe_completions(
        &tangi_core::stdlib::StdlibRegistry::new(),
        &documents,
        &current,
        "pipeCandidate",
        Some("number"),
    );
    let mut items = items;
    items.extend(completion::workspace::local_imports(
        &current, "pipeCandidate", &documents, Some(Some("number")),
    ).finish());
    for i in 0..96 {
        let name = format!("pipeCandidate{i}");
        let item = items
            .iter()
            .find(|item| item.label == name)
            .expect("exported function missing");
        assert!(item.sort_text.as_ref().unwrap().starts_with('0'));
        assert!(
            item.additional_text_edits.as_ref().unwrap()[0]
                .new_text
                .contains(&name)
        );
    }
}
