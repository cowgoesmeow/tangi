(() => {
  type $pSchema =
    | ["boolean" | "number" | "string" | "null" | "undefined"]
    | ["literal", unknown]
    | ["array" | "option", $pSchema]
    | ["choice" | "tuple", $pSchema[]]
    | ["record", [string, $pSchema][]];
  return <T extends unknown[]>($pSchemas: $pSchema[], $pBody: (...args: T) => Promise<void>, $pPresentation: (values: unknown[]) => unknown) =>
    async ($pSeed: number, $pRuns: number) => {
      // The runner validates seed and run count before building the test entry.
      let $pState = $pSeed;
      const $pRandom = () => {
        $pState = ($pState + 0x6d2b79f5) >>> 0;
        let x = $pState;
        x = globalThis.Math.imul(x ^ (x >>> 15), x | 1);
        x ^= x + globalThis.Math.imul(x ^ (x >>> 7), x | 61);
        return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
      };

      const $pPick = (n: number) => globalThis.Math.floor($pRandom() * n);
      const $pGenerate = (s: $pSchema, size: number): unknown => {
        switch (s[0]) {
          case "boolean":
            return $pRandom() < 0.5;
          case "number":
            return $pPick(4) === 0
              ? [
                  0,
                  1,
                  -1,
                  0.5,
                  -0.5,
                  globalThis.Number.MAX_SAFE_INTEGER,
                  globalThis.Number.MIN_SAFE_INTEGER,
                ][$pPick(7)]
              : ($pRandom() * 2 - 1) * size;
          case "string":
            return globalThis.Array.from(
              { length: $pPick(globalThis.Math.min(size, 16) + 1) },
              () => ["a", "b", " ", "\n", '"', "é", "😀", "\u0000"][$pPick(8)],
            ).join("");
          case "null":
            return null;
          case "undefined":
            return undefined;
          case "literal":
            return s[1];
          case "option":
            return $pRandom() < 0.5 ? undefined : $pGenerate(s[1], size);
          case "choice":
            return $pGenerate(s[1][$pPick(s[1].length)], size);
          case "array":
            return globalThis.Array.from(
              { length: $pPick(globalThis.Math.min(size, 12) + 1) },
              () => $pGenerate(s[1], globalThis.Math.floor(size / 2)),
            );
          case "tuple":
            return s[1].map((x) => $pGenerate(x, size));
          case "record":
            return globalThis.Object.fromEntries(s[1].map(([k, t]) => [k, $pGenerate(t, size)]));
        }
      };
      const $pMatches = (s: $pSchema, v: unknown): boolean => {
        switch (s[0]) {
          case "literal":
            return globalThis.Object.is(v, s[1]);
          case "record":
            return (
              v !== null &&
              typeof v === "object" &&
              s[1].every(
                ([k, t]) =>
                  globalThis.Object.prototype.hasOwnProperty.call(v, k) &&
                  $pMatches(t, (v as Record<string, unknown>)[k]),
              )
            );
          case "tuple":
            return (
              globalThis.Array.isArray(v) &&
              v.length === s[1].length &&
              s[1].every((t, i) => $pMatches(t, v[i]))
            );
          case "array":
            return globalThis.Array.isArray(v) && v.every((x) => $pMatches(s[1], x));
          case "choice":
            return s[1].some((t) => $pMatches(t, v));
          case "option":
            return v === undefined || $pMatches(s[1], v);
          case "null":
            return v === null;
          case "boolean":
            return typeof v === "boolean";
          case "number":
            return typeof v === "number";
          case "string":
            return typeof v === "string";
          case "undefined":
            return v === undefined;
        }
      };
      const $pMinimum = (s: $pSchema): unknown => {
        switch (s[0]) {
          case "boolean":
            return false;
          case "number":
            return 0;
          case "string":
            return "";
          case "null":
            return null;
          case "undefined":
          case "option":
            return undefined;
          case "literal":
            return s[1];
          case "array":
            return [];
          case "tuple":
            return s[1].map($pMinimum);
          case "record":
            return globalThis.Object.fromEntries(s[1].map(([k, t]) => [k, $pMinimum(t)]));
          case "choice":
            return $pMinimum(s[1][0]);
        }
      };
      function* $pShrink(s: $pSchema, v: unknown): Generator<unknown> {
        switch (s[0]) {
          case "boolean":
            if (v === true) yield false;
            break;
          case "number":
            if (typeof v === "number" && v !== 0) {
              yield 0;
              const half = globalThis.Math.trunc(v / 2);
              if (half !== 0 && half !== v) yield half;
            }
            break;
          case "string":
            if (typeof v === "string" && v.length) {
              yield "";
              for (
                let n = globalThis.Math.ceil(v.length / 2);
                n > 0;
                n = globalThis.Math.floor(n / 2)
              )
                for (let i = 0; i < v.length; i += n) yield v.slice(0, i) + v.slice(i + n);
            }
            break;
          case "option":
            if (v !== undefined) {
              yield undefined;
              yield* $pShrink(s[1], v);
            }
            break;
          case "choice": {
            const i = s[1].findIndex((t) => $pMatches(t, v));
            if (i >= 0) {
              for (let j = 0; j < i; j++) yield $pMinimum(s[1][j]);
              yield* $pShrink(s[1][i], v);
            }
            break;
          }
          case "array":
            if (globalThis.Array.isArray(v)) {
              if (v.length) {
                yield [];
                for (
                  let n = globalThis.Math.ceil(v.length / 2);
                  n > 0;
                  n = globalThis.Math.floor(n / 2)
                )
                  for (let i = 0; i < v.length; i += n) yield [...v.slice(0, i), ...v.slice(i + n)];
              }
              for (let i = 0; i < v.length; i++)
                for (const x of $pShrink(s[1], v[i]))
                  yield v.map((a: unknown, j: number) => (i === j ? x : a));
            }
            break;
          case "tuple":
            if (globalThis.Array.isArray(v))
              for (let i = 0; i < v.length; i++)
                for (const x of $pShrink(s[1][i], v[i]))
                  yield v.map((a: unknown, j: number) => (i === j ? x : a));
            break;
          case "record":
            if (v !== null && typeof v === "object")
              for (const [k, t] of s[1])
                for (const x of $pShrink(t, (v as Record<string, unknown>)[k]))
                  yield { ...v, [k]: x };
            break;
        }
      }
      const $pShow = (v: unknown) =>
        globalThis.JSON.stringify($pPresentation(v as unknown[]), (_k, x: unknown) =>
          x === undefined ? { $undefined: true } : x,
        );

      const $pCheck = async (values: unknown[]) => {
        try {
          await $pBody(...(values as T));
          return undefined;
        } catch (error) {
          return error instanceof globalThis.Error
            ? error
            : new globalThis.Error(globalThis.String(error));
        }
      };
      for (let $pCase = 1; $pCase <= $pRuns; $pCase++) {
        let $pValues = $pSchemas.map((s) => $pGenerate(s, $pCase));
        let $pError = await $pCheck($pValues);
        if (!$pError) continue;
        const $pOriginal = $pShow($pValues);
        const $pFailure = $pError.message.split("; actual=")[0];
        let $pAttempts = 0;
        let $pChanged = true;
        while ($pChanged && $pAttempts < 1000) {
          $pChanged = false;
          for (let i = 0; i < $pValues.length && !$pChanged; i++) {
            for (const candidate of $pShrink($pSchemas[i], $pValues[i])) {
              if (++$pAttempts > 1000) break;
              const values = $pValues.map((x, j) => (i === j ? candidate : x));
              const error = await $pCheck(values);
              if (error && error.message.split("; actual=")[0] === $pFailure) {
                $pValues = values;
                $pError = error;
                $pChanged = true;
                break;
              }
            }
          }
        }
        throw globalThis.Object.assign(
          new globalThis.Error(
            "property failed; seed=" +
              $pSeed +
              "; case=" +
              $pCase +
              "; original=" +
              $pOriginal +
              "; minimal=" +
              $pShow($pValues) +
              "; " +
              $pError.message,
            { cause: $pError },
          ),
          { seed: $pSeed, case: $pCase, inputs: $pPresentation($pValues) },
        );
      }
    };
})();
