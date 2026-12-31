use std::process::Command;
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};

fn run(source: &str, driver: &str) {
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    insta::assert_snapshot!(
        std::thread::current().name().expect("test name"),
        emitted.code
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("collect.ts");
    let strict = dir.path().join("strict.ts");
    std::fs::write(&strict, &emitted.code).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
        ])
        .arg(strict)
        .output()
        .expect("TypeScript required");
    assert!(
        checked.status.success(),
        "{}{}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr),
        emitted.code
    );
    std::fs::write(&path, format!("{}\n{driver}", emitted.code)).unwrap();
    let result = Command::new("bun")
        .arg(path)
        .output()
        .expect("Bun required");
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stderr),
        emitted.code
    );
}

#[test]
fn async_collect_is_a_result_at_every_consumer_boundary() {
    run(
        r#"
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
"#,
        r#"
for (const ok of [true, false]) {
  let calls = 0;
  const next = async () => { calls++; return ok ? {ok:true,value:7} : {ok:false,error:'bad'}; };
  if (await binding(next) !== ok || await direct(next) !== ok || await matching(next) !== (ok ? 7 : -1)) throw Error('collect boundary');
  const value = await unwrap(next);
  if (value.ok !== ok || (ok ? value.value !== 7 : value.error.join() !== 'bad') || calls !== 4) throw Error('collect unwrap');
}
"#,
    );
}

#[test]
fn fallible_collect_tail_preserves_errors_and_success_only_work() {
    run(
        r#"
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
"#,
        r#"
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
"#,
    );
}

#[test]
fn nested_collect_in_object_awaits_in_the_enclosing_context() {
    run(
        r#"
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
"#,
        r#"
for (const fn of [synchronous, asynchronous]) for (const ok of [true, false]) {
  let calls = 0;
  const outer = await fn(() => { calls++; return ok ? {ok:true,value:7} : {ok:false,error:'bad'}; });
  if (!outer.ok || calls !== 1) throw Error('outer collect');
  const inner = outer.value.value;
  if (inner.ok !== ok || (ok ? inner.value !== 7 : inner.error.join() !== 'bad')) throw Error('nested collect');
}
"#,
    );
}

#[test]
fn dependent_fallible_tails_require_only_the_bindings_they_read() {
    run(
        r#"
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
"#,
        r#"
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
"#,
    );
}

#[test]
fn nested_awaits_in_named_constructors_use_the_shared_walker() {
    run(
        r#"
struct Row { value: Result<number, Array<string>> }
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
        const row = Row { ...{ value: collect { (next() |> Promise.await)? } } }
        row
    }
}
"#,
        r#"
for (const fn of [synchronous, asynchronous, spread]) for (const ok of [true, false]) {
  let calls = 0;
  const result = await fn(() => { calls++; return ok ? {ok:true,value:7} : {ok:false,error:'bad'}; });
  if (!result.ok || calls !== 1 || result.value.value.ok !== ok ||
      (ok ? result.value.value.value !== 7 : result.value.value.error.join() !== 'bad')) throw Error('named constructor await');
}
"#,
    );
}

#[test]
fn collect_guards_selected_paths_and_intermediate_effects() {
    run(
        r#"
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
"#,
        r#"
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
"#,
    );
}

#[test]
fn collect_capture_checks_follow_lexical_bindings() {
    run(
        r#"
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
"#,
        r#"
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
"#,
    );
}

#[test]
fn success_only_match_tails_wait_until_collection_succeeds() {
    run(
        r#"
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
"#,
        r#"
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
"#,
    );
}

#[test]
fn reassignment_refreshes_collect_binding_and_capture_readiness() {
    run(
        r#"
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
"#,
        r#"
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
"#,
    );
}

