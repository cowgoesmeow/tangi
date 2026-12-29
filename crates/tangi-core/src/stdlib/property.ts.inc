(<T extends number | number[]>(seed: number, cases: number, predicate: (input: T) => boolean, scalar: boolean): void => {
  if (!globalThis.Number.isInteger(seed) || seed < 0 || seed > 4294967295 || !globalThis.Number.isInteger(cases) || cases < 1 || cases > 10000) {
    throw new globalThis.RangeError("Property: expected a uint32 seed and 1..10000 cases");
  }
  let state = seed;
  const draw = () => state = (globalThis.Math.imul(state, 1664525) + 1013904223) >>> 0;
  const sample = (xs: number[]) => scalar ? xs[0]! : xs.slice();
  const failure = (xs: number[]) => {
    try {
      const ok = predicate(sample(xs) as T);
      return ok === true ? null : ok === false ? "predicate returned false" : "expected a synchronous boolean";
    } catch (error) {
      try {
        return error instanceof globalThis.Error ? error.name + ": " + error.message : "threw: " + globalThis.String(error);
      } catch {
        return "unprintable thrown value";
      }
    }
  };
  for (let i = 0; i < cases; i++) {
    const size = scalar ? 1 : i === 0 ? 0 : draw() % 17;
    const initial = scalar && i >= 1 && i <= 5
      ? [[-1, 0, 1, -32768, 32767][i - 1]!]
      : globalThis.Array.from({length: size}, () => (draw() >>> 16) - 32768);
    const reason = failure(initial);
    if (reason === null) continue;
    let best = initial;
    if (!scalar) {
      for (let j = 0; j < best.length;) {
        const shorter = best.slice(0, j).concat(best.slice(j + 1));
        if (failure(shorter) === reason) best = shorter;
        else j++;
      }
    }
    for (let j = 0; j < best.length; j++) {
      let step = globalThis.Math.abs(best[j]!);
      while (step > 0) {
        const smaller = best.slice();
        smaller[j] = best[j]! - globalThis.Math.sign(best[j]!) * step;
        if (failure(smaller) === reason) best = smaller;
        step = globalThis.Math.min(step === 1 ? 0 : globalThis.Math.ceil(step / 2), globalThis.Math.abs(best[j]!));
      }
    }
    throw new globalThis.Error("Property." + (scalar ? "integers" : "arrays") + " seed=" + seed + " case=" + (i + 1) + " original=" + globalThis.JSON.stringify(sample(initial)) + " reduced=" + globalThis.JSON.stringify(sample(best)) + ": " + reason);
  }
})