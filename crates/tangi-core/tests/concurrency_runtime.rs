use std::process::Command;
use tangi_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};

#[test]
fn concurrency_contracts_on_bun_and_node() {
    let source = r#"
export fn bounded(xs: Array<number>, limit: number, work: (number, AbortSignal) -> Promise<number>): Promise<Array<number>> { Promise.mapConcurrent(xs, limit, work) }
export fn cancelled(xs: Array<number>, limit: number, signal: AbortSignal, work: (number, AbortSignal) -> Promise<number>): Promise<Array<number>> { Promise.mapConcurrentWithSignal(xs, limit, signal, work) }
export fn timed(task: (AbortSignal) -> Promise<number>, ms: number): Promise<number> { Promise.timeout(task, ms) }
export fn retried(task: (AbortSignal) -> Promise<number>, attempts: number): Promise<number> { Promise.retry(task, attempts) }
export fn retryCancelled(task: (AbortSignal) -> Promise<number>, attempts: number, signal: AbortSignal): Promise<number> { Promise.retryWithSignal(task, attempts, signal) }
export fn sleep(ms: number, signal: AbortSignal): Promise<()> { Promise.delayWithSignal(ms, signal) }
export fn domain(task: (AbortSignal) -> Promise<Result<number, string>>): Promise<Result<number, string>> { Promise.retry(task, 3) }
export fn domainBatch(work: (number, AbortSignal) -> Promise<Result<number, string>>): Promise<Array<Result<number, string>>> { Promise.mapConcurrent([1, 2, 3], 2, work) }
export async fn sequential(work: (number) -> Promise<number>): number {
    const a = work(1).await
    const b = work(a).await
    b
}
"#;
    let program = Parser::new(source).parse_program().expect("parse");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let output = Codegen::new().preview_lowering(&typed);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let driver = r#"
function assert(x: unknown, message = 'assertion'): void { if (!x) throw Error(message); }
function equal(a: unknown, b: unknown) { assert(JSON.stringify(a) === JSON.stringify(b), `${JSON.stringify(a)} != ${JSON.stringify(b)}`); }
async function rejects(task: Promise<unknown>, reason?: unknown) { try { await task; } catch (e) { if (reason !== undefined) assert(e === reason); return; } throw Error('expected rejection'); }
function deferred<T>() { let resolve!: (value: T) => void; const promise = new Promise<T>(r => { resolve = r; }); return { promise, resolve }; }
async function main() {
    const pending = [deferred<number>(), deferred<number>(), deferred<number>()];
    const starts: number[] = [];
    const result = bounded([0, 1, 2], 2, i => { starts.push(i); return pending[i].promise; });
    equal(starts, [0, 1]);
    pending[1].resolve(20); await Promise.resolve(); await Promise.resolve();
    equal(starts, [0, 1, 2]); pending[2].resolve(30); pending[0].resolve(10);
    equal(await result, [10, 20, 30]);
    equal(await bounded([], 2, async () => { throw Error('empty'); }), []);
    let calls = 0;
    for (const limit of [0, -1, 1.5, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1]) {
        await rejects(bounded([1], limit, async () => { calls++; return 0; }));
        await rejects(retried(async () => { calls++; return 0; }, limit));
    }
    assert(calls === 0);
    const failure = Error('rejected'); let aborted = 0;
    await rejects(bounded([0, 1, 2], 2, (i, signal) => {
        calls++;
        if (i === 0) return Promise.reject(failure);
        return new Promise((_, reject) => signal.addEventListener('abort', () => { aborted++; reject(signal.reason); }, {once: true}));
    }), failure);
    assert(calls === 2 && aborted === 1);
    let tries = 0;
    equal(await retried(async () => { if (++tries < 3) throw failure; return 7; }, 3), 7);
    tries = 0; await rejects(retried(async () => { tries++; throw failure; }, 2), failure); assert(tries === 2);
    tries = 0; const err = {ok: false as const, error: 'domain'};
    equal(await domain(async () => { tries++; return err; }), err); assert(tries === 1);
    let domainCalls = 0;
    equal(await domainBatch(async () => { domainCalls++; return err; }), [err, err, err]); assert(domainCalls === 3);
    const controller = new AbortController(); controller.abort(failure);
    await rejects(cancelled([1], 1, controller.signal, async () => { throw Error('started'); }), failure);
    await rejects(retryCancelled(async () => { throw Error('started'); }, 2, controller.signal), failure);
    const live = new AbortController(); let observed = false;
    const cancelledRun = cancelled([1, 2], 1, live.signal, (_, signal) => new Promise((_, reject) => {
        signal.addEventListener('abort', () => { observed = true; reject(signal.reason); }, {once: true});
    }));
    live.abort(failure); await rejects(cancelledRun, failure); assert(observed);
    const order: number[] = []; equal(await sequential(async i => { order.push(i); return i + 1; }), 3); equal(order, [1, 2]);
    // Listener accounting verifies success, rejection and cancellation cleanup.
    const tracked = new AbortController();
    const add = tracked.signal.addEventListener.bind(tracked.signal);
    const remove = tracked.signal.removeEventListener.bind(tracked.signal);
    let listeners = 0;
    tracked.signal.addEventListener = ((...args: Parameters<typeof add>) => { listeners++; return add(...args); }) as typeof add;
    tracked.signal.removeEventListener = ((...args: Parameters<typeof remove>) => { listeners--; return remove(...args); }) as typeof remove;
    equal(await cancelled([1], 1, tracked.signal, async n => n), [1]); assert(listeners === 0);
    await rejects(cancelled([1], 1, tracked.signal, () => { throw failure; }), failure); assert(listeners === 0);
    equal(await retryCancelled(async () => 1, 2, tracked.signal), 1); assert(listeners === 0);
    await rejects(retryCancelled(() => { throw failure; }, 2, tracked.signal), failure); assert(listeners === 0);
    const never = retryCancelled(() => new Promise(() => {}), 2, tracked.signal);
    tracked.abort(failure); await rejects(never, failure); assert(listeners === 0);
    const notStarted = new AbortController(); let ran = false;
    const queuedRetry = retryCancelled(async () => { ran = true; return 1; }, 2, notStarted.signal);
    notStarted.abort(failure); await rejects(queuedRetry, failure); assert(!ran);
    // Deterministic fake scheduler: no sleeps or wall-clock thresholds.
    const originalSet = globalThis.setTimeout, originalClear = globalThis.clearTimeout;
    const timers = new Map<number, () => void>(); let id = 0;
    globalThis.setTimeout = ((fn: () => void) => { timers.set(++id, fn); return id; }) as unknown as typeof setTimeout;
    globalThis.clearTimeout = ((key: number) => { timers.delete(key); }) as unknown as typeof clearTimeout;
    try {
        equal(await timed(async () => 9, 100), 9); assert(timers.size === 0);
        await rejects(timed(async () => { throw failure; }, 100), failure); assert(timers.size === 0);
        let invalidCalls = 0;
        for (const ms of [-1, NaN, Infinity, 2147483648]) {
            await rejects(timed(async () => ++invalidCalls, ms));
            await rejects(sleep(ms, tracked.signal));
        }
        assert(invalidCalls === 0 && timers.size === 0);
        let stopped = false;
        const timeout = timed(signal => { signal.addEventListener('abort', () => { stopped = true; }); return sleep(1000, signal).then(() => 1); }, 100);
        await Promise.resolve();
        const fire = timers.values().next().value!; fire();
        await rejects(timeout); assert(stopped && timers.size === 0);
        const budget = new AbortController(); let attempted = 0;
        let scheduled!: () => void;
        const yielded = new Promise<void>(resolve => { scheduled = resolve; });
        const schedule = globalThis.setTimeout;
        globalThis.setTimeout = ((fn: () => void) => { scheduled(); return schedule(fn, 0); }) as unknown as typeof setTimeout;
        const interrupted = retryCancelled(() => { attempted++; throw failure; }, 100, budget.signal);
        await Promise.race([yielded, interrupted]);
        budget.abort(failure);
        await rejects(interrupted, failure); assert(attempted === 1 && timers.size === 0);
        const c = new AbortController(); const sleeping = sleep(10, c.signal); c.abort(failure); await rejects(sleeping, failure); assert(timers.size === 0);
    } finally { globalThis.setTimeout = originalSet; globalThis.clearTimeout = originalClear; }
}
main().then(() => console.log('completed'), e => { console.error(e); throw e; });
"#;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("concurrency.tsx");
    std::fs::write(&file, format!("{}\n{}", output.code, driver)).unwrap();
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(tsc)
        .args([
            "--strict",
            "--jsx",
            "react-jsx",
            "--skipLibCheck",
            "--target",
            "ES2023",
            "--module",
            "commonjs",
            "--outDir",
        ])
        .arg(dir.path().join("js"))
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    for runtime in ["bun", "node"] {
        let result = Command::new(runtime)
            .arg(dir.path().join("js/concurrency.js"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{runtime}: {}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&result.stdout).trim(),
            "completed",
            "{runtime} exited before settlement"
        );
    }
}

#[test]
fn concurrency_rejects_incompatible_callbacks() {
    let source = "fn wrong(): Promise<Array<number>> { Promise.mapConcurrent([1], 2, (n: string, signal: AbortSignal) => Promise.resolve(n)) }";
    let program = Parser::new(source).parse_program().unwrap();
    let (diagnostics, _, _, _) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().any(|d| d.severity == Severity::Error),
        "{diagnostics:?}"
    );
}
