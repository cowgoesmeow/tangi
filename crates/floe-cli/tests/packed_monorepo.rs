#[path = "fixtures/packed_monorepo/harness.rs"]
mod harness;
use harness::*;
use std::fs;

// Auto-discovered by Cargo and scripts/verify.sh's non-build_interop release gate.
#[test]
fn independent_ts_floe_ts_packages_work_without_workspace_or_sources() {
    let workspace = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = workspace.path();
    fs::write(
        root.join("package.json"),
        r#"{"private":true,"workspaces":["packages/*"]}"#,
    )
    .unwrap();
    let sdk = root.join("packages/sdk");
    let library = root.join("packages/library");
    package(&sdk, "@qualification/sdk", false);
    package(&library, "@qualification/library", true);
    fs::write(
        sdk.join("src/index.ts"),
        include_str!("fixtures/packed_monorepo/sdk.ts"),
    )
    .unwrap();
    tsc(&sdk, "src/index.ts", true);
    let sdk_tarball = pack(&sdk);
    install(&sdk_tarball, &library, "@qualification/sdk");
    fs::write(
        library.join("src/index.fl"),
        include_str!("fixtures/packed_monorepo/library.fl"),
    )
    .unwrap();
    ok(floe(&library, &["build"]));
    ok(floe(&library, &["doctor", "--package"]));
    let library_tarball = pack(&library);
    let consumer = tempfile::tempdir().unwrap();
    assert!(!consumer.path().starts_with(root));
    install(&sdk_tarball, consumer.path(), "@qualification/sdk");
    install(&library_tarball, consumer.path(), "@qualification/library");
    fs::write(consumer.path().join("package.json"), r#"{"name":"independent-consumer","type":"module","dependencies":{"@qualification/sdk":"1.0.0","@qualification/library":"1.0.0"}}"#).unwrap();
    fs::write(
        consumer.path().join("consumer.ts"),
        include_str!("fixtures/packed_monorepo/consumer.ts"),
    )
    .unwrap();
    // Neither compiler nor Node can fall back to workspace sources or symlinks.
    workspace.close().unwrap();
    tsc(consumer.path(), "consumer.ts", false);
    reject_public_declaration_mismatches(consumer.path());
    run(consumer.path());
}

fn reject_public_declaration_mismatches(root: &std::path::Path) {
    fs::write(
        root.join("accepted.fl"),
        r#"import trusted { tree, boxedTree, combined, makeAccountId, select, oneSelection, allSelection } from "@qualification/library"
const id = makeAccountId("account:42")
tree(id)
boxedTree(id)
combined({ label: "packed", count: 42 })
select(oneSelection(id, true))
select(allSelection(3, true))
"#,
    )
    .unwrap();
    ok(floe(root, &["check", "accepted.fl"]));
    let ts = r#"
import { tree, select, combined, makeAccountId, oneSelection, allSelection } from '@qualification/library';
tree('account:42');
select({ kind: 'one', id: makeAccountId('account:42') });
select({ kind: 'all', limit: 3 });
combined({ label: 'missing count' });
select({ kind: 'one', limit: 3, enabled: true });
oneSelection('account:42', true);
allSelection(3, 'yes');
"#;
    let fl = r#"
import trusted { tree, select, combined, makeAccountId, oneSelection, allSelection } from "@qualification/library"
tree("account:42")
select({ kind: "one", id: makeAccountId("account:42") })
select({ kind: "all", limit: 3 })
combined({ label: "missing count" })
select({ kind: "one", limit: 3, enabled: true })
oneSelection("account:42", true)
allSelection(3, "yes")
"#;
    fs::write(root.join("rejected.ts"), ts).unwrap();
    fs::write(root.join("rejected.fl"), fl).unwrap();
    let compiler = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let output = std::process::Command::new("node")
        .current_dir(root)
        .arg(compiler)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noUncheckedIndexedAccess",
            "--target",
            "es2022",
            "--module",
            "nodenext",
            "--noEmit",
            "--pretty",
            "false",
            "rejected.ts",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let diagnostics = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        diagnostics.matches("error TS2345:").count(),
        6,
        "{diagnostics}"
    );
    assert_eq!(
        diagnostics.matches("error TS2353:").count(),
        1,
        "{diagnostics}"
    );
    for line in 3..=9 {
        assert!(
            diagnostics.contains(&format!("rejected.ts({line},")),
            "{diagnostics}"
        );
    }
    let output = floe(root, &["check", "rejected.fl"]);
    assert!(!output.status.success(), "{output:?}");
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert_eq!(diagnostics.matches("[E001]").count(), 7, "{diagnostics}");
    for line in 3..=9 {
        assert!(
            diagnostics.contains(&format!("rejected.fl:{line}:")),
            "{diagnostics}"
        );
    }
}

#[test]
fn native_grouped_type_alias_is_rejected_instead_of_losing_parentheses() {
    let root = tempfile::tempdir().unwrap();
    package(root.path(), "grouped-alias-negative", true);
    // Keep this grouped type in the SDK and use its typed factories instead.
    // Native Floe type-expression syntax does not yet admit grouped unions.
    fs::write(
        root.path().join("grouped.fl"),
        "type Label = { label: string }\n\
         type Count = { count: number }\n\
         export typealias Grouped = (Label | Count) & { enabled: boolean }\n",
    )
    .unwrap();
    let output = floe(root.path(), &["check", "grouped.fl"]);
    assert!(!output.status.success(), "{output:?}");
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostics.contains("expected identifier"), "{diagnostics}");
    assert!(diagnostics.contains("grouped.fl:3:28"), "{diagnostics}");
}
