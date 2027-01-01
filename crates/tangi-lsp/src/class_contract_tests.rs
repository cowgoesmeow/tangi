use super::*;
use tower_lsp::lsp_types::{CodeActionOrCommand, GotoDefinitionParams, GotoDefinitionResponse, TextDocumentIdentifier, TextDocumentPositionParams};

#[tokio::test]
async fn missing_contract_members_offer_checked_runtime_field_repairs() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    let source = "type Readable = { read: () -> string }\n#[class]\n#[satisfies(Readable)]\nexport struct Document {}";
    server.edit_document(uri.clone(), source, 1, true).await;
    let publication = scheduling_diagnostic(&mut wire).await;
    let diagnostic = publication["diagnostics"].as_array().unwrap().iter().find(|diagnostic| diagnostic["message"].as_str().is_some_and(|message| message.contains("missing runtime member"))).expect("missing member diagnostic").clone();
    let params = serde_json::from_value(serde_json::json!({"textDocument":{"uri":uri},"range":diagnostic["range"],"context":{"diagnostics":[diagnostic],"only":["quickfix"]}})).unwrap();
    let actions = server.handle_code_action(params).await.unwrap().expect("repair actions");
    let repair = actions.into_iter().find_map(|action| match action { CodeActionOrCommand::CodeAction(action) if action.title == "Add required `read` field" => Some(action), _ => None }).expect("required field action");
    assert!(repair.disabled.is_none(), "{repair:?}");
    let edit = repair.edit.unwrap();
    let changes = edit.changes.expect("client uses plain workspace edits");
    let mut fixed = source.to_owned();
    let mut edits = changes[&uri].clone();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.range.start));
    for edit in edits { fixed.replace_range(position_to_offset(source, edit.range.start)..position_to_offset(source, edit.range.end), &edit.new_text); }
    server.edit_document(uri, fixed.as_str(), 2, false).await;
    let publication = scheduling_diagnostic(&mut wire).await;
    assert!(!publication["diagnostics"].as_array().unwrap().iter().any(|diagnostic| diagnostic["severity"] == 1), "{publication}");
    transport.abort();
}

#[tokio::test]
async fn contract_method_definitions_navigate_to_all_compatible_local_requirements() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    let source = "type First = { read: () -> string }\ntype Second = { read: () -> string }\n#[class]\n#[satisfies(First, Second)]\nexport struct Document {}\nimpl Document { export fn read(self): string { \"read\" } }";
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let definition = server.handle_goto_definition(GotoDefinitionParams { text_document_position_params: TextDocumentPositionParams::new(TextDocumentIdentifier::new(uri.clone()), offset_to_position(source, source.find("fn read").unwrap() + 4)), work_done_progress_params: Default::default(), partial_result_params: Default::default() }).await.unwrap().unwrap();
    let GotoDefinitionResponse::Array(locations) = definition else { panic!("two requirements must remain navigable") };
    let mut lines: Vec<_> = locations.iter().map(|location| { assert_eq!(location.uri, uri); location.range.start.line }).collect();
    lines.sort_unstable();
    assert_eq!(lines, vec![0, 1]);
    transport.abort();
}

#[tokio::test]
async fn contract_implementation_navigation_respects_foreign_aliases_and_real_member_origins() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (directory, uri) = scheduling_project();
    let foreign = directory.path().join("foreign.d.ts");
    let declaration = "export interface Readable { read(): string; }";
    std::fs::write(&foreign, declaration).unwrap();
    let source = "import { Readable as Contract } from \"./foreign\"\n#[class]\n#[satisfies(Contract)]\nexport struct Document {}\nimpl Document { export fn read(self): string { \"read\" } }";
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let definition = server.handle_goto_definition(GotoDefinitionParams { text_document_position_params: TextDocumentPositionParams::new(TextDocumentIdentifier::new(uri), offset_to_position(source, source.find("fn read").unwrap() + 4)), work_done_progress_params: Default::default(), partial_result_params: Default::default() }).await.unwrap().unwrap();
    let GotoDefinitionResponse::Scalar(location) = definition else { panic!("one foreign requirement") };
    assert_eq!(location.uri, Url::from_file_path(foreign.canonicalize().unwrap()).unwrap());
    assert_eq!(&declaration[position_to_offset(declaration, location.range.start)..position_to_offset(declaration, location.range.end)], "read");
    transport.abort();
}

#[tokio::test]
async fn contract_field_default_references_still_navigate_to_the_used_binding() {
    let (server, mut wire, transport) = scheduling_server().await;
    let (_directory, uri) = scheduling_project();
    let source = "const read = \"text\"\ntype Readable = { read: string }\n#[class]\n#[satisfies(Readable)]\nexport struct Document { read: string = read }";
    server.edit_document(uri.clone(), source, 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let definition = server.handle_goto_definition(GotoDefinitionParams {
        text_document_position_params: TextDocumentPositionParams::new(TextDocumentIdentifier::new(uri.clone()), offset_to_position(source, source.rfind("= read").unwrap() + 3)),
        work_done_progress_params: Default::default(), partial_result_params: Default::default(),
    }).await.unwrap().unwrap();
    let GotoDefinitionResponse::Scalar(location) = definition else { panic!("binding definition") };
    assert_eq!(location.uri, uri);
    assert_eq!(location.range.start.line, 0);
    transport.abort();
}
