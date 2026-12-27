#[path = "fixtures/packed_monorepo/harness.rs"]
mod harness;
use harness::*;
use std::fs;

#[test]
fn packed_foreign_generics_overloads_and_callbacks_match_strict_typescript() {
    let workspace = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let sdk = workspace.path().join("sdk");
    let library = workspace.path().join("library");
    package(&sdk, "@qualification/sdk", false);
    package(&library, "@qualification/inference", true);
    fs::write(
        sdk.join("src/index.ts"),
        include_str!("fixtures/inference_parity/sdk.ts"),
    )
    .unwrap();
    tsc(&sdk, "src/index.ts", true);
    let sdk_tarball = pack(&sdk);
    install(&sdk_tarball, &library, "@qualification/sdk");
    fs::write(
        library.join("src/index.fl"),
        include_str!("fixtures/inference_parity/library.fl"),
    )
    .unwrap();
    ok(floe(&library, &["build"]));
    ok(floe(&library, &["doctor", "--package"]));
    let library_tarball = pack(&library);
    // Check errors at the Floe boundary, rather than relying solely on tsc to
    // catch a widened or erased imported callback signature after emission.
    for (source, expected) in [
        (
            "import trusted { transform } from \"@qualification/sdk\"\nexport fn bad(xs: Array<string>) { transform(xs, (word) => word.missing) }",
            "missing",
        ),
        (
            "import trusted { describe } from \"@qualification/sdk\"\nexport const bad = describe(true)",
            "TS2769",
        ),
    ] {
        fs::write(library.join("src/index.fl"), source).unwrap();
        let output = floe(&library, &["build"]);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && errors.contains(expected),
            "{errors}"
        );
    }
    let consumer = tempfile::tempdir().unwrap();
    install(&sdk_tarball, consumer.path(), "@qualification/sdk");
    install(
        &library_tarball,
        consumer.path(),
        "@qualification/inference",
    );
    fs::write(consumer.path().join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(
        consumer.path().join("consumer.ts"),
        include_str!("fixtures/inference_parity/consumer.ts"),
    )
    .unwrap();
    workspace.close().unwrap();
    tsc(consumer.path(), "consumer.ts", false);
    run(consumer.path());
}
