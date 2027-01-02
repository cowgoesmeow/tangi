export interface LibraryExample {
  module: string;
  title: string;
  source: string;
  expected: string;
  fixture?: "response" | "record" | "schema";
}

// The same validator runs at build time and in the isolated browser runner.
export function digitsSchema() {
  return {
    "~standard": {
      version: 1,
      vendor: "local",
      validate: (input: unknown) =>
        typeof input === "string" && /^[0-9]+$/.test(input)
          ? { value: Number(input) }
          : { issues: [{ message: "Enter a whole number" }] },
    },
  };
}

// Only these reviewed programs are compiled/executed. The reference has no code-input evaluator.
export const examples: LibraryExample[] = [
  {
    module: "Object",
    title: "Distinguish a missing stock count from a present zero",
    source: `export fn sample(): boolean { Object.hasOwn({ tea: 0 }, "tea") }`,
    expected: "true",
  },
  {
    module: "Reflect",
    title: "Count the fields supplied in an update, including symbol keys",
    source: `export fn sample(): number { Array.length(Reflect.ownKeys({ tea: 0, coffee: 6 })) }`,
    expected: "2",
  },
  {
    module: "StandardSchema",
    title: "Decode a form field with the schema the caller supplies",
    source: `type Digits = Record<"~standard", {
    version: 1,
    vendor: string,
    validate: (unknown) -> { value: number } | { issues: Array<{ message: string }> },
}>

export async fn sample(schema: Digits) {
    match StandardSchema.validate(schema, "42") |> await {
        Ok(count) -> count,
        Err(_) -> 0,
    }
}`,
    fixture: "schema",
    expected: "42",
  },
  {
    module: "Boolean",
    title: "Read a disabled feature flag without treating every string as true",
    source: `export fn sample(): boolean { Result.unwrapOr(Boolean.parse(" false "), true) }`,
    expected: "false",
  },
  {
    module: "BigInt",
    title: "Keep a customer ID larger than the largest safe number",
    source: `export fn sample() { BigInt.parse("9007199254740993").orThrow((error) => Error.fromUnknown(error.message)) }`,
    expected: "9007199254740993",
  },
  {
    module: "Error",
    title: "Read a useful message when a library throws a string",
    source: `export fn sample(): string { Error.message(Error.fromUnknown("offline")) }`,
    expected: "offline",
  },
  {
    module: "Mutation",
    title: "Count only the keys sent in a profile edit",
    source: `#[derive(Patch)]
struct Profile { name: string, city: Option<string> }
export fn sample() {
    const edit: Mutation<Profile> = { city: None }
    Mutation.keys(edit)
}`,
    expected: "city",
  },
  {
    module: "Changes",
    title: "Restore the old delivery count from an audit record",
    source: `#[derive(Patch)]
struct Order { count: number }
export fn sample() {
    const current = Order { count: 4 }
    const edits = Order.diff(Order { count: 2 }, current)
    current.patch(Changes.reverse(edits)).count
}`,
    expected: "2",
  },
  {
    module: "Change",
    title: "Show the old price on a receipt",
    source: `export fn sample() { Change.reverse({ before: 12, after: 10 }) }`,
    expected: "12",
  },
  {
    module: "FieldMutation",
    title: "Keep an existing preference when no choice was submitted",
    source: `export fn sample() {
    const choice: Option<string> = None
    FieldMutation.fromOption(choice, onNone: FieldMutation.unchanged()).tag
}`,
    expected: "Unchanged",
  },
  {
    module: "AbortSignal",
    title: "Skip a cancelled attempt",
    source: `fn attempt(signal: AbortSignal): Promise<string> {
    AbortSignal.throwIfAborted(signal)
    Promise.resolve("ready")
}
export fn sample(): Promise<string> {
    Promise.retry(attempt, 2)
}`,
    expected: "ready",
  },
  {
    module: "Array",
    title: "Transform, filter, and total",
    source: `export fn sample(): number {
    const doubled = Array.map([1, 2, 3, 4], (n) => n * 2)
    Array.sum(Array.filter(doubled, (n) => n > 4))
}`,
    expected: "14",
  },
  {
    module: "Bool",
    title: "Compute a branch lazily",
    source: `export fn sample(): string {
    Bool.guard(true, "closed", () => "open")
}`,
    expected: "open",
  },
  {
    module: "Compare",
    title: "Handle urgent requests first, oldest first on ties",
    source: `struct Ticket { priority: number, arrival: number }
export fn sample(): number {
    const queue = [Ticket { priority: 1, arrival: 1 }, Ticket { priority: 2, arrival: 4 }, Ticket { priority: 2, arrival: 3 }]
    const sorted = Array.sortWith(queue, [Compare.desc((t) => t.priority), Compare.asc((t) => t.arrival)])
    match sorted[0] { Some(ticket) -> ticket.arrival, None -> 0 }
}`,
    expected: "3",
  },
  {
    module: "Secret",
    title: "Keep the token out of a serialized request log",
    source: `export fn sample(): string {
    const token = Secret.wrap("demo-token")
    JSON.stringify(token) |> Option.unwrapOr("unavailable")
}`,
    expected: '"[REDACTED]"',
  },
  {
    module: "Debug",
    title: "Trace a payment without printing its token",
    source: `struct Payment { amount: number, #[sensitive] token: string }
export fn sample(): number {
    const payment = Payment { amount: 24, token: "hidden-token" }
    Debug.inspect(payment).amount
}`,
    expected: "24",
  },
  {
    module: "Console",
    title: "Print a diagnostic",
    source: `export fn sample(): string {
    Console.log("Hello from Tangi")
    "logged"
}`,
    expected: "logged",
  },
  {
    module: "Contract",
    title: "Catch a negative inventory count",
    source: `export fn sample(): number {
    const remaining = 7 - 3
    Contract.invariant(remaining >= 0, "negative stock")
    remaining
}`,
    expected: "4",
  },
  {
    module: "Model",
    title: "Count reachable settings of an on/off switch",
    source: `export fn sample(): number {
    Model.explore(2, 1, 0, (state, _) => 1 - state, (state) => state <= 1)
}`,
    expected: "2",
  },
  {
    module: "Property",
    title: "Check that reversing twice restores the list",
    source: `export fn sample(): string {
    Property.arrays(17, 100, (xs) => Array.reverse(Array.reverse(Array.map(xs, (x) => x))).eq(xs))
    "100 samples passed"
}`,
    expected: "100 samples passed",
  },
  {
    module: "Date",
    title: "Format the Unix epoch",
    source: `export fn sample(): string {
    Date.toIso(Date.fromMillis(0))
}`,
    expected: "1970-01-01T00:00:00.000Z",
  },
  {
    module: "Http",
    title: "Read a local Response — no network",
    source: `export fn sample(response: Response) {
    const body = Promise.await(Http.text(response))
    Result.unwrapOr(body, "unreadable")
}`,
    fixture: "response",
    expected: "A local response",
  },
  {
    module: "JSON",
    title: "Serialize an ordinary array",
    source: `export fn sample(): string {
    JSON.stringify([1, 2, 3]) |> Option.unwrapOr("unserializable")
}`,
    expected: "[1,2,3]",
  },
  {
    module: "Map",
    title: "Look up a map entry safely",
    source: `export fn sample(): number {
    const prices = Map.fromArray([("tea", 4), ("coffee", 6)])
    Option.unwrapOr(Map.get(prices, "tea"), 0)
}`,
    expected: "4",
  },
  {
    module: "Math",
    title: "Compute a hypotenuse",
    source: `export fn sample(): number {
    Math.sqrt(Math.pow(3, 2) + Math.pow(4, 2))
}`,
    expected: "5",
  },
  {
    module: "Number",
    title: "Parse and constrain a value",
    source: `export fn sample(): number {
    const parsed = Number.parse("120")
    Number.clamp(Result.unwrapOr(parsed, 0), 0, 100)
}`,
    expected: "100",
  },
  {
    module: "Option",
    title: "Provide a missing-value fallback",
    source: `export fn sample(): string {
    const first = Array.head(["fjord", "forest"])
    Option.unwrapOr(Option.map(first, (s) => String.toUpperCase(s)), "EMPTY")
}`,
    expected: "FJORD",
  },
  {
    module: "Pipe",
    title: "Inspect without changing a value",
    source: `export fn sample(): number {
    Pipe.tap(42, (value) => Console.log(value))
}`,
    expected: "42",
  },
  {
    module: "Promise",
    title: "Await a fulfilled promise",
    source: `export fn sample() {
    Promise.await(Promise.resolve(42))
}`,
    expected: "42",
  },
  {
    module: "Record",
    title: "Read a record's own keys",
    source: `export fn sample(prices: Record<string, number>): number {
    Record.size(prices)
}`,
    fixture: "record",
    expected: "2",
  },
  {
    module: "RegExp",
    title: "Keep the position of an unmatched capture",
    source: `export fn sample(): boolean {
    match RegExp.compile("^(a)?b$", "") {
        Ok(pattern) -> match RegExp.exec(pattern, "b") {
            Some(groups) -> Array.length(groups) == 2 && Array.length(Option.values(groups)) == 1,
            None -> false,
        },
        Err(_) -> false,
    }
}`,
    expected: "true",
  },
  {
    module: "Result",
    title: "Recover from a parse failure",
    source: `export fn sample(): number {
    const parsed = Number.parse("not a number")
    Result.unwrapOr(parsed, 10)
}`,
    expected: "10",
  },
  {
    module: "Set",
    title: "Deduplicate values",
    source: `export fn sample(): number {
    Set.size(Set.fromArray([1, 1, 2, 3, 3]))
}`,
    expected: "3",
  },
  {
    module: "String",
    title: "Normalize a label",
    source: `export fn sample(): string {
    String.toLowerCase(String.trim("  North Sea  "))
}`,
    expected: "north sea",
  },
  {
    module: "URL",
    title: "Read a URL's hostname",
    source: `export fn sample(): string {
    match URL.parse("https://example.com/library?q=tangi") {
        Ok(url) -> URL.hostname(url),
        Err(_) -> "invalid URL",
    }
}`,
    expected: "example.com",
  },
  {
    module: "URLSearchParams",
    title: "Preserve repeated query values",
    source: `export fn sample(): string {
    const query = URLSearchParams.parse("tag=ice&tag=sea")
    Array.join(URLSearchParams.getAll(query, "tag"), ", ")
}`,
    expected: "ice, sea",
  },
];
