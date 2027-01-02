use super::*;
use tower_lsp::lsp_types::{CompletionParams, CompletionResponse, TextDocumentIdentifier, TextDocumentPositionParams};

#[tokio::test]
async fn incomplete_foreign_chains_complete_the_instantiated_intermediate_result() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, uri) = scheduling_project();
    std::fs::write(dir.path().join("sdk.ts"), r#"
export interface Query<Row> {
    where(field: keyof Row): Query<Row>;
    select<Key extends keyof Row>(key: Key): Query<Pick<Row, Key>>;
    execute(): Row[];
    first(): Row;
}
export declare function query<Row>(): Query<Row>;
"#).unwrap();
    for (version, (expression, present, absent)) in [
        ("query<Row>().where(\"id\").|", vec!["where", "select", "first", "execute"], vec!["label"]),
        ("query<Row>().select(\"id\").first().|", vec!["id"], vec!["label", "where"]),
        ("query<Row>().first().la|", vec!["label"], vec!["id"]),
        ("{ const selected = query<Row>().select(\"id\")\nselected.first().| }", vec!["id"], vec!["label"]),
        ("query<Row>()[\"first\"]().|", vec!["id", "label"], vec!["where", "select"]),
        ("query<Row>().select(\"id\")[\"first\"]().|", vec!["id"], vec!["label", "where"]),
    ].into_iter().enumerate() {
        let marked = format!("import {{ query }} from \"./sdk\"\ntype Row = {{ id: number, label: string }}\nexport fn inspect() {{ {expression} }}");
        let offset = marked.find('|').unwrap();
        let source = marked.replacen('|', "", 1);
        server.edit_document(uri.clone(), source.as_str(), version as i32 + 1, version == 0).await;
        scheduling_diagnostic(&mut wire).await;
        let response = server.handle_completion(CompletionParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                position: offset_to_position(&source, offset),
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
            context: None,
        }).await.unwrap().expect("completion response");
        let CompletionResponse::Array(items) = response else { panic!("expected completion array"); };
        for name in present {
            assert!(items.iter().any(|item| item.label == name), "{expression}: missing {name}: {items:?}");
        }
        for name in absent {
            assert!(!items.iter().any(|item| item.label == name), "{expression}: unexpected {name}: {items:?}");
        }
    }
    transport.abort();
}
