use super::*;

fn actions(text: &str) -> (std::sync::Arc<str>, Vec<CodeActionOrCommand>) {
    let uri =
        Url::from_file_path(std::env::temp_dir().join("tangi-public-return-action.tg")).unwrap();
    let source: std::sync::Arc<str> = text.into();
    let overlays = HashMap::from([(uri.clone(), source.clone())]);
    let (doc, diagnostics) =
        TangiLsp::analyse_document(&mut None, &overlays, &uri, &source, 11, || false).unwrap();
    let candidates = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == Some(NumberOrString::String("W012".into())))
        .filter_map(|diagnostic| {
            let start = position_to_offset(&source, diagnostic.range.start);
            let end = position_to_offset(&source, diagnostic.range.end);
            shared_action(
                &uri,
                &doc,
                diagnostic,
                tangi_core::lexer::span::Span::new(
                    start,
                    end,
                    diagnostic.range.start.line as usize + 1,
                    diagnostic.range.start.character as usize + 1,
                ),
            )
        })
        .collect();
    let checked = validated_actions(candidates, &source, 11, &overlays, &uri);
    (source, checked)
}

#[test]
fn editor_uses_the_same_public_return_edit_and_preserves_versions() {
    let (source, actions) = actions("// λ\nexport fn increment(value: number) { value + 1 }\n");
    let [CodeActionOrCommand::CodeAction(action)] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    assert!(action.disabled.is_none(), "{action:?}");
    let edits = action_edits(action, &source).unwrap();
    assert_eq!(
        suggestions::apply(&source, &edits).unwrap(),
        "// λ\nexport fn increment(value: number): number { value + 1 }\n"
    );
    let Some(DocumentChanges::Edits(changes)) =
        action.edit.as_ref().unwrap().document_changes.as_ref()
    else {
        panic!("expected versioned edits")
    };
    assert_eq!(changes[0].text_document.version, Some(11));
}

#[test]
fn unsafe_return_annotation_is_a_disabled_action_with_a_reason() {
    let (_, actions) = actions("export fn identity(value) { value }\n");
    let [CodeActionOrCommand::CodeAction(action)] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    assert!(action.edit.is_none());
    assert!(
        action
            .disabled
            .as_ref()
            .unwrap()
            .reason
            .contains("withheld")
    );
}

#[test]
fn explicit_return_annotations_and_overloads_have_no_redundant_action() {
    for source in [
        "export fn increment(value: number): number { value + 1 }\n",
        "export fn choose(value: true): number;\nexport fn choose(value: false): string;\nexport fn choose(value) { match value { true -> 1, false -> \"no\" } }\n",
    ] {
        assert!(actions(source).1.is_empty(), "{source}");
    }
}

#[test]
fn a_checkable_annotation_that_widens_an_inferred_result_is_disabled() {
    let uri =
        Url::from_file_path(std::env::temp_dir().join("tangi-public-return-widening.tg")).unwrap();
    let source: std::sync::Arc<str> = "export fn empty() { [] }\n".into();
    let overlays = HashMap::from([(uri.clone(), source.clone())]);
    let (doc, diagnostics) =
        TangiLsp::analyse_document(&mut None, &overlays, &uri, &source, 3, || false).unwrap();
    let diagnostic = diagnostics
        .iter()
        .find(|d| d.code == Some(NumberOrString::String("W012".into())))
        .unwrap();
    let offset = source.find(')').unwrap() + 1;
    let candidate = action(
        &uri,
        &doc,
        diagnostic,
        "Add public return annotation",
        offset,
        offset,
        ": Array<number>".into(),
    );
    let checked = validated_actions(vec![candidate], &source, 3, &overlays, &uri);
    let [CodeActionOrCommand::CodeAction(action)] = checked.as_slice() else {
        panic!("{checked:?}")
    };
    assert!(action.edit.is_none());
    assert!(
        action
            .disabled
            .as_ref()
            .unwrap()
            .reason
            .contains("changes checked expression types")
    );
}
