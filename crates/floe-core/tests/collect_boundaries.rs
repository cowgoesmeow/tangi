use floe_core::{checker::{self, Checker}, codegen::Codegen, diagnostic::Severity, parser::Parser};
use std::process::Command;

fn run(source: &str, driver: &str) {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(diagnostics.iter().all(|d| d.severity != Severity::Error), "{diagnostics:?}");
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    insta::assert_snapshot!(std::thread::current().name().expect("test name"), emitted.code);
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

#[test]
fn fallible_collect_tail_preserves_errors_and_success_only_work() {
    run(r#"
export fn sync(next: (number) -> Result<number, string>) {
    collect {
        const x = next(1)?
        next(2)?
    }
}
export async fn asynchronous(next: (number) -> Promise<Result<number, string>>) {
    collect {
        const x = (next(1) |> Promise.await)?
        (next(2) |> Promise.await)?
    }
}
export fn successOnly(next: () -> Result<string, string>, effect: (string) -> number) {
    collect {
        const x = next()?
        if true { effect(x) } else { 0 }
    }
}
"#, r#"
for (const firstOk of [true, false]) for (const secondOk of [true, false]) {
  for (const fn of [sync, asynchronous]) {
    const calls = [];
    const value = await fn(n => {
      calls.push(n);
      return (n === 1 ? firstOk : secondOk) ? {ok:true,value:n*10} : {ok:false,error:String(n)};
    });
    const errors = [!firstOk && '1', !secondOk && '2'].filter(Boolean);
    if (calls.join() !== '1,2' || value.ok !== !errors.length ||
        (value.ok ? value.value !== 20 : value.error.join() !== errors.join())) throw Error('fallible tail');
  }
}
let effects = 0;
const failed = successOnly(() => ({ok:false,error:'bad'}), () => { effects++; throw Error('dependent work ran'); });
const passed = successOnly(() => ({ok:true,value:'yes'}), x => { effects++; return x.length; });
if (failed.ok || failed.error.join() !== 'bad' || !passed.ok || passed.value !== 3 || effects !== 1) throw Error('success-only work');
"#);
}

#[test]
fn nested_collect_in_object_awaits_in_the_enclosing_context() {
    run(r#"
export fn synchronous(next: () -> Result<number, string>) {
    collect {
        const row = { value: collect { next()? } }
        row
    }
}
export async fn asynchronous(next: () -> Promise<Result<number, string>>) {
    collect {
        const row = { value: collect { (next() |> Promise.await)? } }
        row
    }
}
"#, r#"
for (const fn of [synchronous, asynchronous]) for (const ok of [true, false]) {
  let calls = 0;
  const outer = await fn(() => { calls++; return ok ? {ok:true,value:7} : {ok:false,error:'bad'}; });
  if (!outer.ok || calls !== 1) throw Error('outer collect');
  const inner = outer.value.value;
  if (inner.ok !== ok || (ok ? inner.value !== 7 : inner.error.join() !== 'bad')) throw Error('nested collect');
}
"#);
}

#[test]
fn dependent_fallible_tails_require_only_the_bindings_they_read() {
    run(r#"
export fn synchronous(next: (number) -> Result<string, string>, validate: (string) -> Result<number, string>) {
    collect {
        const unrelated = next(0)?
        const x = next(1)?
        const alias = x
        validate(alias)?
    }
}
export async fn asynchronous(next: (number) -> Promise<Result<string, string>>, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        const unrelated = (next(0) |> Promise.await)?
        const x = (next(1) |> Promise.await)?
        const alias = x
        (validate(alias) |> Promise.await)?
    }
}
"#, r#"
for (const fn of [synchronous, asynchronous]) {
  for (const unrelatedOk of [true, false]) for (const dependencyOk of [true, false]) for (const tailOk of [true, false]) {
    const calls = [];
    const result = await fn(n => {
      calls.push(`next:${n}`);
      return (n === 0 ? unrelatedOk : dependencyOk) ? {ok:true,value:'valid'} : {ok:false,error:String(n)};
    }, value => {
      if (value !== 'valid') throw Error('invalid dependent value');
      calls.push('validate');
      return tailOk ? {ok:true,value:5} : {ok:false,error:'tail'};
    });
    const expectedCalls = ['next:0', 'next:1', ...(dependencyOk ? ['validate'] : [])];
    const errors = [...(!unrelatedOk ? ['0'] : []), ...(!dependencyOk ? ['1'] : []), ...(dependencyOk && !tailOk ? ['tail'] : [])];
    if (calls.join() !== expectedCalls.join() || result.ok !== !errors.length ||
        (result.ok ? result.value !== 5 : result.error.join() !== errors.join())) throw Error('dependency handling');
  }
}
"#);
}

#[test]
fn nested_awaits_in_named_constructors_use_the_shared_walker() {
    run(r#"
type Row = { value: Result<number, Array<string>> }
export fn synchronous(next: () -> Result<number, string>) {
    collect {
        const row = Row { value: collect { next()? } }
        row
    }
}
export async fn asynchronous(next: () -> Promise<Result<number, string>>) {
    collect {
        const row = Row { value: collect { (next() |> Promise.await)? } }
        row
    }
}
export async fn spread(next: () -> Promise<Result<number, string>>) {
    collect {
        const row = Row { ..{ value: collect { (next() |> Promise.await)? } } }
        row
    }
}
"#, r#"
for (const fn of [synchronous, asynchronous, spread]) for (const ok of [true, false]) {
  let calls = 0;
  const result = await fn(() => { calls++; return ok ? {ok:true,value:7} : {ok:false,error:'bad'}; });
  if (!result.ok || calls !== 1 || result.value.value.ok !== ok ||
      (ok ? result.value.value.value !== 7 : result.value.value.error.join() !== 'bad')) throw Error('named constructor await');
}
"#);
}
