#![cfg(feature = "native")]

use tangi_core::build::PackageCompiler;

#[test]
fn contracts_guard_all_normal_exits_without_repeating_the_body() {
    let source = r#"
export fn checked(value: number, observe: (number) -> boolean, body: () -> number): number
    requires observe(1)
    invariant observe(2)
    ensures observe(result)
{ const value = 99
  const result = 100
  body() }
export async fn asynchronous(body: () -> Promise<number>): number
    ensures result > 0
{ body().await }
export fn propagated(value: Option<number>, observe: (Option<number>) -> boolean): Option<number>
    ensures observe(result)
{ Some(value?) }
export fn implication(n: number, ready: boolean, probe: () -> boolean): boolean {
    n > 10 || ready implies probe()
}
export fn rejected(body: () -> number): number requires false { body() }
export fn bad_exit(value: number): number ensures result > 0 { value }
export fn invariant_exit(observe: () -> boolean): number invariant observe() { 1 }
export fn hygiene(result: number, globalThis: number, $projection0: number): number
    ensures result == globalThis + $projection0
{ globalThis + $projection0 }
struct Counter { value: number }
impl Counter {
    fn checked(self): number requires self.value > 0 ensures result > self.value { self.value }
}
export fn method(value: number): number { Counter { value }.checked() }
"#;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("producer.tg");
    std::fs::write(&path, source).unwrap();
    let compiler = PackageCompiler::new(root.path().to_owned()).in_revision();
    let output = compiler.compile_file(&path, source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    std::fs::write(root.path().join("producer.ts"), &output.code).unwrap();
    std::fs::write(root.path().join("run.ts"), r#"
import { checked, asynchronous, propagated, rejected, bad_exit, invariant_exit, hygiene, method, implication } from './producer.ts';
const events: number[] = [];
if (!implication(9, false, () => { throw Error('evaluated a false antecedent'); })) throw Error('vacuous implication');
if (implication(11, false, () => false) || implication(0, true, () => false)) throw Error('missed true antecedent');
let bodies = 0;
const observe = (value: number) => { events.push(value); return true; };
if (checked(5, observe, () => { bodies++; return 7; }) !== 7) throw Error('return value');
if (bodies !== 1 || events.join() !== '1,2,2,7') throw Error('guard order or repeated execution');
function fails(call: () => unknown, message: string) {
  try { call(); } catch (error) {
    if (error instanceof Error && error.message.includes(message)) return;
    throw error;
  }
  throw Error('missing ' + message);
}
fails(() => rejected(() => { bodies++; return 1; }), 'requires');
if (bodies !== 1) throw Error('body ran after failed entry guard');
fails(() => bad_exit(0), 'ensures');
fails(() => method(0), 'requires');
fails(() => method(1), 'ensures');
let invariantCalls = 0;
fails(() => invariant_exit(() => ++invariantCalls === 1), 'invariant');
if (invariantCalls !== 2) throw Error('missing exit invariant');
let exits = 0;
for (const value of [undefined, 4]) {
  const returned = propagated(value, actual => { exits++; return actual === value; });
  if (returned !== value) throw Error('propagation return changed');
}
if (exits !== 2) throw Error('propagation skipped exit guard');
if (hygiene(99, 2, 3) !== 5) throw Error('result or capture shadowing');
let asyncCalls = 0;
if (await asynchronous(async () => { asyncCalls++; return 8; }) !== 8 || asyncCalls !== 1) throw Error('async result');
try {
  await asynchronous(async () => 0);
  throw Error('missing async ensures');
} catch (error) {
  if (!(error instanceof Error) || !error.message.includes('ensures')) throw error;
}
let exceptionalExits = 0;
try { checked(1, () => { exceptionalExits++; return true; }, () => { throw Error('body exception'); }); }
catch (error) { if (!(error instanceof Error) || error.message !== 'body exception') throw error; }
if (exceptionalExits !== 2) throw Error('exit guard ran on exceptional completion');
"#).unwrap();
    let checked = std::process::Command::new("node")
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../node_modules/typescript/bin/tsc"),
        )
        .args([
            "--strict",
            "--skipLibCheck",
            "--noEmit",
            "--target",
            "esnext",
            "--module",
            "esnext",
            "producer.ts",
        ])
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}\n{}{}",
        output.code,
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let run = std::process::Command::new("bun")
        .arg("run.ts")
        .current_dir(root.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
