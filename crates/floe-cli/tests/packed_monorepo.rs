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
    run(consumer.path());
}
