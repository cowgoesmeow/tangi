use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect(&path, files)?;
        } else if entry.file_type()?.is_file()
            && matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("lua" | "scm")
            )
        {
            files.push(path);
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let target = env::var("TARGET")?;
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?);
    let parser = if target.contains("windows") {
        "tangi.dll"
    } else {
        "tangi.so"
    };
    let src = Path::new("../../editors/tree-sitter-tangi/src");
    println!("cargo:rerun-if-changed={}", src.display());
    let compiler = match target.as_str() {
        "x86_64-pc-windows-gnu" => "x86_64-w64-mingw32-gcc",
        "aarch64-unknown-linux-gnu" if env::var("HOST")? != target => "aarch64-linux-gnu-gcc",
        _ => "cc",
    };
    let target_cc = format!("CC_{}", target.replace('-', "_"));
    println!("cargo:rerun-if-env-changed={target_cc}");
    println!("cargo:rerun-if-env-changed=CC");
    let native = env::var("HOST")? == target;
    let mut cc = Command::new(
        env::var_os(target_cc)
            .or_else(|| native.then(|| env::var_os("CC")).flatten())
            .unwrap_or_else(|| compiler.into()),
    );
    cc.args(["-O2", "-shared", "-fPIC"]);
    if target.ends_with("windows-gnu") {
        cc.arg("-Wl,--no-insert-timestamp");
    }
    if !cc
        .arg("-I")
        .arg(src)
        .arg(src.join("parser.c"))
        .arg("-o")
        .arg(out.join(parser))
        .status()?
        .success()
    {
        return Err("failed to compile the Tangi Neovim parser".into());
    }
    // Installation checks verify bytes, not whether the editor can load them.
    // Refuse to package a host parser accidentally emitted by a cross compiler.
    let bytes = fs::read(out.join(parser))?;
    let valid = match target.as_str() {
        "aarch64-unknown-linux-gnu" | "x86_64-unknown-linux-gnu" => {
            let machine = if target.starts_with("aarch64") {
                183
            } else {
                62
            };
            bytes.starts_with(b"\x7fELF\x02\x01") && bytes.get(18..20) == Some(&[machine, 0])
        }
        "x86_64-pc-windows-gnu" => {
            let offset = u32::from_le_bytes(bytes[60..64].try_into()?) as usize;
            bytes.starts_with(b"MZ") && bytes.get(offset..offset + 6) == Some(b"PE\0\0\x64\x86")
        }
        _ => true,
    };
    if !valid {
        return Err(format!("Neovim parser does not match {target}").into());
    }

    let runtime = Path::new("../../editors/neovim");
    let mut files = Vec::new();
    for dir in ["lua", "plugin", "ftdetect", "queries"] {
        let path = runtime.join(dir);
        println!("cargo:rerun-if-changed={}", path.display());
        collect(&path, &mut files)?;
    }
    files.sort();
    let mut bundle = fs::File::create(out.join("neovim.rs"))?;
    writeln!(
        bundle,
        "&[(\"parser/{parser}\", include_bytes!({:?}) as &[u8]),",
        out.join(parser)
    )?;
    for path in files {
        let name = path
            .strip_prefix(runtime)?
            .to_str()
            .ok_or("invalid runtime filename")?
            .replace('\\', "/");
        writeln!(
            bundle,
            "({name:?}, include_bytes!({:?})),",
            path.canonicalize()?
        )?;
    }
    writeln!(bundle, "]")?;
    Ok(())
}
