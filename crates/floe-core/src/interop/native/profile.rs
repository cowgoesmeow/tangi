//! Run each ignored test in a separate process: VmHWM is process-wide.
use std::cell::Cell;
use std::fs;
use std::time::Instant;

use crate::build::PackageCompiler;

mod environments;

#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    graph_reads: usize,
    requests: usize,
    declaration_emits: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { graph_reads: 0, requests: 0, declaration_emits: 0 }) };
}

pub(super) fn request(method: &str) {
    let mut counts = COUNTS.get();
    counts.requests += 1;
    counts.declaration_emits += usize::from(method == "emitToString");
    COUNTS.set(counts);
}

pub(super) fn graph_read() {
    let mut counts = COUNTS.get();
    counts.graph_reads += 1;
    COUNTS.set(counts);
}

fn measure(import: &str, expression: impl Fn(usize) -> String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("sdk.ts"),
        "export const base = 1; export function twice(n: number) { return n * 2; }",
    )
    .unwrap();
    let file = root.join("main.fl");
    let source = |n| {
        format!(
            "import trusted {{ {import} }} from \"./sdk\"\nexport let run() -> number = {{ {} }}",
            expression(n)
        )
    };
    let cold = source(0);
    COUNTS.take();
    let start = Instant::now();
    let compiler = PackageCompiler::new(root.into()).in_revision();
    let diagnostics = compiler.check_file(&file, &cold);
    let elapsed = start.elapsed();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    eprintln!(
        "{import} cold_us={} {:?}",
        elapsed.as_micros(),
        COUNTS.take()
    );

    let mut samples = [0; 10];
    for (index, sample) in samples.iter_mut().enumerate() {
        let edit = source(index + 1);
        let start = Instant::now();
        let diagnostics = compiler.check_file(&file, &edit);
        *sample = start.elapsed().as_micros();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }
    samples.sort_unstable();
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let peak = status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .unwrap();
    eprintln!(
        "{import} warm_us={samples:?} totals={:?} {peak}",
        COUNTS.take()
    );
}

#[test]
#[ignore = "manual semantic baseline; no timing thresholds"]
fn profile_direct() {
    measure("twice", |n| format!("twice({n})"));
}

#[test]
#[ignore = "manual semantic baseline; no timing thresholds"]
fn profile_value() {
    measure("base", |n| format!("base + {n}"));
}
