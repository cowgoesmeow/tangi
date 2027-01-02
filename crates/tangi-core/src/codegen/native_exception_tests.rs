use super::emit_typed;
use crate::checker::Checker;
use crate::diagnostic::Severity;
use crate::parser::Parser;

#[test]
fn native_exceptions_preserve_identity_cleanup_and_async_timing() {
    let source = r#"
export const moduleValue = try { 3 } catch { 4 } finally { () }
export fn toss(value: unknown): never { throw value }
export fn recover(value: unknown): unknown { try { toss(value) } catch (caught) { caught } }
export fn ignore(): number { try { throw "ignored" } catch { 42 } }
export fn unreachableTail(): number { try { throw "stop"
    "not a number" } catch { 7 } }
export fn propagate(result: Result<number, string>, cleanup: () -> (), caught: () -> ()): Result<number, string> {
    const value = try { result? } catch { caught()
        0 } finally { cleanup() }
    Ok(value)
}
export async fn awaited(promise: Promise<number>, cleanup: () -> ()): number {
    try { promise.await } finally { cleanup() }
}
export async fn catchAwait(promise: Promise<number>): number {
    try { promise.await } catch { 19 }
}
export fn promised(promise: Promise<number>, cleanup: () -> ()): Promise<number> {
    try { promise } finally { cleanup() }
}
export async fn immediate(cleanup: () -> ()): number {
    try { 5 } finally { cleanup() }
}
export async fn publish(pending: Promise<number>, mark: (string) -> ()): () {
    try { pending.await } finally { mark("cleanup") }
    mark("published")
}
"#;
    let program = Parser::new(source).parse_program().unwrap();
    let diagnostics = Checker::new().check(&program);
    assert!(
        !diagnostics.iter().any(|d| d.severity == Severity::Error),
        "{diagnostics:?}"
    );
    let output = emit_typed(source);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("native-exceptions.ts");
    std::fs::write(&file, format!(r#"{output}
const identity = {{ marker: true }};
if (moduleValue !== 3) throw Error('module try');
if (recover(identity) !== identity) throw Error('exception identity changed');
if (ignore() !== 42 || unreachableTail() !== 7) throw Error('catch value');
let cleaned = 0;
let caught = 0;
const failure = {{ ok: false as const, error: 'failed' }};
if (propagate(failure, () => {{ cleaned++; }}, () => {{ caught++; }}) !== failure) throw Error('propagation identity');
if (cleaned !== 1 || caught !== 0) throw Error('return was caught or cleanup skipped');
const success = propagate({{ ok: true as const, value: 9 }}, () => {{ cleaned++; }}, () => {{ caught++; }});
if (!success.ok || success.value !== 9 || Number(cleaned) !== 2 || Number(caught) !== 0) throw Error('successful try');
const promise = Promise.resolve(8);
let promisedClean = false;
if (promised(promise, () => {{ promisedClean = true; }}) !== promise || !promisedClean) throw Error('promise assimilation or delayed cleanup');
let immediateClean = false;
const immediateValue = immediate(() => {{ immediateClean = true; }});
if (!immediateClean || await immediateValue !== 5) throw Error('spurious suspension');
let awaitedClean = false;
const awaitedValue = awaited(Promise.resolve(12), () => {{ awaitedClean = true; }});
if (awaitedClean) throw Error('cleanup ran before await');
if (await awaitedValue !== 12 || !awaitedClean) throw Error('await cleanup');
let rejectedClean = false;
try {{ await awaited(Promise.reject(identity), () => {{ rejectedClean = true; }}); throw Error('missing rejection'); }}
catch (error) {{ if (error !== identity || !rejectedClean) throw Error('rejection identity or cleanup'); }}
if (await catchAwait(Promise.reject(identity)) !== 19) throw Error('await rejection not caught');
const order: string[] = [];
const job = publish(Promise.resolve(1), step => {{ order.push(step); }});
queueMicrotask(() => order.push("replacement"));
await job;
if (order.join() !== "cleanup,published,replacement") throw Error(order.join());
const rejected: string[] = [];
try {{ await publish(Promise.reject(identity), step => {{ rejected.push(step); }}); }}
catch (error) {{ if (error !== identity) throw error; }}
if (rejected.join() !== "cleanup") throw Error(rejected.join());
"#)).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = std::process::Command::new("bun")
        .arg(tsc)
        .args([
            "--noEmit",
            "--strict",
            "--skipLibCheck",
            "--target",
            "es2022",
            "--module",
            "esnext",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{output}\n{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let run = std::process::Command::new("bun")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{output}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn native_exception_diagnostics_and_formatter() {
    for source in [
        "fn invalid(): number { try { 1 } finally { throw 2 } }",
        "fn invalid(value: Result<number, string>): Result<number, string> { try { value } finally { value? } }",
    ] {
        let program = Parser::new(source).parse_program().unwrap();
        let diagnostics = Checker::new().check(&program);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("unsafe exit from `finally`")),
            "{diagnostics:?}"
        );
    }
    let program =
        Parser::new("fn invalid(): number { try { throw 1 } catch (error) { error.message } }")
            .parse_program()
            .unwrap();
    let diagnostics = Checker::new().check(&program);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error && d.message.contains("unknown")),
        "{diagnostics:?}"
    );
    let program = Parser::new("fn bypass(): Result<number, string> { throw \"native\" }")
        .parse_program()
        .unwrap();
    assert!(
        Checker::new()
            .check(&program)
            .iter()
            .any(|d| d.message.contains("bypasses"))
    );
    let program = Parser::new(
        "fn handled(): Result<number, string> { try { throw \"native\" } catch { Ok(1) } }",
    )
    .parse_program()
    .unwrap();
    assert!(
        !Checker::new()
            .check(&program)
            .iter()
            .any(|d| d.message.contains("bypasses"))
    );
    let program = Parser::new("fn cleanup(): number { try { 1 } finally { const deferred = () => throw 1\ntry { throw 2 } catch { () } } }").parse_program().unwrap();
    assert!(
        !Checker::new()
            .check(&program)
            .iter()
            .any(|d| d.message.contains("unsafe exit")),
        "locally handled and deferred exceptions do not leave finally"
    );
    assert!(Parser::new("try { 1 }").parse_program().is_err());
    let source = "fn value(): number {try{throw 1}catch(error){2}finally{()}}";
    let formatted = crate::formatter::format(source).unwrap();
    assert!(formatted.contains("catch (error)"), "{formatted}");
    assert_eq!(
        crate::formatter::format(&formatted).as_deref(),
        Some(formatted.as_str())
    );
}