#[test]
fn collected_defaults_are_checked_only_when_the_argument_uses_them() {
    run(
        r#"
export fn synchronous(mode: number, next: () -> Result<string, string>, validate: (string) -> Result<number, string>) {
    collect {
        const x = next()?
        fn check(value: string = x): Result<number, string> { validate(value) }
        match mode {
            0 -> check()?,
            1 -> check("valid")?,
            2 -> ("valid" |> check)?,
            _ -> check(value: "valid")?,
        }
    }
}
export async fn asynchronous(mode: number, next: () -> Promise<Result<string, string>>, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        const x = (next() |> Promise.await)?
        async fn check(value: string = x): Result<number, string> { validate(value) |> Promise.await }
        match mode {
            0 -> (check() |> Promise.await)?,
            1 -> (check("valid") |> Promise.await)?,
            2 -> ("valid" |> check |> Promise.await)?,
            _ -> (check(value: "valid") |> Promise.await)?,
        }
    }
}
"#,
        r#"
for (const fn of [synchronous, asynchronous]) for (const mode of [0, 1, 2, 3]) for (const ok of [true, false]) {
  const calls = [];
  const result = await fn(mode,
    () => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    value => {
      if (value !== (mode === 0 ? 'captured' : 'valid')) throw Error('invalid default value');
      calls.push('validate'); return {ok:false,error:'validate'};
    });
  const validates = mode !== 0 || ok;
  const errors = [...(!ok ? ['next'] : []), ...(validates ? ['validate'] : [])];
  if (result.ok || result.error.join() !== errors.join() || calls.length !== Number(validates)) throw Error('lazy default readiness');
}
"#,
    );
}

#[test]
fn default_checks_preserve_effect_order_and_async_exception_boundaries() {
    run(
        r#"
export fn synchronous(next: () -> Result<string, string>, make: (string) -> string, validate: (string) -> Result<number, string>) {
    collect {
        const x = next()?
        fn check(prefix: string, value: string = make(x)): Result<number, string> { validate(prefix + value) }
        ("prefix:" |> check)?
    }
}
export async fn asynchronous(next: () -> Promise<Result<string, string>>, make: (string) -> string, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        const x = (next() |> Promise.await)?
        async fn check(prefix: string, value: string = make(x)): Result<number, string> { validate(prefix + value) |> Promise.await }
        ("prefix:" |> check |> Promise.await)?
    }
}
export fn unawaited(next: () -> Result<string, string>, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        const x = next()?
        async fn check(value: string = x): Result<number, string> { validate(value) |> Promise.await }
        const pending = check()
        1
    }
}
"#,
        r#"
for (const fn of [synchronous, asynchronous]) for (const ok of [true, false]) {
  const calls = [];
  const result = await fn(() => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    value => { if (value !== 'captured') throw Error('invalid default effect'); calls.push('make'); return value; },
    value => { if (value !== 'prefix:captured') throw Error('default parameter order'); calls.push('validate'); return {ok:true,value:7}; });
  if (result.ok !== ok || calls.join() !== (ok ? 'make,validate' : '') ||
      (ok ? result.value !== 7 : result.error.join() !== 'next')) throw Error('default effects');
  const thrown = new Error('default user exception');
  let caught;
  try { await fn(() => ({ok:true,value:'captured'}), () => { throw thrown; }, () => ({ok:true,value:7})); } catch (error) { caught = error; }
  if (caught !== thrown) throw Error('default exception changed');
}
let calls = 0;
const failed = unawaited(() => ({ok:false,error:'next'}), async () => { calls++; throw Error('invalid async default'); });
await Promise.resolve();
if (failed.ok || failed.error.join() !== 'next' || calls !== 0) throw Error('async default sentinel escape');
"#,
    );
}

