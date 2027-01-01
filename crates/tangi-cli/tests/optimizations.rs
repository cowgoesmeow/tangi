use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const SOURCE: &str = r#"
#[inline]
fn identity(n: number): number { n }
#[inline]
fn arithmetic(n: number): number { (n + 1) * 2 }
#[inline]
fn duplicate(n: number): number { n + n }
#[inline]
fn constant(): number { 42 }
fn combine(a: number, b: number): number { a + b }
fn difference(a: number, b: number): number { a - b }
export fn ordered(tick: (number) -> number): number {
    difference(b: tick(1), a: tick(2))
}
export fn main(tick: (number) -> number): number {
    arithmetic(20) + identity(tick(1)) + duplicate(tick(2)) + constant()
}
export fn shadow(identity: (number) -> number): number { identity(2) }
export fn partial(tick: (number) -> number): number {
    const apply = combine(_, tick(2))
    apply(tick(1))
}
export fn eager(xs: Array<number>, mapper: (number) -> number, predicate: (number) -> boolean): Array<number> {
    xs |> Array.map(mapper) |> Array.filter(predicate)
}
export fn dense(): Array<number> {
    [1, 2, 3] |> Array.map((n) => n + 1) |> Array.map((n) => n * n)
}
export fn directDense(): Array<number> {
    Array.map(Array.map([1, 2, 3], (n) => n + 1), (n) => n * n)
}
"#;

