use super::{check, fixture};

#[test]
fn omitted_imported_defaults_reach_the_producer_runtime_dependencies() {
    let dir = fixture(&[
        ("only.node.fl", "export let seed = 7\n"),
        (
            "settings.fl",
            "import { seed } from \"./only.node\"\nexport type Config = { value: number = seed }\n",
        ),
    ]);
    for construction in [
        "export let actual = Config {}",
        "type Envelope = { config: Config = Config {} }\nexport let actual = Envelope {}",
        "export type Envelope = { config: Config = Config {} }",
        "type Node = { child: Option<Node> = Some(Node { child: None }), config: Config = Config {} }\nexport let actual = Node { config: Config { value: 3 } }",
    ] {
        let source = format!("import {{ Config }} from \"./settings\"\n{construction}\n");
        let errors = check(dir.path(), &source);
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("only.node.fl")
                    && error.message.contains("is unavailable")),
            "{source}\n{errors:?}"
        );
    }
}

#[test]
fn explicit_fields_spreads_and_annotations_do_not_activate_imported_defaults() {
    let dir = fixture(&[
        ("only.node.fl", "export let seed = 7\n"),
        (
            "settings.fl",
            "import { seed } from \"./only.node\"\nexport type Config = { value: number = seed }\n",
        ),
    ]);
    for usage in [
        "export let actual = Config { value: 3 }",
        "export let copied(value: Config) -> Config = { Config { ..value } }",
        "export let identity(value: Config) -> Config = { value }",
        "type Unused = { config: Config = Config {} }",
    ] {
        let source = format!("import {{ Config }} from \"./settings\"\n{usage}\n");
        let errors = check(dir.path(), &source);
        assert!(errors.is_empty(), "{source}\n{errors:?}");
    }
}

#[test]
fn aliased_default_helpers_and_overlapping_import_edges_remain_reachable() {
    let dir = fixture(&[(
        "only.node.fl",
        "export type Config = { value: number = 7 }\n",
    )]);
    let source = "import { Config as Remote } from \"./only.node\"\nimport { Config } from \"./only.node\"\nexport let explicit = Config { value: 2 }\nexport let defaulted = Remote {}\n";
    let errors = check(dir.path(), source);
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("only.node.fl")
                && error.message.contains("is unavailable")),
        "{errors:?}"
    );
}