#[test]
fn nested_collections_track_default_parameter_captures() {
    run(
        r#"
export fn synchronous(explicit: boolean, next: () -> Result<string, string>, validate: (string) -> Result<number, string>, independent: () -> Result<number, string>) {
    collect {
        const x = next()?
        const inner = collect {
            fn check(value: string = x): Result<number, string> { validate(value) }
            if explicit { ("valid" |> check)? } else { check()? }
        }
        independent()?
    }
}
export async fn asynchronous(explicit: boolean, next: () -> Promise<Result<string, string>>, validate: (string) -> Promise<Result<number, string>>, independent: () -> Promise<Result<number, string>>) {
    collect {
        const x = (next() |> Promise.await)?
        const inner = collect {
            async fn check(value: string = x): Result<number, string> { validate(value) |> Promise.await }
            if explicit { ("valid" |> check |> Promise.await)? } else { (check() |> Promise.await)? }
        }
        (independent() |> Promise.await)?
    }
}
export fn unused(next: () -> Result<string, string>) {
    collect {
        const x = next()?
        fn check(value: string = x): string { value }
        1
    }
}
"#,
        r#"
for (const fn of [synchronous, asynchronous]) for (const explicit of [true, false]) for (const ok of [true, false]) {
  const calls = [];
  const result = await fn(explicit,
    () => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    value => {
      if (value !== (explicit ? 'valid' : 'captured')) throw Error('nested default value');
      calls.push('validate'); return {ok:false,error:'validate'};
    },
    () => { calls.push('independent'); return {ok:false,error:'independent'}; });
  if (result.ok || result.error.join() !== (ok ? 'independent' : 'next,independent') ||
      calls.join() !== [...(ok || explicit ? ['validate'] : []), 'independent'].join()) throw Error('nested default recovery');
}
const result = unused(() => ({ok:false,error:'next'}));
if (result.ok || result.error.join() !== 'next') throw Error('unused default declaration');
"#,
    );
}

#[test]
fn default_checks_survive_aliases_wrappers_and_generic_calls() {
    run(
        r#"
export fn synchronous(mode: number, next: () -> Result<string, string>, validate: (string) -> Result<number, string>) {
    collect {
        const x = next()?
        fn check<T>(input: T, value: string = x): Result<T, string> {
            const ignored = validate(value)?
            Ok(input)
        }
        const alias = check
        fn wrapper(): Result<number, string> { check<number>(7, "valid") }
        match mode {
            0 -> alias<number>(7)?,
            1 -> alias<number>(7, "valid")?,
            2 -> wrapper()?,
            _ -> (7 |> alias(value: "valid"))?,
        }
    }
}
export async fn asynchronous(mode: number, next: () -> Promise<Result<string, string>>, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        const x = (next() |> Promise.await)?
        async fn check<T>(input: T, value: string = x): Result<T, string> {
            const ignored = (validate(value) |> Promise.await)?
            Ok(input)
        }
        const alias = check
        async fn wrapper(): Result<number, string> { check<number>(7, "valid") |> Promise.await }
        match mode {
            0 -> (alias<number>(7) |> Promise.await)?,
            1 -> (alias<number>(7, "valid") |> Promise.await)?,
            2 -> (wrapper() |> Promise.await)?,
            _ -> (7 |> alias(value: "valid") |> Promise.await)?,
        }
    }
}
"#,
        r#"
for (const fn of [synchronous, asynchronous]) for (const mode of [0, 1, 2, 3]) for (const ok of [true, false]) {
  let calls = 0;
  const result = await fn(mode, () => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'}, value => {
    if (value !== (mode === 0 ? 'captured' : 'valid')) throw Error('aliased default value');
    calls++; return {ok:false,error:'validate'};
  });
  const validates = mode !== 0 || ok;
  const errors = [...(!ok ? ['next'] : []), ...(validates ? ['validate'] : [])];
  if (result.ok || result.error.join() !== errors.join() || calls !== Number(validates)) throw Error('aliased default guard');
}
"#,
    );
}

