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
    let strict = dir.path().join("strict.ts");
    std::fs::write(&strict, &emitted.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun").arg(tsc)
        .args(["--strict", "--noEmit", "--skipLibCheck", "--target", "ES2022", "--module", "ESNext"])
        .arg(strict).output().expect("TypeScript required");
    assert!(checked.status.success(), "{}{}\n{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr), emitted.code);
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

#[test]
fn collect_guards_selected_paths_and_intermediate_effects() {
    run(r#"
export fn synchronous(flag: boolean, next: () -> Result<string, string>, transform: (string) -> string, validate: (string) -> Result<number, string>, independent: () -> Result<number, string>) {
    collect {
        const x = next()?
        const alias = transform(x)
        const y = independent()?
        if flag { validate(alias)? } else { independent()? }
    }
}
export async fn asynchronous(flag: boolean, next: () -> Promise<Result<string, string>>, transform: (string) -> Promise<string>, validate: (string) -> Promise<Result<number, string>>, independent: () -> Promise<Result<number, string>>) {
    collect {
        const x = (next() |> Promise.await)?
        const alias = transform(x) |> Promise.await
        const y = (independent() |> Promise.await)?
        if flag { (validate(alias) |> Promise.await)? } else { (independent() |> Promise.await)? }
    }
}
export fn closure(next: () -> Result<string, string>, transform: (string) -> number) {
    collect {
        const x = next()?
        const thunk = () => transform(x)
        thunk
    }
}
export async fn asyncClosure(next: () -> Promise<Result<string, string>>, transform: (string) -> number) {
    collect {
        const x = (next() |> Promise.await)?
        const thunk = () => transform(x)
        thunk
    }
}
export fn namedClosure(next: () -> Result<string, string>, transform: (string) -> number) {
    collect {
        const x = next()?
        fn thunk(): number { transform(x) }
        thunk
    }
}
export fn nested(next: () -> Result<string, string>, validate: (string) -> Result<number, string>, independent: () -> Result<number, string>) {
    collect {
        const x = next()?
        const inner = collect { validate(x)? }
        independent()?
    }
}
"#, r#"
for (const fn of [synchronous, asynchronous]) {
  for (const flag of [true, false]) for (const ok of [true, false]) {
    const calls = [];
    const result = await fn(flag,
      () => { calls.push('next'); return ok ? {ok:true,value:'valid'} : {ok:false,error:'next'}; },
      x => { if (x !== 'valid') throw Error('transform invalid value'); calls.push('transform'); return x; },
      x => { if (x !== 'valid') throw Error('validate invalid value'); calls.push('validate'); return {ok:false,error:'validate'}; },
      () => { calls.push('independent'); return {ok:false,error:'independent'}; });
    const expectedCalls = ['next', ...(ok ? ['transform'] : []), 'independent', ...(flag ? (ok ? ['validate'] : []) : ['independent'])];
    const errors = [...(!ok ? ['next'] : []), 'independent', ...(flag ? (ok ? ['validate'] : []) : ['independent'])];
    if (result.ok || result.error.join() !== errors.join() || calls.join() !== expectedCalls.join()) throw Error('path-sensitive effects');
  }
  const thrown = new Error('user exception');
  let caught;
  try { await fn(true, () => ({ok:true,value:'valid'}), () => { throw thrown; }, () => ({ok:true,value:1}), () => ({ok:true,value:1})); } catch (error) { caught = error; }
  if (caught !== thrown) throw Error('user exception swallowed');
}
for (const fn of [closure, asyncClosure, namedClosure]) {
  let effects = 0;
  const failed = await fn(() => ({ok:false,error:'next'}), () => { effects++; throw Error('closure escaped'); });
  const passed = await fn(() => ({ok:true,value:'valid'}), x => { effects++; return x.length; });
  if (failed.ok || effects !== 0 || !passed.ok || passed.value() !== 5 || effects !== 1) throw Error('closure validity');
}
let calls = 0;
const nestedResult = nested(() => ({ok:false,error:'next'}), () => { throw Error('nested invalid dependency'); }, () => { calls++; return {ok:false,error:'independent'}; });
if (nestedResult.ok || nestedResult.error.join() !== 'next,independent' || calls !== 1) throw Error('nested sentinel scope');
"#);
}

#[test]
fn collect_capture_checks_follow_lexical_bindings() {
    run(r#"
export fn synchronous(next: () -> Result<string, string>, transform: (string) -> number, independent: () -> Result<number, string>) {
    collect {
        const x = next()?
        fn thunk(): number { transform(x) }
        const alias = thunk()
        independent()?
    }
}
export async fn asynchronous(next: () -> Promise<Result<string, string>>, transform: (string) -> number, independent: () -> Promise<Result<number, string>>) {
    collect {
        const x = (next() |> Promise.await)?
        fn thunk(): number { transform(x) }
        const alias = thunk()
        (independent() |> Promise.await)?
    }
}
export fn shadow(next: () -> Result<string, string>, validate: (string) -> Result<number, string>) {
    collect {
        const x = next()?
        const apply = (x: string) => validate(x)
        apply("independent")?
    }
}
"#, r#"
for (const fn of [synchronous, asynchronous]) for (const ok of [true, false]) {
  const calls = [];
  const result = await fn(
    () => ok ? {ok:true,value:'valid'} : {ok:false,error:'next'},
    x => { if (x !== 'valid') throw Error('named closure invalid read'); calls.push('transform'); return 1; },
    () => { calls.push('independent'); return {ok:false,error:'independent'}; });
  if (result.ok || result.error.join() !== (ok ? 'independent' : 'next,independent') ||
      calls.join() !== (ok ? 'transform,independent' : 'independent')) throw Error('named closure capture');
}
let calls = 0;
const result = shadow(() => ({ok:false,error:'next'}), x => {
  if (x !== 'independent') throw Error('shadowed parameter');
  calls++; return {ok:false,error:'independent'};
});
if (result.ok || result.error.join() !== 'next,independent' || calls !== 1) throw Error('lexical dependency');
"#);
}

#[test]
fn success_only_match_tails_wait_until_collection_succeeds() {
    run(r#"
export fn synchronous(next: () -> Result<string, string>, load: () -> boolean, effect: () -> number) {
    collect {
        const x = next()?
        match load() { true -> effect(), false -> 0 }
    }
}
export async fn asynchronous(next: () -> Promise<Result<string, string>>, load: () -> Promise<boolean>, effect: () -> number) {
    collect {
        const x = (next() |> Promise.await)?
        match (load() |> Promise.await) { true -> effect(), false -> 0 }
    }
}
"#, r#"
for (const fn of [synchronous, asynchronous]) for (const ok of [true, false]) for (const selected of [true, false]) {
  const calls = [];
  const result = await fn(
    () => { calls.push('next'); return ok ? {ok:true,value:'valid'} : {ok:false,error:'next'}; },
    () => { calls.push('load'); return selected; },
    () => { calls.push('effect'); return 7; });
  const expected = ['next', ...(ok ? ['load', ...(selected ? ['effect'] : [])] : [])];
  if (result.ok !== ok || calls.join() !== expected.join() ||
      (ok ? result.value !== (selected ? 7 : 0) : result.error.join() !== 'next')) throw Error('success-only match tail');
}
"#);
}

#[test]
fn reassignment_refreshes_collect_binding_and_capture_readiness() {
    run(r#"
export fn synchronous(named: boolean, next: () -> Result<string, string>, validate: (string) -> Result<number, string>) {
    collect {
        let x = next()?
        fn check(): Result<number, string> { validate(x) }
        x = "valid"
        if named { check()? } else { validate(x)? }
    }
}
export async fn asynchronous(named: boolean, next: () -> Promise<Result<string, string>>, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        let x = (next() |> Promise.await)?
        async fn check(): Result<number, string> { validate(x) |> Promise.await }
        x = "valid"
        if named { (check() |> Promise.await)? } else { (validate(x) |> Promise.await)? }
    }
}
export fn fallible(next: () -> Result<string, string>, replacement: () -> Result<string, string>, validate: (string) -> Result<number, string>) {
    collect {
        let x = next()?
        x = replacement()?
        validate(x)?
    }
}
export async fn asyncFallible(next: () -> Promise<Result<string, string>>, replacement: () -> Promise<Result<string, string>>, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        let x = (next() |> Promise.await)?
        x = (replacement() |> Promise.await)?
        (validate(x) |> Promise.await)?
    }
}
"#, r#"
for (const fn of [synchronous, asynchronous]) for (const named of [true, false]) for (const ok of [true, false]) {
  let calls = 0;
  const result = await fn(named, () => ok ? {ok:true,value:'old'} : {ok:false,error:'next'}, value => {
    if (value !== 'valid') throw Error('replacement value');
    calls++; return {ok:false,error:'validate'};
  });
  if (result.ok || result.error.join() !== (ok ? 'validate' : 'next,validate') || calls !== 1) throw Error('stale readiness');
}
for (const fn of [fallible, asyncFallible]) for (const firstOk of [true, false]) for (const secondOk of [true, false]) {
  const calls = [];
  const result = await fn(
    () => { calls.push('next'); return firstOk ? {ok:true,value:'old'} : {ok:false,error:'next'}; },
    () => { calls.push('replacement'); return secondOk ? {ok:true,value:'valid'} : {ok:false,error:'replacement'}; },
    value => { if (value !== 'valid') throw Error('failed replacement read'); calls.push('validate'); return {ok:false,error:'validate'}; });
  const errors = [...(!firstOk ? ['next'] : []), ...(secondOk ? ['validate'] : ['replacement'])];
  if (result.ok || result.error.join() !== errors.join() ||
      calls.join() !== ['next', 'replacement', ...(secondOk ? ['validate'] : [])].join()) throw Error('fallible readiness');
}
"#);
}
