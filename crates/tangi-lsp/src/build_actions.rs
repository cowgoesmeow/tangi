use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, Command,
};

pub(super) fn actions(params: &CodeActionParams) -> Vec<CodeActionOrCommand> {
    if params.text_document.uri.scheme() != "file" {
        return Vec::new();
    }
    if params.context.only.is_none() {
        return Vec::new();
    }
    [
        (
            "Build package and dependencies",
            "tangi.build",
            "source.tangi.build",
        ),
        (
            "Watch package and dependencies",
            "tangi.watch",
            "source.tangi.watch",
        ),
    ]
    .into_iter()
    .filter_map(|(title, command, kind)| {
        if params.context.only.as_ref().is_some_and(|only| {
            !only.iter().any(|requested| {
                kind == requested.as_str() || kind.starts_with(&format!("{}.", requested.as_str()))
            })
        }) {
            return None;
        }
        Some(CodeActionOrCommand::CodeAction(CodeAction {
            title: title.into(),
            kind: Some(CodeActionKind::from(kind)),
            command: Some(Command {
                title: title.into(),
                command: command.into(),
                arguments: Some(vec![serde_json::json!(params.text_document.uri)]),
            }),
            ..Default::default()
        }))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn params(only: Option<Vec<CodeActionKind>>) -> CodeActionParams {
        serde_json::from_value(serde_json::json!({"textDocument":{"uri":"file:///workspace/src/main.tg"},"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"context":{"diagnostics":[],"only":only}})).unwrap()
    }
    #[test]
    fn ordinary_action_requests_never_offer_build_commands() {
        assert!(actions(&params(None)).is_empty());
    }

    #[test]
    fn quickfix_requests_never_offer_build_commands() {
        assert!(actions(&params(Some(vec![CodeActionKind::QUICKFIX]))).is_empty());
    }
    #[test]
    fn source_build_filter_selects_only_build_and_keeps_source_uri() {
        let actions = actions(&params(Some(vec![CodeActionKind::from(
            "source.tangi.build",
        )])));
        let [CodeActionOrCommand::CodeAction(action)] = actions.as_slice() else {
            panic!("expected one build action");
        };
        let command = action.command.as_ref().unwrap();
        assert_eq!(command.command, "tangi.build");
        assert_eq!(
            command.arguments.as_ref().unwrap(),
            &[serde_json::json!("file:///workspace/src/main.tg")]
        );
    }
}