fn build(root: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
        .current_dir(root)
        .args(["build", "main.tg"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn optimization_modes_preserve_effects_shadowing_eager_order_and_required_lowering() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.tg"), SOURCE).unwrap();
    for disabled in [false, true] {
        let mut args = vec!["--emit-stdout", "--explain-optimizations"];
        if disabled {
            args.push("--no-optimize");
        }
        let built = build(dir.path(), &args);
        let stderr = String::from_utf8(built.stderr).unwrap();
        assert!(
            stderr.contains(if disabled {
                "OPTIMIZATION_DISABLED"
            } else {
                "TRIVIAL_PRIMITIVE_CALL"
            }),
            "{stderr}"
        );
        assert!(stderr.contains("EAGER_ARRAY_OBSERVABILITY"), "{stderr}");
        assert_eq!(
            stderr.contains("DENSE_PRIMITIVE_MAP_CHAIN"),
            !disabled,
            "{stderr}"
        );
        let code = String::from_utf8(built.stdout).unwrap();
        // Observe actual emitted call removal, not only explanation records.
        assert_eq!(code.contains("arithmetic(20)"), disabled, "{code}");
        assert_eq!(code.contains("$tangiMapped"), !disabled, "{code}");
        let driver = r#"
const order: number[] = [];
const result = ordered(n => { order.push(n); return n; });
if (result !== 1 || order.join() !== "1,2") throw Error("changed named argument order");
const trace: string[] = [];
const total = main(n => { trace.push(`t${n}`); return n; });
const shadowed = shadow(n => n * 10);
const delayed = partial(n => { trace.push(`d${n}`); return n; });
const filtered = eager([1, 2], n => { trace.push(`m${n}`); return n + 1; }, n => { trace.push(`p${n}`); return n > 2; });
const sparseTrace: string[] = [];
const holes: number[] = [];
holes.length = 3;
holes[1] = 2;
const sparse = eager(holes, n => { sparseTrace.push(`m${n}`); return n + 1; }, n => { sparseTrace.push(`p${n}`); return true; });
const failedTrace: string[] = [];
try { eager([1, 2], n => { failedTrace.push(`m${n}`); if (n === 2) throw Error("map failed"); return n; }, n => { failedTrace.push(`p${n}`); return true; }); } catch {}
let caught = "";
try { main(() => { throw new Error("stop"); }); } catch (error) { caught = (error as Error).message; }
console.log(JSON.stringify({ total, shadowed, delayed, filtered, trace, caught, dense: dense(), direct: directDense(), sparse, sparseTrace, failedTrace }));
"#;
        let output_path = dir.path().join("generated.ts");
        fs::write(&output_path, format!("{code}\n{driver}")).unwrap();
        let runtime = Command::new("bun")
            .arg(output_path)
            .output()
            .expect("Bun runtime required");
        assert!(
            runtime.status.success(),
            "{}",
            String::from_utf8_lossy(&runtime.stderr)
        );
        let observed: serde_json::Value = serde_json::from_slice(&runtime.stdout).unwrap();
        assert_eq!(
            observed,
            serde_json::json!({
                "total": 89, "shadowed": 20, "delayed": 3, "filtered": [3],
                "dense": [4, 9, 16], "direct": [4, 9, 16],
                "sparse": [3], "sparseTrace": ["m2", "p3"], "failedTrace": ["m1", "m2"],
                "trace": ["t1", "t2", "d2", "d1", "m1", "m2", "p2", "p3"], "caught": "stop"
            })
        );
    }
}

#[test]
fn json_reports_are_source_located_and_do_not_reuse_wrong_mode_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.tg"), SOURCE).unwrap();
    let output = build(
        dir.path(),
        &[
            "--out-dir",
            "generated",
            "--explain-optimizations",
            "--json",
        ],
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["version"], 1);
    let decisions = report["decisions"].as_array().unwrap();
    let arithmetic = decisions
        .iter()
        .find(|d| {
            d["decision"] == "applied" && d["start"] == SOURCE.find("arithmetic(20)").unwrap()
        })
        .unwrap();
    assert_eq!(arithmetic["optimization"], "inline");
    assert_eq!(arithmetic["reason"], "TRIVIAL_PRIMITIVE_CALL");
    assert!(arithmetic["line"].as_u64().unwrap() > 1);
    assert!(arithmetic["column"].as_u64().unwrap() > 1);
    assert!(arithmetic["file"].as_str().unwrap().ends_with("main.tg"));
    let optimized = fs::read_to_string(dir.path().join("generated/main.ts")).unwrap();
    assert!(!optimized.contains("arithmetic(20)"));

    let output = build(
        dir.path(),
        &[
            "--out-dir",
            "generated",
            "--no-optimize",
            "--explain-optimizations",
            "--json",
        ],
    );
    let disabled: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        disabled["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["decision"] == "skipped")
    );
    assert!(
        fs::read_to_string(dir.path().join("generated/main.ts"))
            .unwrap()
            .contains("arithmetic(20)")
    );

    build(dir.path(), &["--out-dir", "generated"]);
    assert_eq!(
        fs::read_to_string(dir.path().join("generated/main.ts")).unwrap(),
        optimized
    );
}

#[test]
fn json_requires_explanations_and_cannot_mix_with_emitted_source() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["--json"],
        vec!["--json", "--explain-optimizations", "--emit-stdout"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(dir.path())
            .args(["build", "main.tg"])
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn optimization_modes_preserve_optional_own_keys_and_spread_getter_order() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.tg"),
        r#"
export struct User { name: string, nick: Option<string>, constructor: Option<string> }
export struct OptionalFirst { nick: Option<string>, name: string }
export struct Ordered { name: string, extra: number }
export fn copy(user: User): User { User { ...user } }
export fn rename(user: User): User { User { ...user, name: "Grace" } }
export fn clear(user: OptionalFirst): OptionalFirst { OptionalFirst { ...user, nick: None } }
export fn ordered_record(source: Ordered, update: () -> number): Ordered {
    Ordered { ...source, extra: try { update() } catch { 0 } }
}
export fn ordered_object(source: Ordered, update: () -> number) {
    { ...source, extra: try { update() } catch { 0 } }
}
"#,
    )
    .unwrap();
    let mut observations = Vec::new();
    for disabled in [false, true] {
        let args = if disabled {
            vec!["--emit-stdout", "--no-optimize"]
        } else {
            vec!["--emit-stdout"]
        };
        let code = String::from_utf8(build(dir.path(), &args).stdout).unwrap();
        let driver = r#"
const own = (value: object, key: string) => Object.prototype.hasOwnProperty.call(value, key);
const absent = { name: "Ada" };
const explicit = { name: "Ada", nick: undefined };
for (const input of [absent, explicit]) {
    for (const result of [copy(input), rename(input)]) {
        if (own(result, "nick") || own(result, "constructor")) throw Error("materialized absent Option");
    }
}
if (own(clear({ name: "Ada", nick: "A" }), "nick")) throw Error("optional first override retained");
let reads = 0;
const constructed = User({ name: "Ada", get nick() { return ++reads === 1 ? "A" : undefined; } });
if (reads !== 1 || constructed.nick !== "A") throw Error("optional getter read more than once");
let absentReads = 0;
const constructedAbsent = User({ name: "Ada", get nick() { absentReads++; return undefined; } });
if (absentReads !== 1 || own(constructedAbsent, "nick")) throw Error("undefined Option getter semantics");
const inherited = User(Object.create({ name: "Ada", nick: "inherited", constructor: "inherited" }));
if (own(inherited, "nick") || own(inherited, "constructor")) throw Error("copied inherited Option");
const traces: string[][] = [];
for (const construct of [ordered_record, ordered_object]) {
    const trace: string[] = [];
    let current = "before";
    const source = {
        get name() { trace.push("name"); return current; },
        get extra() { trace.push("extra"); return 1; },
        get discarded() { trace.push("discarded"); return 2; },
    };
    const result = construct(source, () => { trace.push("update"); current = "after"; return 3; });
    if (result.name !== "before" || result.extra !== 3) throw Error("spread read after try");
    if (trace.join() !== "name,extra,discarded,update") throw Error(`spread order: ${trace}`);
    const failed: string[] = [];
    try {
        construct({ get name() { failed.push("getter"); throw Error("stop"); }, extra: 1 },
            () => { failed.push("update"); return 3; });
        throw Error("getter did not throw");
    } catch (error) {
        if ((error as Error).message !== "stop") throw error;
    }
    if (failed.join() !== "getter") throw Error("try ran before throwing getter");
    traces.push(trace);
}
console.log(JSON.stringify({ reads, traces }));
"#;
        let output_path = dir.path().join("generated.ts");
        fs::write(&output_path, format!("{code}\n{driver}")).unwrap();
        let runtime = Command::new("bun").arg(output_path).output().unwrap();
        assert!(
            runtime.status.success(),
            "{}",
            String::from_utf8_lossy(&runtime.stderr)
        );
        observations.push(serde_json::from_slice::<serde_json::Value>(&runtime.stdout).unwrap());
    }
    assert_eq!(observations[0], observations[1]);
}
