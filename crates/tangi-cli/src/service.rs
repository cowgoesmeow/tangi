//! One opt-in, read-only compiler worker. Discovery, diagnostic rendering and
//! publication stay local, so a dropped connection can retry safely.
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use tangi_core::build::{CacheStore, CompiledFile, PackageCompiler};

use crate::{current_working_dir, read_fl_file, source_project};

const HANDSHAKE: Duration = Duration::from_millis(300);
const REQUEST: Duration = Duration::from_secs(30);

type Channel = BufReader<TcpStream>;

fn channel(stream: TcpStream) -> Result<Channel> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HANDSHAKE))?;
    stream.set_write_timeout(Some(REQUEST))?;
    Ok(BufReader::new(stream))
}

// Neither side discloses the other's proof. In particular a process that
// later binds a recycled port cannot supply generated code to a stale client.
fn authenticate(stream: &mut Channel, expected: &[u8]) -> Result<()> {
    let mut proof = [0; 32];
    stream.read_exact(&mut proof)?;
    ensure!(proof == expected, "compiler session mismatch");
    stream.get_mut().set_read_timeout(Some(REQUEST))?;
    Ok(())
}

pub(super) struct Client {
    stream: Channel,
    directories: HashSet<PathBuf>,
    seen_packages: HashSet<PathBuf>,
}

impl Client {
    pub fn connect(one_shot: bool) -> Option<Self> {
        if !one_shot || tangi_core::timings::enabled() {
            return None;
        }
        let address = std::env::var("TANGI_SERVICE").ok()?;
        let (port, secret) = address.split_once(':')?;
        if secret.len() != 64 || !secret.is_ascii() {
            return None;
        }
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse::<u16>().ok()?));
        let mut stream = channel(TcpStream::connect_timeout(&addr, HANDSHAKE).ok()?).ok()?;
        let (token, proof) = secret.as_bytes().split_at(32);
        stream.get_mut().write_all(token).ok()?;
        authenticate(&mut stream, proof).ok()?;
        let mut hello = serde_json::to_vec(&(
            CacheStore::compiler_fingerprint()?,
            current_working_dir().ok()?,
        ))
        .ok()?;
        hello.push(b'\n');
        stream.get_mut().write_all(&hello).ok()?;
        Some(Self {
            stream,
            directories: HashSet::new(),
            seen_packages: HashSet::new(),
        })
    }

    fn compile(
        &mut self,
        file: &Path,
        build: bool,
        warned_configs: &mut HashSet<PathBuf>,
    ) -> Result<CompiledFile> {
        let mut message = serde_json::to_vec(&(file, build))?;
        message.push(b'\n');
        self.stream.get_mut().write_all(&message)?;
        message.clear();
        self.stream.read_until(b'\n', &mut message)?;
        let output = serde_json::from_slice(&message)?;
        // Rendering remains client-owned. Match standalone precedence warnings
        // without initializing an otherwise unused local compiler.
        let source = if build {
            file.canonicalize()?
        } else {
            file.to_owned()
        };
        if let Some(directory) = source.parent()
            && self.directories.insert(directory.to_owned())
        {
            let package = source_project(&source);
            if self.seen_packages.insert(package.clone())
                && let Ok(Some(config)) = tangi_core::environment::Config::load(&package)
                && warned_configs.insert(config.path.clone())
            {
                crate::env::warn_if_shadowed(&config.path);
            }
        }
        Ok(output)
    }
}

pub(super) fn request(
    client: &mut Option<Client>,
    file: &Path,
    build: bool,
    warned_configs: &mut HashSet<PathBuf>,
) -> Option<CompiledFile> {
    if let Ok(output) = client.as_mut()?.compile(file, build, warned_configs) {
        Some(output)
    } else {
        *client = None;
        None
    }
}

#[derive(Default)]
struct Worker {
    package: Option<(PathBuf, PackageCompiler)>,
    response: Vec<u8>,
}

impl Worker {
    fn write_response(&mut self, stream: &mut impl Write, result: &CompiledFile) -> Result<()> {
        // Reuse ordinary responses, but do not retain a source-sized peak from
        // an unusually large module across client revisions.
        const MAX_RETAINED_RESPONSE: usize = 64 * 1024;
        let mut response = std::mem::take(&mut self.response);
        response.clear();
        serde_json::to_writer(&mut response, result)?;
        response.push(b'\n');
        stream.write_all(&response)?;
        if response.capacity() <= MAX_RETAINED_RESPONSE {
            self.response = response;
        }
        Ok(())
    }

