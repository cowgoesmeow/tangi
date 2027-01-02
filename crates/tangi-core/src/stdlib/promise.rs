use super::{StdlibFn, Type, array_of, fun, promise_of, stdlib_fn, tv};

// Each operation owns its controller. Parent listeners are removed on every exit,
// and handlers remain attached to abandoned promises so late rejection is observed.
macro_rules! bounded {
    () => {
        r#"(async <T, U>(_items: T[], _limit: number, _parent: AbortSignal | undefined, _work: (item: T, signal: AbortSignal) => Promise<U>): Promise<U[]> => {
            if (!Number.isSafeInteger(_limit) || _limit < 1) throw new RangeError("concurrency must be a positive safe integer");
            const _controller = new AbortController();
            const _signal = _controller.signal;
            let _reject: (reason: unknown) => void = () => {};
            const _stopped = new Promise<never>((_, reject) => { _reject = reject; });
            const _abort = () => { _controller.abort(_parent!.reason); _reject(_parent!.reason); };
            if (_parent?.aborted) throw _parent.reason;
            _parent?.addEventListener("abort", _abort, { once: true });
            const _out: U[] = new Array(_items.length);
            let _next = 0;
            const _run = async () => {
                while (!_signal.aborted && _next < _items.length) {
                    const _index = _next++;
                    try { _out[_index] = await _work(_items[_index], _signal); }
                    catch (_error) { _controller.abort(_error); throw _error; }
                }
            };
            try {
                await Promise.race([Promise.all(Array.from({ length: Math.min(_limit, _items.length) }, _run)), _stopped]);
                return _out;
            } finally { _parent?.removeEventListener("abort", _abort); }
        })"#
    };
}

macro_rules! retry {
    () => {
        r#"(async <T extends unknown>(_task: (signal: AbortSignal) => Promise<T>, _attempts: number, _parent: AbortSignal | undefined): Promise<T> => {
            if (!Number.isSafeInteger(_attempts) || _attempts < 1) throw new RangeError("attempts must be a positive safe integer");
            const _controller = new AbortController();
            const _signal = _controller.signal;
            let _reject: (reason: unknown) => void = () => {};
            const _stopped = new Promise<never>((_, reject) => { _reject = reject; });
            const _abort = () => { _controller.abort(_parent!.reason); _reject(_parent!.reason); };
            if (_parent?.aborted) throw _parent.reason;
            _parent?.addEventListener("abort", _abort, { once: true });
            let _timer: ReturnType<typeof setTimeout> | undefined;
            try {
                const _run = async () => {
                    for (let _attempt = 0; ; _attempt++) {
                        _signal.throwIfAborted();
                        try { return await _task(_signal); }
                        catch (_error) { if (_signal.aborted || _attempt + 1 === _attempts) throw _error; }
                        // A chain of immediately rejected promises must not starve the deadline.
                        await new Promise<void>(resolve => { _timer = setTimeout(resolve, 0); });
                    }
                };
                return await Promise.race([Promise.resolve().then(_run), _stopped]);
            } finally {
                clearTimeout(_timer);
                _parent?.removeEventListener("abort", _abort);
            }
        })"#
    };
}

