use super::{emit_projection_checked, run_projection_checked};

#[test]
fn r1_threshold_while_matches_the_handwritten_javascript_control() {
    let source = r#"
export fn threshold(points: number): number {
    let level = 0
    let remaining = points
    while remaining >= (level + 1) * 10 {
        level = level + 1
        remaining = remaining - level * 10
    }
    level
}
"#;
    let runtime = run_projection_checked(
        source,
        r#"
function control(points) {
    let level = 0;
    while (points >= (level + 1) * 10) { level++; points -= level * 10; }
    return level;
}
for (const points of [-1, 0, 9, 10, 29, 30, 59, 60, 1000]) {
    if (threshold(points) !== control(points)) throw Error(`threshold ${points}`);
}
console.log('threshold-control');
"#,
    );
    assert_eq!(runtime.trim(), "threshold-control");
}

#[test]
fn loop_values_nearest_control_and_expression_order_execute() {
    let source = r#"
export fn run(mark: (number) -> number): number {
    let count = 0
    const result = loop {
        count = count + 1
        match count { 1 -> { continue }, 2 -> { continue }, _ -> () }
        while true { break }
        for item in [1, 2] { if item == 1 { continue } else { break } }
        break count * 10
    }
    mark(1) + loop { break mark(result) } + mark(2)
}
export const moduleResult = loop { break 9 }
export fn bare(): () { loop { break } }
export fn forever(): never { loop { continue } }
export fn skipped(mark: (number) -> number): boolean {
    (false && loop { break mark(4) == 4 }) || (true || loop { break mark(5) == 5 })
}
"#;
    let output = run_projection_checked(
        source,
        r#"
const trace = [];
if (run(value => { trace.push(value); return value; }) !== 33) throw Error('value');
if (trace.join(',') !== '1,30,2') throw Error(trace.join(','));
if (moduleResult !== 9 || bare() !== undefined) throw Error('module or unit');
if (!skipped(() => { throw Error('short circuit'); })) throw Error('boolean result');
console.log('nearest-order');
"#,
    );
    assert_eq!(output.trim(), "nearest-order");
}

#[test]
fn loops_preserve_cleanup_fallible_returns_and_promise_ownership() {
    let source = r#"
export fn pending(value: Promise<number>, cleanup: () -> ()): Promise<number> {
    loop { try { break value } finally { cleanup() } }
}
export async fn resume(next: () -> Promise<boolean>, tick: () -> ()): number {
    let count = 0
    while next().await { count = count + 1
        tick() }
    count
}
export fn fallible(value: Result<number, string>, cleanup: () -> ()): Result<number, string> {
    const result = loop { try { break value? } finally { cleanup() } }
    Ok(result)
}
export fn crossing(cleanup: () -> ()): number {
    let count = 0
    loop {
        count = count + 1
        try { if count < 3 { continue } else { break count } } finally { cleanup() }
    }
}
"#;
    let emitted = emit_projection_checked(source);
    assert!(!emitted.contains("async () =>"), "{emitted}");
    let output = run_projection_checked(
        source,
        r#"
let clean = 0;
const promise = Promise.resolve(7);
if (pending(promise, () => { clean++; }) !== promise || clean !== 1) throw Error('promise identity');
const failure = { ok: false, error: 'failed' };
if (fallible(failure, () => { clean++; }) !== failure || clean !== 2) throw Error('fallible loop');
if (crossing(() => { clean++; }) !== 3 || clean !== 5) throw Error('finally control');
const trace = [];
let requests = 0;
const running = resume(() => { trace.push('next'); return Promise.resolve(++requests < 3); }, () => trace.push('tick'));
trace.push('started');
if (trace.join(',') !== 'next,started') throw Error('initial suspension');
if (await running !== 2 || trace.join(',') !== 'next,started,tick,next,tick,next') throw Error(trace.join(','));
console.log('ownership-cleanup');
"#,
    );
    assert_eq!(output.trim(), "ownership-cleanup");
}

#[test]
fn loop_formatting_is_guarded_idempotent_and_preserves_comments() {
    let source = "export fn choose(flag: boolean): number {let n=0\nwhile /* condition */ n<3 {n=n+1\nif flag {continue} else {break}}\nloop /* result */ {break n}}";
    let formatted = crate::formatter::format_with_error(source).unwrap();
    assert!(formatted.contains("/* condition */"), "{formatted}");
    assert!(formatted.contains("/* result */"), "{formatted}");
    assert_eq!(
        crate::formatter::format_with_error(&formatted).unwrap(),
        formatted
    );
    let parsed = crate::parser::Parser::new(&formatted).parse_program();
    assert!(parsed.is_ok(), "{parsed:?}");
}
