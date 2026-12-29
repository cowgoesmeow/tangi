#[path = "fixtures/packed_monorepo/harness.rs"]
pub mod harness;
use harness::*;
use std::fs;
use std::process::Command;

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
        library.join("src/index.tg"),
        include_str!("fixtures/inference_parity/library.tg"),
    )
    .unwrap();
    ok(tangi(&library, &["build"]));
    ok(tangi(&library, &["doctor", "--package"]));
    let library_tarball = pack(&library);
    // Check errors at the Tangi boundary, rather than relying solely on tsc to
    // catch a widened or erased imported callback signature after emission.
    for (source, typescript, expected) in [
        (
            "import trusted { transform } from \"@qualification/sdk\"\nexport fn bad(xs: Array<string>) { transform(xs, (word) => word.missing) }",
            "import { transform } from '@qualification/sdk'; transform(['x'], word => word.missing);",
            "missing",
        ),
        (
            "import trusted { describe } from \"@qualification/sdk\"\nexport const bad = describe(true)",
            "import { describe } from '@qualification/sdk'; describe(true);",
            "TS2769",
        ),
        (
            "import trusted { constrained } from \"@qualification/sdk\"\nexport const bad = constrained(1)",
            "import { constrained } from '@qualification/sdk'; constrained(1);",
            "name",
        ),
        (
            "import trusted { optional } from \"@qualification/sdk\"\nexport const bad = optional(\"x\", Some(1))",
            "import { optional } from '@qualification/sdk'; optional('x', 1);",
            "string",
        ),
        (
            "import trusted { rest } from \"@qualification/sdk\"\nexport const bad = rest(\"x\", \"bad\")",
            "import { rest } from '@qualification/sdk'; rest('x', 'bad');",
            "number",
        ),
        (
            "import trusted { promised } from \"@qualification/sdk\"\nexport fn bad(value: Promise<string>) { promised(value, (word) => word.missing) }",
            "import { promised } from '@qualification/sdk'; promised(Promise.resolve('x'), word => word.missing);",
            "missing",
        ),
        (
            "import trusted { promised } from \"@qualification/sdk\"\nexport fn bad(value: Promise<string>) { value |> promised((word) => word.missing) }",
            "import { promised } from '@qualification/sdk'; promised(Promise.resolve('x'), word => word.missing);",
            "missing",
        ),
        (
            "import trusted { defaulted } from \"@qualification/sdk\"\nconst result = defaulted()\nexport const bad: Option<number> = result",
            "import { defaulted } from '@qualification/sdk'; const result = defaulted(); const bad: number | undefined = result;",
            "number",
        ),
    ] {
        fs::write(library.join("src/index.tg"), source).unwrap();
        let output = tangi(&library, &["build"]);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && errors.contains(expected),
            "{errors}"
        );
        fs::write(library.join("negative.ts"), typescript).unwrap();
        let output = Command::new("node")
            .current_dir(&library)
            .arg(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../node_modules/typescript/bin/tsc"),
            )
            .args([
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noUncheckedIndexedAccess",
                "--target",
                "es2022",
                "--module",
                "nodenext",
                "--noEmit",
                "negative.ts",
            ])
            .output()
            .unwrap();
        let diagnostics = String::from_utf8_lossy(&output.stdout);
        assert!(
            !output.status.success() && diagnostics.contains(expected),
            "{typescript}\n{diagnostics}\n{}",
            String::from_utf8_lossy(&output.stderr)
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