#[test]
fn nested_async_defaults_and_escaped_callables_keep_safe_boundaries() {
    run(
        r#"
export fn nested(flag: boolean, next: () -> Result<string, string>, validate: (string) -> Promise<Result<number, string>>, fallback: () -> Promise<Result<number, string>>, independent: () -> Result<number, string>) {
    collect {
        const x = next()?
        const pending = if flag {
            async fn check(value: string = x): Result<number, string> { validate(value) |> Promise.await }
            check()
        } else { fallback() }
        independent()?
    }
}
export fn escape(next: () -> Result<string, string>, save: ((string) -> Result<number, string>) -> (), validate: (string) -> Result<number, string>) {
    collect {
        const x = next()?
        fn check(value: string = x): Result<number, string> { validate(value) }
        const saved = save(check)
        1
    }
}
"#,
        r#"
for (const flag of [true, false]) for (const ok of [true, false]) {
  const calls = [];
  const result = nested(flag, () => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    async value => { if (value !== 'captured') throw Error('nested async default'); calls.push('validate'); return {ok:true,value:1}; },
    async () => { calls.push('fallback'); return {ok:true,value:1}; },
    () => { calls.push('independent'); return {ok:false,error:'independent'}; });
  await Promise.resolve();
  const expected = [...(flag ? (ok ? ['validate'] : []) : ['fallback']), 'independent'];
  if (result.ok || result.error.join() !== (ok ? 'independent' : 'next,independent') || calls.join() !== expected.join()) throw Error('nested async recovery');
}
for (const ok of [true, false]) {
  let saved;
  const result = escape(() => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    fn => { saved = fn; }, value => ({ok:true,value:value.length}));
  if (result.ok !== ok || typeof saved !== 'function' || saved('valid').value !== 5) throw Error('explicit escaped argument');
  if (ok) {
    if (saved().value !== 8) throw Error('escaped valid default');
  } else {
    let caught;
    try { saved(); } catch (error) { caught = error; }
    if (!(caught instanceof Error)) throw Error('private sentinel escaped');
  }
}
"#,
    );
}

#[test]
fn default_expressions_guard_only_reads_on_the_selected_path() {
    run(
        r#"
export fn synchronous(flag: boolean, explicit: boolean, next: () -> Result<string, string>, transform: (string) -> string, validate: (string) -> Result<number, string>) {
    collect {
        const x = next()?
        fn check(value: string = if flag { transform(x) } else { "valid" }): Result<number, string> { validate(value) }
        if explicit { check("explicit")? } else { check()? }
    }
}
export async fn asynchronous(flag: boolean, explicit: boolean, next: () -> Promise<Result<string, string>>, transform: (string) -> string, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        const x = (next() |> Promise.await)?
        async fn check(value: string = if flag { transform(x) } else { "valid" }): Result<number, string> { validate(value) |> Promise.await }
        if explicit { (check("explicit") |> Promise.await)? } else { (check() |> Promise.await)? }
    }
}
"#,
        r#"
for (const fn of [synchronous, asynchronous]) for (const flag of [true, false]) for (const explicit of [true, false]) for (const ok of [true, false]) {
  const calls = [];
  const result = await fn(flag, explicit,
    () => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    value => { if (value !== 'captured') throw Error('unavailable default transform'); calls.push('transform'); return value; },
    value => {
      if (value !== (explicit ? 'explicit' : flag ? 'captured' : 'valid')) throw Error('selected default');
      calls.push('validate'); return {ok:false,error:'validate'};
    });
  const validates = explicit || !flag || ok;
  const expectedCalls = [...(!explicit && flag && ok ? ['transform'] : []), ...(validates ? ['validate'] : [])];
  const errors = [...(!ok ? ['next'] : []), ...(validates ? ['validate'] : [])];
  if (result.ok || result.error.join() !== errors.join() || calls.join() !== expectedCalls.join()) throw Error('default selected path');
}
"#,
    );
}

