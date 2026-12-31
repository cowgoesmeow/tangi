import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

// Read the compiler registry rather than maintaining a second API inventory.
const root = resolve(process.env.TANGI_ROOT ?? "..", "crates/tangi-core/src/stdlib/");
function split(text: string): string[] {
  const parts: string[] = [];
  let depth = 0,
    quoted = false,
    escaped = false,
    start = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quoted) {
      if (escaped) escaped = false;
      else if (c === "\\") escaped = true;
      else if (c === '"') quoted = false;
    } else if (c === '"') quoted = true;
    else if ("([{".includes(c)) depth++;
    else if (")]}".includes(c)) depth--;
    else if (c === "," && depth === 0) {
      parts.push(text.slice(start, i).trim());
      start = i + 1;
    }
  }
  const last = text.slice(start).trim();
  if (last) parts.push(last);
  return parts;
}
function type(expression: string): string {
  const s = expression.trim();
  const primitives: Record<string, string> = {
    "Type::Number": "number",
    "Type::String": "string",
    "Type::Bool": "boolean",
    "Type::Unit": "()",
    "Type::Unknown": "unknown",
    "Type::Null": "null",
    "t.clone()": "T",
    "u.clone()": "U",
    t: "T",
    key: "number | string",
    "key.clone()": "number | string",
    comparator: "(T, T) -> number",
    "comparator.clone()": "(T, T) -> number",
    signal: "AbortSignal",
    "signal.clone()": "AbortSignal",
    worker: "(T, AbortSignal) -> Promise<U>",
    "worker.clone()": "(T, AbortSignal) -> Promise<U>",
    task: "(AbortSignal) -> Promise<T>",
    "task.clone()": "(AbortSignal) -> Promise<T>",
    "response.clone()": "Response",
    "error.clone()": "Error",
    "re()": "RegExp",
    "url()": "URL",
    "usp()": "URLSearchParams",
    "pair()": "(string, string)",
  };
  if (primitives[s]) return primitives[s];
  const generic = /^tv\((\d+)\)$/.exec(s);
  if (generic) return ["T", "U", "V"][Number(generic[1])];
  const named = /^Type::Named\("([^"]+)"\.to_string\(\)\)$/.exec(s);
  if (named) return named[1];
  const tuple = /^Type::(Tuple|TsUnion)\(vec!\[([\s\S]*)\]\)$/.exec(s);
  if (tuple) {
    const items = split(tuple[2]).map(type);
    return tuple[1] === "Tuple" ? `(${items.join(", ")})` : items.join(" | ");
  }
  const fn = /^fun\(vec!\[([\s\S]*)\],\s*([\s\S]*)\)$/.exec(s);
  if (fn) return `(${split(fn[1]).map(type).join(", ")}) -> ${type(fn[2])}`;
  const wrapper =
    /^(array_of|option_of|result_of|map_of|record_of|set_of|promise_of)\(([\s\S]*)\)$/.exec(s);
  if (wrapper) {
    const names: Record<string, string> = {
      array_of: "Array",
      option_of: "Option",
      result_of: "Result",
      map_of: "Map",
      record_of: "Record",
      set_of: "Set",
      promise_of: "Promise",
    };
    return `${names[wrapper[1]]}<${split(wrapper[2]).map(type).join(", ")}>`;
  }
  throw new Error(`Unknown compiler type: ${s}`);
}
const descriptions: Record<string, string> = {
  explore:
    "Explore every reachable state in breadth-first order. Return the number visited or throw with a shortest failing action list.",
  replay:
    "Follow one list of action IDs, checking each state. Return the final state or throw at the first failure.",
  requires: "Check an input assumption. False throws with the supplied label.",
  ensures: "Check a result before returning it. False throws with the supplied label.",
  invariant: "Check a state rule at this point. Repeat it after each transition.",
  integers:
    "Check signed 16-bit integers using a uint32 seed and 1–10,000 cases. Shrink the first failure.",
  arrays:
    "Check arrays of up to 16 signed integers, starting empty. Supply a uint32 seed and 1–10,000 cases.",
  sort: "Return a copy sorted numerically in ascending order.",
  sortBy: "Sort a copy by a numeric or string key.",
  sortWith: "Sort a copy with one comparator or a list. A tie advances to the next comparator.",
  asc: "Build a comparator that puts smaller keys first.",
  desc: "Build a comparator that puts larger keys first.",
  eq: "Compare collection contents rather than object identity.",
  unwrapOrDefault: "Construct a fresh default record only when the option is absent.",
  map: "Transform each contained value with a callback.",
  filter: "Keep values for which the predicate returns true.",
  count: "Count values satisfying a predicate.",
  find: "Return the first matching value, or None.",
  findMap: "Return the first Some produced by the callback, or None.",
  findIndex: "Return the first matching index, or None (not -1).",
  flatMap: "Transform and flatten one layer of the same container.",
  at: "Read an array index; out-of-range access returns None.",
  contains: "Test whether the receiver contains the supplied value.",
  indexOf: "Find the first structurally equal value; return its index or None.",
  head: "Return the first element, or None for an empty array.",
  last: "Return the last element, or None for an empty array.",
  take: "Return the first n elements.",
  drop: "Return the elements after the first n.",
  reverse: "Return a reversed copy, leaving the input unchanged.",
  reduce: "Fold left with a callback and an initial accumulator (the last argument).",
  length: "Return the length of the receiver.",
  concat: "Combine two arrays without changing either input.",
  append: "Return a new array with the value at the end.",
  prepend: "Return a new array with the value at the beginning.",
  any: "Return the first success, or combine failure information when none succeeds.",
  all: "Collect all successful values, stopping at the first missing value or error.",
  sum: "Add the numbers; an empty array sums to zero.",
  join: "Join strings with the supplied separator.",
  isEmpty: "Test whether the receiver contains no elements.",
  chunk:
    "Split into chunks of the supplied size; invalid or non-positive sizes return an empty array.",
  unique: "Remove duplicates using JavaScript Set equality, keeping first occurrences.",
  uniqueBy: "Keep the first value for each callback key, using JavaScript Set equality.",
  groupBy:
    "Group elements into a record by the callback's string key; requires Object.groupBy support.",
  toMap: "Build a Map from key/value pairs in one pass. Later entries replace earlier values.",
  indexBy: "Index items in a Map by key. The last item for a duplicate key wins.",
  zip: "Combine two containers into pairs.",
  from: "Map an array with a callback receiving both value and index.",
  mapResult: "Map with a Result callback, stopping at the first Err.",
  filterMap: "Map each element and discard None results.",
  partition: "Split values into two arrays.",
  partitionMap: "Map each element into a Result and collect Ok and Err values separately.",
  flatten: "Remove one layer of nesting.",
  findLast: "Return the last matching element, or None; requires Array.findLast support.",
  takeWhile: "Take the leading elements while the predicate is true.",
  dropWhile: "Skip the leading elements while the predicate is true.",
  intersperse: "Insert a separator between adjacent elements.",
  guard: "Select a fallback or compute a value from the successful case.",
  log: "Write values to the console.",
  warn: "Write a warning to the console.",
  error: "Write an error to the console.",
  info: "Write informational values to the console.",
  debug: "Write debug values to the console.",
  time: "Start a console timer with the supplied label.",
  timeEnd: "End the labeled console timer and print its duration.",
  now: "Create a Date for the current instant.",
  year: "Read the local calendar year.",
  month: "Read the local calendar month, numbered 1 through 12.",
  day: "Read the local day of the month.",
  hour: "Read the local hour, numbered 0 through 23.",
  minute: "Read the local minute.",
  second: "Read the local second.",
  millis: "Read milliseconds since the Unix epoch.",
  fromMillis: "Create a Date from milliseconds since the Unix epoch.",
  toIso: "Format a Date as an ISO timestamp in UTC; invalid dates throw.",
  get: "Look up a key, returning None when it is absent.",
  post: "POST a JSON-encoded body. Network exceptions become Err; HTTP error statuses remain Ok responses.",
  put: "PUT a JSON-encoded body. Network exceptions become Err; HTTP error statuses remain Ok responses.",
  delete: "Send DELETE. Network exceptions become Err; HTTP error statuses remain Ok responses.",
  json: "Read a response as JSON, returning parsing failures as Err. The value is unknown until narrowed.",
  text: "Read a response as text, returning reading failures as Err.",
  stringify:
    "Serialize a value. A missing top-level result is None. Native errors such as cycles still throw.",
  parse: "Parse input into a value; consult the return type for its failure representation.",
  empty: "Create an empty collection; its element types are inferred from context.",
  fromArray: "Create a collection from an array.",
  set: "Return a copy of the map with the key assigned to the value.",
  remove: "Return a copy with the supplied key or element removed.",
  has: "Test whether the key or element is present.",
  keys: "Return all keys as an array.",
  values: "Collect the contained values into an array.",
  entries: "Return key–value pairs as an array of tuples.",
  size: "Return the number of entries.",
  merge: "Merge two maps; keys in the second map replace keys in the first.",
  mapValues: "Transform values with a callback receiving value first, then key.",
  floor: "Round down to the nearest integer.",
  ceil: "Round up to the nearest integer.",
  round: "Round to the nearest integer using JavaScript Math.round semantics.",
  abs: "Return the absolute value.",
  min: "Return the smaller of two numbers.",
  max: "Return the larger of two numbers.",
  pow: "Raise the first number to the power of the second.",
  sqrt: "Return the square root.",
  sign: "Return the sign (-1, 0, or 1), preserving JavaScript NaN and signed-zero behavior.",
  trunc: "Remove the fractional part, rounding toward zero.",
  sin: "Return the sine of an angle in radians.",
  cos: "Return the cosine of an angle in radians.",
  tan: "Return the tangent of an angle in radians.",
  random: "Return a pseudorandom number greater than or equal to zero and less than one.",
  clamp: "Clamp a number between the second (minimum) and third (maximum) arguments.",
  isFinite: "Test whether a number is finite, without coercion.",
  isInteger: "Test whether a number is an integer.",
  toFixed: "Format with the supplied number of fractional digits.",
  toString: "Convert the receiver to its string representation.",
  unwrapOr: "Return the successful value or the supplied fallback.",
  unwrapOrElse: "Return the successful value or invoke the fallback callback.",
  isSome: "Test whether an Option contains a value.",
  isNone: "Test whether an Option is None.",
  toResult: "Convert Some to Ok, or None to Err with the supplied error.",
  toResultElse: "Convert Some to Ok, computing an error lazily for None.",
  or: "Use the first successful container, otherwise the second.",
  mapOr: "Map the successful value, otherwise use the supplied fallback.",
  inspect: "Call a side-effect callback on a successful value and return the original container.",
  toErr: "Convert Some(error) to Err(error), or None to Ok(()).",
  orElse: "Keep the successful container or lazily compute an alternative.",
  fromNullable: "Convert null to None; other values become Some.",
  toNullable: "Convert None to null; Some yields its value.",
  tap: "Call a side-effect callback and return the original value.",
  await: "Await a promise; the enclosing function becomes async.",
  race: "Settle with the first promise to settle, whether fulfilled or rejected.",
  allSettled:
    "Wait for every promise and return an array of Results; rejection reasons become Error values.",
  resolve: "Create a fulfilled promise from a value.",
  reject: "Create a rejected promise; the success type is inferred from context.",
  delay: "Resolve with unit after a delay in milliseconds.",
  compile: "Compile a regular expression and flags; invalid patterns become Err(ParseError).",
  test: "Test whether the regular expression matches the string; global/sticky expressions advance lastIndex.",
  exec: "Return None for no match. Unmatched groups keep their position as None; empty captures are present. Global and sticky matches advance lastIndex.",
  source: "Read the regular expression's pattern source.",
  flags: "Read the regular expression's flags.",
  mapErr: "Transform the Err value, leaving Ok unchanged.",
  withError:
    "Replace any error with a value evaluated at the call site. Use mapErr for lazy conversion.",
  isOk: "Test whether a Result is Ok.",
  isErr: "Test whether a Result is Err.",
  toOption: "Convert Ok(value) to Some(value), discarding Err as None.",
  inspectErr: "Call a side-effect callback on the error and return the original Result.",
  collect: "Collect all Ok values, or return every error in an Err array.",
  toArray: "Convert the receiver to an array.",
  add: "Return a new set including the value.",
  union: "Return a new set containing elements from either input.",
  intersect: "Return a new set containing elements in both inputs.",
  diff: "Return a new set containing elements in the first input but not the second.",
  trim: "Remove whitespace from both ends.",
  trimStart: "Remove leading whitespace.",
  trimEnd: "Remove trailing whitespace.",
  split: "Split a string by the supplied separator.",
  replace: "Replace the first occurrence of a literal string.",
  replaceAll: "Replace every occurrence of a literal string.",
  startsWith: "Test whether a string starts with the supplied prefix.",
  endsWith: "Test whether a string ends with the supplied suffix.",
  toUpperCase: "Convert to uppercase using JavaScript Unicode case conversion.",
  toLowerCase: "Convert to lowercase using JavaScript Unicode case conversion.",
  slice: "Extract a string from the start index up to, but not including, the end index.",
  padStart: "Pad the start to the target length using the supplied string.",
  padEnd: "Pad the end to the target length using the supplied string.",
  repeat: "Repeat a string the supplied number of times.",
  localeCompare: "Compare two strings using the host locale's collation rules.",
  href: "Read the complete serialized URL.",
  origin: "Read the URL's origin.",
  protocol: "Read the URL's protocol, including its trailing colon.",
  host: "Read the hostname and optional port.",
  hostname: "Read the URL's hostname without its port.",
  port: "Read the explicit port, or an empty string for the default port.",
  pathname: "Read the URL's path.",
  search: "Read the query string including its leading question mark, or an empty string.",
  hash: "Read the fragment including its leading hash, or an empty string.",
  searchParams: "Read the URL's live query-parameter view; Tangi exposes read-only operations.",
  getAll: "Return all values for the named query parameter, or an empty array.",
};
const overrides: Record<string, string> = {
  "Debug.inspect": "Log the location and a redacted view, then return the original value.",
  "Array.any": "Test whether at least one element satisfies the predicate.",
  "Array.all": "Test whether every element satisfies the predicate; true for an empty array.",
  "Array.zip": "Pair elements by index, stopping at the shorter input.",
  "Array.partition": "Return a tuple of matching elements first and non-matching elements second.",
  "Array.contains": "Test for a structurally equal element, including nested arrays and records.",
  "String.contains": "Test whether a string includes the supplied substring.",
  "String.length": "Return the number of UTF-16 code units, not Unicode code points.",
  "String.toArray": "Split into Unicode code points, unlike UTF-16 indexing.",
  "Date.from":
    "Create a Date using JavaScript date-string parsing; invalid input produces an invalid Date, not a Result.",
  "Math.log": "Return the natural logarithm.",
  "Http.get": "Send GET. Network exceptions become Err; HTTP error statuses remain Ok responses.",
  "Number.parse":
    "Parse a number; blank or NaN input becomes Err(ParseError). JavaScript numeric syntax is accepted.",
  "JSON.parse":
    "Parse JSON as the inferred type T; syntax errors become Err(ParseError). This does not validate T's shape at runtime.",
  "URL.parse": "Parse an absolute URL; invalid input becomes Err(ParseError).",
  "URLSearchParams.parse":
    "Parse a query string. Accepts arbitrary input and does not return a Result.",
  "Promise.all": "Wait for every promise; reject as soon as any promise rejects.",
  "Promise.any": "Fulfill with the first fulfilled promise; reject if every input rejects.",
  "Promise.mapConcurrent":
    "Run at most the given number of workers at once and preserve input order. Rejection aborts siblings.",
  "Promise.mapConcurrentWithSignal":
    "Bound concurrent work and stop scheduling when the parent signal aborts.",
  "Promise.retry":
    "Retry rejected tasks sequentially. The attempt limit includes the first call. An Err is a value.",
  "Promise.retryWithSignal": "Retry rejected tasks until the attempt limit or parent cancellation.",
  "Promise.timeout":
    "Abort the task signal and reject with TimeoutError when the millisecond deadline expires.",
  "Promise.delayWithSignal": "Wait the specified milliseconds or reject when the signal aborts.",
  "AbortSignal.aborted": "Check whether cancellation has been requested.",
  "AbortSignal.throwIfAborted": "Throw the signal's reason if cancellation has been requested.",
  "Option.any": "Return the first Some, or None if no value is present.",
  "Option.filter": "Keep Some only if its value satisfies the predicate.",
  "Result.filter":
    "Keep Ok only if its value satisfies the predicate; otherwise return the supplied error.",
  "Result.partition":
    "Return a tuple of all Ok values first and all Err values second. Skip holes; visit inherited indices.",
  "Result.values": "Collect Ok values, discarding errors.",
  "Option.values": "Collect Some values, discarding None.",
  "Map.values": "Return map values in insertion order.",
  "Record.values": "Return the record's own enumerable string-keyed values.",
  "URLSearchParams.values": "Return query parameter values in order, preserving duplicates.",
  "Map.filter": "Keep entries whose callback (value, key) returns true.",
  "Result.flatMap": "Transform Ok with a Result-returning callback; preserve Err unchanged.",
  "Option.flatMap": "Transform Some with an Option-returning callback; preserve None unchanged.",
  "Bool.guard": "If true invoke the third argument; if false return the second argument.",
};
const entries: { module: string; name: string; signature: string; description: string }[] = [];
for (const file of readdirSync(root)
  .filter((f) => f.endsWith(".rs") && f !== "mod.rs")
  .sort()) {
  const source = readFileSync(resolve(root, file), "utf8");
  for (const match of source.matchAll(/stdlib_fn!\(/g)) {
    const start = match.index! + match[0].length;
    let depth = 1,
      quoted = false,
      escaped = false,
      end = start;
    for (; end < source.length; end++) {
      const c = source[end];
      if (quoted) {
        if (escaped) escaped = false;
        else if (c === "\\") escaped = true;
        else if (c === '"') quoted = false;
      } else if (c === '"') quoted = true;
      else if (c === "(") depth++;
      else if (c === ")" && --depth === 0) break;
    }
    const args = split(source.slice(start, end));
    const module = JSON.parse(args[0]) as string,
      name = JSON.parse(args[1]) as string;
    const variadic = args.length === 4;
    const parameters = variadic ? "...args" : split(args[2].slice(1, -1)).map(type).join(", ");
    const signature = `${module}.${name}(${parameters}) -> ${type(args[variadic ? 2 : 3])}`;
    const description = overrides[`${module}.${name}`] ?? descriptions[name];
    if (!description) throw new Error(`Missing description: ${module}.${name}`);
    const lifted =
      (module === "Result" || module === "Option") &&
      (["map", "flatMap", "orElse"].includes(name) || (module === "Result" && name === "mapErr"));
    if (lifted) {
      entries.push({
        module,
        name,
        signature,
        description:
          description +
          " Dot calls are supported. A promised receiver or callback result lifts the container into a promise.",
      });
      continue;
    }
    entries.push({ module, name, signature, description });
  }
}
writeFileSync(
  new URL("../../.compiler/api.json", import.meta.url),
  JSON.stringify(entries, null, 2) + "\n",
);
console.log(
  `Generated ${entries.length} signatures in ${new Set(entries.map((f) => f.module)).size} modules from the compiler registry.`,
);
