use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn service_rechecks_changed_inputs_and_falls_back_after_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(
        root.join("main.fl"),
        "import { value } from \"./peer\"\nexport let get() -> number = { value() }\n",
    )
    .unwrap();
    let peer = root.join("peer.ts");
    let valid = "export function value(): number { return 1; }";
    fs::write(&peer, valid).unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_floe"));
        cmd.current_dir(root).env_remove("FLOE_SERVICE");
        cmd
    };
    let mut server = Server(
        cli()
            .arg("serve")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let line = BufReader::new(server.0.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    let token = line.strip_prefix("FLOE_SERVICE=").unwrap();
    let run = |op: &str, endpoint: &str| {
        cli()
            .env("FLOE_SERVICE", endpoint)
            .args([op, "main.fl"])
            .output()
            .unwrap()
    };
    let first = run("check", token);
    assert!(first.status.success(), "{first:?}");
    fs::write(&peer, "export function value(): string { return 'bad'; }").unwrap();
    let failed = run("check", token);
    assert!(!failed.status.success());
    assert_eq!(failed.stderr, run("check", "").stderr);
    assert!(!run("build", token).status.success());
    assert!(!root.join(".floe/main.ts").exists());
    fs::write(peer, valid).unwrap();
    let built = run("build", token);
    assert!(built.status.success(), "{built:?}");
    let output = fs::read(root.join(".floe/main.ts")).unwrap();
    let (port, _) = token.split_once(':').unwrap();
    assert!(
        run("check", &format!("{port}:{}", "0".repeat(64)))
            .status
            .success()
    );
    let log = BufReader::new(server.0.stderr.take().unwrap()).lines();
    drop(server);
    let entries: Vec<_> = log.map(Result::unwrap).collect();
    assert_eq!(
        entries
            .iter()
            .filter(|s| s.contains("resumed package: true"))
            .count(),
        3,
        "{entries:?}"
    );
    assert!(run("build", token).status.success());
    assert_eq!(fs::read(root.join(".floe/main.ts")).unwrap(), output);
}
