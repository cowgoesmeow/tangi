(<T extends number | number[]>(seed: number, cases: number, predicate: (input: T) => boolean, scalar: boolean): void => {
  if ((seed >>> 0) !== seed || (cases | 0) !== cases || cases < 1 || cases > 10000) {
    throw new globalThis.RangeError("Property: expected a uint32 seed and 1..10000 cases");
  }
  let state = seed;
  // The maximum product plus increment fits exactly in a JS safe integer.
  const draw = () => state = (state * 1664525 + 1013904223) >>> 0;
  const magnitude = (n: number) => n < 0 ? -n : n;
  const show = (xs: number[]) => scalar ? "" + xs[0] : "[" + xs.join(",") + "]";
  const sample = (xs: number[]) => scalar ? xs[0]! : xs.slice();
  const failure = (xs: number[]) => {
    try {
      const ok = predicate(sample(xs) as T);
      return ok === true ? null : ok === false ? "predicate returned false" : "expected a synchronous boolean";
    } catch (error) {
      try {
        return "threw: " + error;
      } catch {
        return "unprintable thrown value";
      }
    }
  };
  for (let i = 0; i < cases; i++) {
    const size = scalar ? 1 : i === 0 ? 0 : draw() % 17;
    const initial: number[] = [];
    if (scalar && i >= 1 && i <= 5) initial.push([-1, 0, 1, -32768, 32767][i - 1]!);
    else for (let j = 0; j < size; j++) initial.push((draw() >>> 16) - 32768);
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
      let step = magnitude(best[j]!);
      while (step > 0) {
        const smaller = best.slice();
        smaller[j] = best[j]! + (best[j]! < 0 ? step : -step);
        if (failure(smaller) === reason) best = smaller;
        step = step === 1 ? 0 : (step + 1) >>> 1;
        if (step > magnitude(best[j]!)) step = magnitude(best[j]!);
      }
    }
    throw new globalThis.Error("Property." + (scalar ? "integers" : "arrays") + " seed=" + seed + " case=" + (i + 1) + " original=" + show(initial) + " reduced=" + show(best) + ": " + reason);
  }
})