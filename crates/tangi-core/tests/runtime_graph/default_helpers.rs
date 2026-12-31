use super::{check, fixture};

#[test]
fn imported_constructors_reach_the_producer_even_when_no_default_runs() {
    let dir = fixture(&[
        ("only.node.tg", "export const seed = 7\n"),
        (
            "settings.tg",
            "import { seed } from \"./only.node\"\nexport struct Config { value: number = seed }\n",
        ),
    ]);
    for construction in [
        "export const actual = Config {}",
        "export const actual = Config { value: 3 }",
        "export fn copied(value: Config): Config { Config { ...value } }",
        "struct Unused { config: Config = Config {} }",
        "struct Envelope { config: Config = Config {} }\nexport const actual = Envelope {}",
        "export struct Envelope { config: Config = Config {} }",
        "struct Node { child: Option<Node> = Some(Node { child: None }), config: Config = Config {} }\nexport const actual = Node { config: Config { value: 3 } }",
    ] {
        let source = format!("import {{ Config }} from \"./settings\"\n{construction}\n");
        let errors = check(dir.path(), &source);
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("only.node.tg")
                    && error.message.contains("is unavailable")),
            "{source}\n{errors:?}"
        );
    }
}

#[test]
fn annotations_alone_do_not_import_the_constructor() {
    let dir = fixture(&[
        ("only.node.tg", "export const seed = 7\n"),
        (
            "settings.tg",
            "import { seed } from \"./only.node\"\nexport struct Config { value: number = seed }\n",
        ),
    ]);
    let source = "import { Config } from \"./settings\"\nexport fn identity(value: Config): Config { value }\n";
    let errors = check(dir.path(), source);
    assert!(errors.is_empty(), "{source}\n{errors:?}");
}

#[test]
fn aliased_default_helpers_and_overlapping_import_edges_remain_reachable() {
    let dir = fixture(&[(
        "only.node.tg",
        "export struct Config { value: number = 7 }\n",
    )]);
    let source = "import { Config as Remote } from \"./only.node\"\nimport { Config } from \"./only.node\"\nexport const explicit = Config { value: 2 }\nexport const defaulted = Remote {}\n";
    let errors = check(dir.path(), source);
    assert!(
        errors
            .iter()
            .any(|error| error.message.contains("only.node.tg")
                && error.message.contains("is unavailable")),
        "{errors:?}"
    );
}