    fn handle(&mut self, stream: TcpStream, secret: &str, cwd: &Path) -> Result<()> {
        let mut stream = channel(stream)?;
        let (token, proof) = secret.as_bytes().split_at(32);
        authenticate(&mut stream, token)?;
        stream.get_mut().write_all(proof)?;
        let mut line = String::new();
        stream.read_line(&mut line)?;
        let (identity, root): (u64, PathBuf) = serde_json::from_str(&line)?;
        ensure!(
            Some(identity) == CacheStore::compiler_fingerprint()
                && root == cwd
                && current_working_dir()? == root,
            "different project or compiler"
        );
        let mut files = 0;
        let mut resumed = false;
        // Discovery is stable within one client invocation, not across revisions.
        // Sibling modules need not canonicalize and probe the same ancestors.
        let mut directory_package: Option<(PathBuf, PathBuf)> = None;
        loop {
            line.clear();
            if stream.read_line(&mut line)? == 0 {
                eprintln!("Served {files} module(s), resumed package: {resumed}");
                return Ok(());
            }
            let (path, build): (PathBuf, bool) = serde_json::from_str(&line)?;
            let canonical = path.canonicalize()?;
            ensure!(
                path.extension().is_some_and(|ext| ext == "tg")
                    && canonical.starts_with(cwd)
                    && path.is_file(),
                "outside project"
            );
            let source = if build { &canonical } else { &path };
            let directory = source.parent().context("missing source directory")?;
            let package = match &directory_package {
                Some((previous, package)) if previous == directory => package.clone(),
                _ => {
                    let package = source_project(source);
                    directory_package = Some((directory.to_owned(), package.clone()));
                    package
                }
            };
            if self
                .package
                .as_ref()
                .is_none_or(|(root, _)| *root != package)
            {
                self.package = Some((package.clone(), PackageCompiler::new(package).in_revision()));
            } else if files == 0
                && let Some((root, previous)) = self.package.take()
            {
                resumed = true;
                self.package = Some((root, previous.next_revision()));
            }
            files += 1;
            let (_, compiler) = self.package.as_ref().context("missing compiler")?;
            let source = read_fl_file(&path)?;
            let result = if build {
                compiler.compile_file(&path, source)
            } else {
                CompiledFile {
                    diagnostics: compiler.check_file(&path, &source),
                    source_path: path,
                    source,
                    dependencies: Default::default(),
                    code: String::new(),
                    declaration_code: None,
                    has_jsx: false,
                }
            };
            self.write_response(stream.get_mut(), &result)?;
        }
    }
}

pub(super) fn serve() -> Result<()> {
    let cwd = current_working_dir()?;
    // Capture before publishing the endpoint: an upgrade can replace this path.
    CacheStore::compiler_fingerprint().context("cannot identify compiler executable")?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("session key: {error}"))?;
    let key = bytes
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            use std::fmt::Write;
            let _ = write!(text, "{byte:02x}");
            text
        });
    println!("TANGI_SERVICE={}:{key}", listener.local_addr()?.port());
    let mut worker = Worker::default();
    for incoming in listener.incoming() {
        // Bad handshakes and cancelled requests belong to one client only.
        let _ = worker.handle(incoming?, &key, &cwd);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_discards_large_response_then_reuses_small_response() {
        let mut worker = Worker::default();
        let mut result = CompiledFile {
            source_path: PathBuf::from("main.tg"),
            source: "x".repeat(128 * 1024),
            dependencies: Default::default(),
            code: String::new(),
            declaration_code: None,
            diagnostics: Vec::new(),
            has_jsx: false,
        };
        let mut output = Vec::new();
        worker.write_response(&mut output, &result).unwrap();
        let decoded: CompiledFile = serde_json::from_slice(&output).unwrap();
        assert_eq!(decoded.source, result.source);
        assert_eq!(output.last(), Some(&b'\n'));
        assert_eq!(worker.response.capacity(), 0);

        result.source = "export fn value(): number { 1 }\n".to_owned();
        output.clear();
        worker.write_response(&mut output, &result).unwrap();
        let decoded: CompiledFile = serde_json::from_slice(&output).unwrap();
        assert_eq!(decoded.source, result.source);
        assert_eq!(output.last(), Some(&b'\n'));
        let buffer = worker.response.as_ptr();
        let capacity = worker.response.capacity();
        assert!(capacity > 0 && capacity <= 64 * 1024);
        output.clear();
        worker.write_response(&mut output, &result).unwrap();
        assert_eq!(worker.response.as_ptr(), buffer);
        assert_eq!(worker.response.capacity(), capacity);
        let decoded: CompiledFile = serde_json::from_slice(&output).unwrap();
        assert_eq!(decoded.source, result.source);
    }

    #[test]
    #[ignore = "small-input cold/warm profiling; run explicitly with --nocapture"]
    fn profile_cold_and_warm_checks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        let source = "export fn value(): number { 1 }\n";
        let paths: Vec<_> = (0..8)
            .map(|index| {
                let path = root.join(format!("module{index}.tg"));
                std::fs::write(&path, source).unwrap();
                path
            })
            .collect();
        let start = std::time::Instant::now();
        let compiler = PackageCompiler::new(root.to_owned()).in_revision();
        for path in &paths {
            assert!(compiler.check_file(path, source).is_empty());
        }
        let cold = start.elapsed();
        let start = std::time::Instant::now();
        let compiler = compiler.next_revision();
        for path in &paths {
            assert!(compiler.check_file(path, source).is_empty());
        }
        eprintln!(
            "8 small modules: cold check {cold:?}; warm check {:?}",
            start.elapsed()
        );
    }
}
