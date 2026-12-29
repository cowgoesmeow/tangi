((states: number, actions: number, initial: number, step: (state: number, action: number) => number, valid: (state: number) => boolean, trace: number[] | null): number => {
  const inside = (n: number, limit: number) => (n | 0) === n && n >= 0 && n < limit;
  if (!inside(states, 4097) || !states || !inside(actions, 65) || !actions || !inside(initial, states)) {
    throw new globalThis.RangeError("Model: expected 1..4096 states, 1..64 actions and an in-range initial state");
  }
  const parent: number[] = [];
  const via: number[] = [];
  let position = 0;
  const fail = (state: number, action: number, reason: string): never => {
    const path = trace === null ? [] : trace.slice(0, position);
    if (trace === null) {
      for (let cursor = state; cursor !== initial; cursor = parent[cursor]!) path.push(via[cursor]!);
      path.reverse();
    }
    if (action >= 0) path.push(action);
    throw new globalThis.Error("Model initial=" + initial + " actions=[" + path.join(",") + "] state=" + state + ": " + reason);
  };
  const describe = (error: unknown) => {
    try { return "threw: " + error; } catch { return "unprintable thrown value"; }
  };
  const check = (state: number) => {
    let ok: boolean;
    try { ok = valid(state); } catch (e) { return fail(state, -1, describe(e)); }
    if (ok !== true) fail(state, -1, "invariant failed");
  };
  const advance = (state: number, action: number) => {
    let next: number;
    try { next = step(state, action); } catch (e) { return fail(state, action, describe(e)); }
    if (!inside(next, states)) return fail(state, action, "transition returned an invalid state");
    return next === 0 ? 0 : next;
  };
  let current = initial === 0 ? 0 : initial;
  check(current);
  if (trace !== null) {
    for (const action of trace) {
      if (!inside(action, actions)) fail(current, -1, "invalid replay action at index " + position);
      current = advance(current, action === 0 ? 0 : action);
      position++;
      check(current);
    }
    return current;
  }
  const queue = [current];
  parent[current] = current;
  for (let head = 0; head < queue.length; head++) {
    current = queue[head]!;
    for (let action = 0; action < actions; action++) {
      const next = advance(current, action);
      if (parent[next] !== undefined) continue;
      parent[next] = current;
      via[next] = action;
      check(next);
      queue.push(next);
    }
  }
  return queue.length;
})