#[test]
fn collected_promise_aliases_preserve_identity_and_rejection_ownership() {
    run(
        r#"
export fn nested(next: () -> Result<string, string>, work: (string) -> Promise<number>, save: (Promise<number>, Promise<number>) -> (), extra: () -> Result<number, string>) {
    collect {
        const inner = collect {
            const x = next()?
            const pending = work(x)
            const alias = pending
            const saved = save(pending, alias)
            1
        }
        extra()?
    }
}
"#,
        r#"
const unhandled = [];
process.on('unhandledRejection', error => unhandled.push(error));
const thrown = new Error('ordinary inner rejection');
for (const promise of [Promise.resolve(1), Promise.reject(thrown)]) {
  let saved;
  const result = nested(() => ({ok:true,value:'input'}), () => promise, (p, alias) => {
    if (p !== promise || p !== alias) throw Error('promise identity changed');
    saved = p.catch(error => error);
  }, () => ({ok:true,value:3}));
  if (!result.ok || result.value !== 3 || await saved !== await promise.catch(error => error)) throw Error('nested promise outcome changed');
}
await new Promise(resolve => setTimeout(resolve, 0));
if (unhandled.length) throw Error('alias manufactured an unhandled rejection');
"#,
    );
}

#[test]
fn unawaited_dependent_promises_observe_only_dependency_rejections() {
    run(
        r#"
export fn inferred(next: () -> Result<string, string>, validate: (string) -> Promise<Result<number, string>>) {
    collect {
        const x = next()?
        async fn check(value: string = x): Result<number, string> { validate(value) |> Promise.await }
        const wrapper = () => check() |> Promise.await
        const pending = wrapper()
        1
    }
}
export fn pending(delayed: boolean, explicit: boolean, next: () -> Result<string, string>, validate: (string) -> Promise<Result<number, string>>, gate: () -> Promise<boolean>, save: (Promise<Result<number, string>>) -> ()) {
    collect {
        const x = next()?
        async fn check(value: string = x): Result<number, string> { validate(value) |> Promise.await }
        async fn wrapper(): Result<number, string> {
            const selected = if delayed { gate() |> Promise.await } else { true }
            if selected {
                if explicit { check("valid") |> Promise.await } else { check() |> Promise.await }
            } else { Ok(0) }
        }
        const promise = wrapper()
        const saved = save(promise)
        1
    }
}
"#,
        r#"
const unhandled = [];
const listener = error => unhandled.push(error);
process.on('unhandledRejection', listener);
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
for (const delayed of [true, false]) for (const explicit of [true, false]) for (const ok of [true, false]) {
  let saved;
  let calls = 0;
  const result = pending(delayed, explicit, () => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    async value => {
      if (value !== (explicit ? 'valid' : 'captured')) throw Error('unavailable async default');
      calls++; return {ok:true,value:7};
    }, async () => true, promise => { saved = promise; });
  const outcome = await saved.then(value => ({ok:true,value}), error => ({ok:false,error}));
  await tick();
  const validates = explicit || ok;
  if (result.ok !== ok || outcome.ok !== validates || calls !== Number(validates) || unhandled.length ||
      (!validates && !(outcome.error instanceof Error))) throw Error('dependent promise recovery');
}
const thrown = new Error('ordinary user rejection');
let saved;
pending(false, true, () => ({ok:true,value:'captured'}), async () => { throw thrown; }, async () => true, promise => { saved = promise; });
const caught = await saved.catch(error => error);
await tick();
if (caught !== thrown || unhandled.length) throw Error('observed user rejection changed');
pending(false, true, () => ({ok:true,value:'captured'}), async () => { throw thrown; }, async () => true, () => {});
await tick();
if (unhandled.length !== 1 || unhandled[0] !== thrown) throw Error('unobserved user rejection swallowed');
unhandled.length = 0;
pending(true, false, () => ({ok:false,error:'next'}), async () => { throw Error('failed binding ran'); }, async () => true, () => {});
await tick();
if (unhandled.length) throw Error('unobserved dependency rejection escaped');
let inferredCalls = 0;
for (const ok of [false, true]) {
  const result = inferred(() => ok ? {ok:true,value:'captured'} : {ok:false,error:'next'},
    async value => { inferredCalls++; return {ok:true,value:1}; });
  await tick();
  if (result.ok !== ok || inferredCalls !== Number(ok) || unhandled.length) throw Error('async arrow leaked dependency rejection');
}
process.off('unhandledRejection', listener);
"#,
    );
}
