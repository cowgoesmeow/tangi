use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tsrs_api::{Handler, Response, Session, SessionOptions};
use tsrs_vfs::{bundled, osvfs};

#[derive(Clone, Copy)]
pub enum Mode {
    Native,
    Process,
    Reference,
}

pub enum Client {
    Native(Arc<Session>),
    Process {
        child: Child,
        reader: BufReader<ChildStdout>,
        id: u64,
    },
}

impl Client {
    pub fn new(mode: Mode, cwd: &Path) -> Result<Self> {
        match mode {
            Mode::Native => Ok(Self::Native(Session::new(SessionOptions::new(
                cwd.to_str().context("non-UTF8 project path")?.to_owned(),
                bundled::lib_path(),
                Arc::new(bundled::wrap_fs(osvfs::fs())),
                false,
            )))),
            Mode::Process | Mode::Reference => {
                let binary = if matches!(mode, Mode::Reference) {
                    "@typescript/typescript-linux-x64/lib/tsc"
                } else {
                    "@tsrs/linux-x64-gnu/tsrs"
                };
                let mut child = Command::new(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("node_modules")
                        .join(binary),
                )
                .args(["--api", "--async", "--cwd"])
                .arg(cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
                let reader = BufReader::new(child.stdout.take().context("no stdout")?);
                Ok(Self::Process {
                    child,
                    reader,
                    id: 0,
                })
            }
        }
    }

    pub fn pid(&self) -> u32 {
        match self {
            Self::Native(_) => std::process::id(),
            Self::Process { child, .. } => child.id(),
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        match self {
            Self::Native(session) => {
                match session.handle_request(method, &serde_json::to_vec(&params)?)? {
                    Response::Json(text) => Ok(serde_json::from_str(&text)?),
                    Response::Binary(_) => bail!("unexpected binary response to {method}"),
                }
            }
            Self::Process { child, reader, id } => {
                *id += 1;
                let body = serde_json::to_vec(
                    &json!({"jsonrpc":"2.0", "id": *id, "method": method, "params":params}),
                )?;
                let input = child.stdin.as_mut().context("closed stdin")?;
                write!(input, "Content-Length: {}\r\n\r\n", body.len())?;
                input.write_all(&body)?;
                let mut length = None;
                let mut line = String::new();
                loop {
                    line.clear();
                    ensure!(reader.read_line(&mut line)? > 0, "EOF during {method}");
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(size) = line.strip_prefix("Content-Length:") {
                        length = Some(size.trim().parse::<usize>()?);
                    }
                }
                let mut buf = vec![0; length.context("missing Content-Length")?];
                reader.read_exact(&mut buf)?;
                let mut reply: Value = serde_json::from_slice(&buf)?;
                ensure!(reply["id"] == *id, "mismatched reply: {reply}");
                if let Some(error) = reply.get("error") {
                    bail!(
                        "{}",
                        error["message"]
                            .as_str()
                            .context("missing API error message")?
                    );
                }
                Ok(reply.get_mut("result").context("missing result")?.take())
            }
        }
    }

    pub fn release(&mut self, snapshot: u64) -> Result<()> {
        ensure!(
            self.call("release", json!({"snapshot":snapshot}))? == true,
            "release failed"
        );
        Ok(())
    }

    pub fn close(mut self) -> Result<()> {
        match &mut self {
            Self::Native(session) => {
                session.close();
                let error = session
                    .handle_request("createSnapshot", b"{}")
                    .expect_err("closed session accepted a query");
                ensure!(error.to_string().contains("session is closed"), "{error}");
            }
            Self::Process { child, .. } => {
                drop(child.stdin.take());
                ensure!(child.wait()?.success(), "server teardown failed");
            }
        }
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        match self {
            Self::Native(session) => session.close(),
            Self::Process { child, .. } => {
                drop(child.stdin.take());
                let _ = child.wait();
            }
        }
    }
}
