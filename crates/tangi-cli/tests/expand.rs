use std::process::Command;

#[test]
fn expansion_reports_selected_public_inputs_and_patch_without_executing_code() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("cart.tg");
    std::fs::write(
        &path,
        r#"export brand ProductId = number
struct Flags { gift: boolean = false }
#[derive(Eq, Patch)]
#[patch(only: [gift])]
export struct Line { id: ProductId, ...Flags }
"#,
    )
    .unwrap();
    let run = |symbol| {
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root.path())
            .args(["expand", "cart.tg", "--symbol", symbol])
            .output()
            .unwrap()
    };
    let result = run("Line");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(
        text.contains("id: ProductId,") && text.contains("gift?: boolean,"),
        "{text}"
    );
    assert!(
        text.contains("type Line.Mutation = {\n    gift?: boolean,\n}")
            && text.contains("type Line.Changes = {\n    gift?: Change<boolean>,\n}")
            && text.contains("fn Line.patchWithChanges("),
        "{text}"
    );
    assert!(text.contains("fn Line.eq(") && !text.contains("fn ProductId("));
    let brand = run("ProductId");
    assert!(
        String::from_utf8_lossy(&brand.stdout).contains("fn ProductId(value: number): ProductId")
    );
    assert!(!run("Unknown").status.success());
    std::fs::write(path, "#[derive(Unknown)] struct Line { gift: boolean }").unwrap();
    let invalid = run("Line");
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
}