#[rustfmt::skip]
pub fn register(fns: &mut Vec<StdlibFn>) {
    let t = tv(0);
    let u = tv(1);
    let signal = Type::Named("AbortSignal".to_string());
    let worker = fun(vec![t.clone(), signal.clone()], promise_of(u.clone()));
    let task = fun(vec![signal.clone()], promise_of(t.clone()));

    fns.extend([
        stdlib_fn!("Promise", "await", [promise_of(t.clone())], t.clone(), "(await $0)"),
        stdlib_fn!("Promise", "all", [array_of(promise_of(t.clone()))], promise_of(array_of(t.clone())), "Promise.all($0)"),
        stdlib_fn!("Promise", "race", [array_of(promise_of(t.clone()))], promise_of(t.clone()), "Promise.race($0)"),
        stdlib_fn!("Promise", "any", [array_of(promise_of(t.clone()))], promise_of(t.clone()), "Promise.any($0)"),
        stdlib_fn!(
            "Promise", "allSettled",
            [array_of(promise_of(t.clone()))],
            promise_of(array_of(Type::TsUnion(vec![
                Type::Record(vec![("status".into(), Type::StringLiteral("fulfilled".into())), ("value".into(), t.clone())]),
                Type::Record(vec![("status".into(), Type::StringLiteral("rejected".into())), ("reason".into(), Type::Unknown)]),
            ]))),
            "Promise.allSettled($0)"
        ),
        stdlib_fn!("Promise", "resolve", [t.clone()], promise_of(t.clone()), "Promise.resolve($0)"),
        stdlib_fn!("Promise", "reject", [u.clone()], promise_of(t.clone()), "Promise.reject($0)"),
        stdlib_fn!("Promise", "props", [t.clone()], promise_of(t.clone()), "Promise.props($0)"),
        stdlib_fn!("Promise", "ignore", [promise_of(t.clone())], Type::Unit, "void $0.catch(() => {})"),
        stdlib_fn!("Promise", "detach", [promise_of(t.clone()), fun(vec![Type::Unknown], Type::Unknown)], Type::Unit, "void $0.catch($1).catch(_error => { queueMicrotask(() => { throw _error; }); })"),
        stdlib_fn!("AbortSignal", "aborted", [signal.clone()], Type::Bool, "$0.aborted"),
        stdlib_fn!("AbortSignal", "throwIfAborted", [signal.clone()], Type::Unit, "$0.throwIfAborted()"),
        stdlib_fn!("Promise", "delay", [Type::Number], promise_of(Type::Unit), "new Promise(_r => setTimeout(_r, $0))"),
        stdlib_fn!("Promise", "mapConcurrent", [array_of(t.clone()), Type::Number, worker.clone()], promise_of(array_of(u.clone())), concat!(bounded!(), "($0, $1, undefined, $2)")),
        stdlib_fn!("Promise", "mapConcurrentWithSignal", [array_of(t.clone()), Type::Number, signal.clone(), worker], promise_of(array_of(u.clone())), concat!(bounded!(), "($0, $1, $2, $3)")),
        stdlib_fn!("Promise", "retry", [task.clone(), Type::Number], promise_of(t.clone()), concat!(retry!(), "($0, $1, undefined)")),
        stdlib_fn!("Promise", "retryWithSignal", [task.clone(), Type::Number, signal.clone()], promise_of(t.clone()), concat!(retry!(), "($0, $1, $2)")),
        stdlib_fn!("Promise", "timeout", [task, Type::Number], promise_of(t.clone()), r#"(async <T extends unknown>(_task: (signal: AbortSignal) => Promise<T>, _ms: number): Promise<T> => {
            if (!Number.isFinite(_ms) || _ms < 0 || _ms > 2147483647) throw new RangeError("timeout must be between 0 and 2147483647 milliseconds");
            const _controller = new AbortController();
            let _timer: ReturnType<typeof setTimeout> | undefined;
            try {
                return await Promise.race([
                    Promise.resolve().then(() => _task(_controller.signal)),
                    new Promise<never>((_, reject) => {
                        _timer = setTimeout(() => {
                            const _error = new Error("Operation timed out");
                            _error.name = "TimeoutError";
                            _controller.abort(_error);
                            reject(_error);
                        }, _ms);
                    }),
                ]);
            } finally { clearTimeout(_timer); }
        })($0, $1)"#),
        stdlib_fn!("Promise", "delayWithSignal", [Type::Number, signal], promise_of(Type::Unit), r#"((_ms: number, _signal: AbortSignal): Promise<void> => new Promise((_resolve, _reject) => {
            if (!Number.isFinite(_ms) || _ms < 0 || _ms > 2147483647) { _reject(new RangeError("delay must be between 0 and 2147483647 milliseconds")); return; }
            if (_signal.aborted) { _reject(_signal.reason); return; }
            const _abort = () => { clearTimeout(_timer); _signal.removeEventListener("abort", _abort); _reject(_signal.reason); };
            const _timer = setTimeout(() => { _signal.removeEventListener("abort", _abort); _resolve(); }, _ms);
            _signal.addEventListener("abort", _abort, { once: true });
        }))($0, $1)"#),
    ]);
}
