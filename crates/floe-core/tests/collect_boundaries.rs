use floe_core::{checker::{self, Checker}, codegen::Codegen, diagnostic::Severity, parser::Parser};
use std::process::Command;

fn run(source: &str, driver: &str) {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(diagnostics.iter().all(|d| d.severity != Severity::Error), "{diagnostics:?}");
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("collect.ts");
    std::fs::write(&path, format!("{}\n{driver}", emitted.code)).unwrap();
    let result = Command::new("bun").arg(path).output().expect("Bun required");
    assert!(result.status.success(), "{}\n{}", String::from_utf8_lossy(&result.stderr), emitted.code);
}

#[test]
fn async_collect_is_a_result_at_every_consumer_boundary() {
    run(r#"
export async fn binding(next: () -> Promise<Result<number, string>>) {
    const value = collect { (next() |> Promise.await)? }
    value |> Result.isOk
}
export async fn matching(next: () -> Promise<Result<number, string>>) {
    match collect { (next() |> Promise.await)? } {
        Ok(value) -> value,
        Err(_) -> -1,
    }
}
export async fn direct(next: () -> Promise<Result<number, string>>) {
    collect { (next() |> Promise.await)? } |> Result.isOk
}
export async fn unwrap(next: () -> Promise<Result<number, string>>): Result<number, Array<string>> {
    const value = (collect { (next() |> Promise.await)? })?
    Ok(value)
}
"#, r#"
for (const ok of [true, false]) {
  let calls = 0;
  const next = async () => { calls++; return ok ? {ok:true,value:7} : {ok:false,error:'bad'}; };
  if (await binding(next) !== ok || await direct(next) !== ok || await matching(next) !== (ok ? 7 : -1)) throw Error('collect boundary');
  const value = await unwrap(next);
  if (value.ok !== ok || (ok ? value.value !== 7 : value.error.join() !== 'bad') || calls !== 4) throw Error('collect unwrap');
}
"#);
}
