use std::process::Command;

#[test]
fn automatic_migration_is_not_a_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .args(["migrate", "input.ts"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unrecognized subcommand 'migrate'"),
        "{stderr}"
    );
}
