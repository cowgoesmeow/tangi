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
        root.join("main.tg"),
        "import { value } from \"./peer\"\nexport fn get(): number { value() }\n",
    )
    .unwrap();
    let peer = root.join("peer.ts");
    let valid = "export function value(): number { return 1; }";
    fs::write(&peer, valid).unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tangi"));
        cmd.current_dir(root).env_remove("TANGI_SERVICE");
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
    let token = line.strip_prefix("TANGI_SERVICE=").unwrap();
    let run = |op: &str, endpoint: &str| {
        cli()
            .env("TANGI_SERVICE", endpoint)
            .args([op, "main.tg"])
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
    assert!(!root.join(".tangi/main.ts").exists());
    fs::write(peer, valid).unwrap();
    let built = run("build", token);
    assert!(built.status.success(), "{built:?}");
    let output = fs::read(root.join(".tangi/main.ts")).unwrap();
    let (port, _) = token.split_once(':').unwrap();
    #[cfg(unix)]
    {
        fs::create_dir(root.join("nested")).unwrap();
        fs::write(root.join("nested/tangi.jsonc"), r#"{"runtime":"node"}"#).unwrap();
        fs::write(root.join("nested/real.tg"), "export const value = 1").unwrap();
        std::os::unix::fs::symlink("nested/real.tg", root.join("alias.tg")).unwrap();
        let alias = |endpoint| {
            cli()
                .env("TANGI_SERVICE", endpoint)
                .args(["build", "alias.tg"])
                .output()
                .unwrap()
        };
        let standalone = alias("");
        assert!(!standalone.status.success());
        assert_eq!(alias(token).stderr, standalone.stderr);
    }
    reject_other_build(root, token);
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
    assert_eq!(fs::read(root.join(".tangi/main.ts")).unwrap(), output);
}

#[test]
fn service_rediscovers_nearer_ambient_tsconfig_on_addition_and_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let ancestor = tmp.path();
    let root = ancestor.join("package");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(
        ancestor.join("tsconfig.json"),
        r#"{"compilerOptions":{"lib":["es2022","dom"],"types":[]}}"#,
    )
    .unwrap();
    fs::write(
        root.join("main.tg"),
        "export fn title(): string { document.title }\n",
    )
    .unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tangi"));
        cmd.current_dir(&root).env_remove("TANGI_SERVICE");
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
    let token = line.strip_prefix("TANGI_SERVICE=").unwrap();
    let run = |endpoint: &str| {
        cli()
            .env("TANGI_SERVICE", endpoint)
            .args(["check", "main.tg"])
            .output()
            .unwrap()
    };
    for (revision, succeeds) in [(0, true), (1, false), (2, true)] {
        match revision {
            1 => fs::write(
                root.join("tsconfig.json"),
                r#"{"compilerOptions":{"lib":["es2022"],"types":[]}}"#,
            )
            .unwrap(),
            2 => fs::remove_file(root.join("tsconfig.json")).unwrap(),
            _ => {}
        }
        let warm = run(token);
        let standalone = run("");
        assert_eq!(warm.status.success(), succeeds, "{warm:?}");
        assert_eq!(warm.status.code(), standalone.status.code());
        assert_eq!(warm.stdout, standalone.stdout);
        assert_eq!(warm.stderr, standalone.stderr);
    }
}

#[test]
fn service_preserves_once_per_package_configuration_precedence_warnings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir_all(root.join("src/nested")).unwrap();
    fs::write(root.join("main.tg"), "export const root = 3\n").unwrap();
    fs::write(root.join("src/main.tg"), "export const main = 1\n").unwrap();
    fs::write(root.join("src/nested/peer.tg"), "export const peer = 2\n").unwrap();
    fs::write(root.join("tangi.jsonc"), "ignored").unwrap();
    fs::write(
        root.join("tangi.config.tg"),
        "import { defineConfig } from \"tangi/config\"\nconst config = defineConfig({ runtime: \"es\" })\nexport default config\n",
    )
    .unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tangi"));
        cmd.current_dir(root).env_remove("TANGI_SERVICE");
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
    let token = line.strip_prefix("TANGI_SERVICE=").unwrap();
    let mut expected = Vec::new();
    for revision in 0..3 {
        if revision == 2 {
            fs::remove_file(root.join("tangi.jsonc")).unwrap();
        }
        for op in ["check", "build"] {
            for (path, modules) in [("src", 2), (".", 3)] {
                let standalone = cli().args([op, path]).output().unwrap();
                let warm = cli()
                    .env("TANGI_SERVICE", token)
                    .args([op, path])
                    .output()
                    .unwrap();
                assert!(standalone.status.success(), "{standalone:?}");
                assert!(warm.status.success(), "{warm:?}");
                assert_eq!(warm.stdout, standalone.stdout);
                assert_eq!(warm.stderr, standalone.stderr);
                let stderr = String::from_utf8_lossy(&warm.stderr);
                assert_eq!(
                    stderr.matches("ignoring").count(),
                    usize::from(revision < 2)
                );
                expected.push(format!(
                    "Served {modules} module(s), resumed package: {}",
                    !expected.is_empty()
                ));
            }
        }
    }
    let log = BufReader::new(server.0.stderr.take().unwrap()).lines();
    drop(server);
    let entries: Vec<_> = log.map(Result::unwrap).collect();
    assert_eq!(entries, expected);
}

// A different local build may have the same version and know the token.
fn reject_other_build(root: &std::path::Path, token: &str) {
    use std::io::{Read, Write};
    let (port, secret) = token.split_once(':').unwrap();
    let mut socket = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    socket.write_all(&secret.as_bytes()[..32]).unwrap();
    let mut proof = [0; 32];
    socket.read_exact(&mut proof).unwrap();
    let hello = serde_json::json!([0, root.canonicalize().unwrap()]);
    socket
        .write_all(format!("{hello}\n[\"main.tg\",false]\n").as_bytes())
        .unwrap();
    let _ = socket.shutdown(std::net::Shutdown::Write);
    let mut response = Vec::new();
    let _ = socket.read_to_end(&mut response);
    assert!(response.is_empty());
}
