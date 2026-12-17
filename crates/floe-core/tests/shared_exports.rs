#![cfg(feature = "native")]
use std::fs;

use floe_core::build::PackageCompiler;

#[test]
fn shared_exports_compare_public_types_not_internal_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("floe.jsonc"),
        r#"{"environments":{
        "left":{"runtime":"es","types":["./left.d.ts"]},
        "right":{"runtime":"es","types":["./right.d.ts"]}
    }}"#,
    )
    .unwrap();
    fs::write(
        root.join("left.d.ts"),
        "declare const platformValue: number;",
    )
    .unwrap();
    fs::write(
        root.join("right.d.ts"),
        "declare const platformValue: string;",
    )
    .unwrap();
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let shared = root.join("public.fl");
    let exposed = "export let result = platformValue";
    for name in ["left", "right"] {
        let errors = compiler.check_file(&root.join(format!("public.{name}.fl")), exposed);
        assert!(errors.is_empty(), "{errors:?}");
    }
    let errors = compiler.check_file(&shared, exposed);
    assert!(
        errors
            .iter()
            .any(|d| d.code.as_deref() == Some("E_SHARED_EXPORT")
                && d.message.contains("left")
                && d.message.contains("right")
                && d.message.contains("result")),
        "{errors:?}"
    );
    assert!(compiler.compile_file(&shared, exposed.into()).has_errors());
    let stable = "let _internal = platformValue\nexport let result = 1";
    let errors = compiler.check_file(&shared, stable);
    assert!(errors.is_empty(), "{errors:?}");
}
