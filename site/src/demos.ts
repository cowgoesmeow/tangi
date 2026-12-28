export const demos = [
  {
    label: "Incremental migration",
    name: "checkout",
    file: "checkout",
    source: `export fn checkout(unitCents: number, quantity: number): string {
    if quantity <= 0 {
        "Cannot checkout: Quantity must be positive"
    } else {
        const subtotal = unitCents * quantity
        const shipping = if subtotal >= 2000 { 0 } else { 300 }
        \`Total cents: \${subtotal + shipping}\`
    }
}`,
    typescript: `export function checkout(unitCents: number, quantity: number): string {
  if (quantity <= 0) return "Cannot checkout: Quantity must be positive";
  const subtotal = unitCents * quantity;
  const shipping = subtotal >= 2000 ? 0 : 300;
  return \`Total cents: \${subtotal + shipping}\`;
}`,
    note: "Compare the hand-written version with compiler output. The outer decision uses ordinary blocks and returns; shipping stays a one-line conditional. This browser example is self-contained: it does not simulate foreign modules. The repository’s examples/mixed-playground runs the real CLI with a TypeScript catalog consumed by Floe and a strict TypeScript receipt app consuming Floe, including rejected calls on both boundaries.",
    call: "checkout(450, 2)",
    result: "Total cents: 1200",
    link: "/tutorials/migration/",
  },
  {
    label: "Find a bundle",
    name: "findBundle",
    file: "bundles",
    source: `export fn findBundle(bundles: Array<Array<string>>, requested: Array<string>): string {
    match Array.indexOf(bundles, requested) {
        Some(index) -> \`Bundle \${index + 1}\`,
        None -> "Not stocked",
    }
}`,
    typescript: `export function findBundle(bundles: string[][], requested: string[]): string {
  const index = bundles.findIndex(items =>
    items.length === requested.length &&
    items.every((sku, i) => sku === requested[i])
  );
  return index < 0 ? "Not stocked" : \`Bundle \${index + 1}\`;
}`,
    note: "The customer sends a fresh list of SKUs. Floe compares the contents in order, while JavaScript’s indexOf checks array identity. Matching on Option keeps the missing case separate from the first bundle at index zero.",
    call: 'findBundle([["tea"], ["tea", "cup"]], ["tea", "cup"])',
    result: "Bundle 2",
    link: "/tutorials/migration/",
  },
  {
    label: "Data types",
    name: "label",
    file: "delivery",
    source: `type Delivery = Queued | Sent(string) | Failed(string)

fn describe(state: Delivery): string {
    match state {
        Queued -> "Waiting",
        Sent(id) -> \`Tracking: \${id}\`,
        Failed(reason) -> reason,
    }
}

export fn label(id: string) { describe(Sent(id)) }`,
    typescript: `type Delivery =
  | { kind: "queued" }
  | { kind: "sent"; id: string }
  | { kind: "failed"; reason: string };

function describe(state: Delivery): string {
  switch (state.kind) {
    case "queued": return "Waiting";
    case "sent": return \`Tracking: \${state.id}\`;
    case "failed": return state.reason;
  }
}

export const label = (id: string) =>
  describe({ kind: "sent", id });`,
    note: "Only a sent delivery has a tracking ID. Add a fourth state and Floe names the missing case. Strict TypeScript also catches the incomplete switch here because the function promises a string.",
    call: 'label("A42")',
    result: "Tracking: A42",
    link: "/language/data/",
  },
  {
    label: "Missing values",
    name: "station",
    file: "station",
    source: `export fn station(name: Option<string | null>): string {
    match name {
        Some(null) -> "unlabelled",
        Some(value) -> value,
        None -> "offshore",
    }
}`,
    typescript: `export function station(
  name: string | null | undefined
): string {
  if (name === undefined) return "offshore";
  return name === null ? "unlabelled" : name;
}`,
    note: 'No reading arrived (undefined), a reading arrived without a label (null), or it has a label. Try station(undefined), station(null), and station(""). A nullish fallback would merge the first two cases.',
    call: "station(null)",
    result: "unlabelled",
    link: "/language/errors/",
  },
  {
    label: "Result",
    name: "report",
    file: "readings",
    source: `fn average(total: number, count: number): Result<number, string> {
    if count == 0 { Err("No readings") } else { Ok(total / count) }
}

export fn report(total: number, count: number): string {
    match average(total, count) {
        Ok(value) -> \`Average: \${value}°C\`,
        Err(reason) -> reason,
    }
}`,
    typescript: `type Result<T, E> =
  | { ok: true; value: T }
  | { ok: false; error: E };

function average(total: number, count: number): Result<number, string> {
  return count === 0
    ? { ok: false, error: "No readings" }
    : { ok: true, value: total / count };
}

export function report(total: number, count: number): string {
  const result = average(total, count);
  return result.ok ? \`Average: \${result.value}°C\` : result.error;
}`,
    note: "Zero readings and an average of zero mean different things. Result keeps that distinction explicit. Floe provides Ok and Err; TypeScript uses a discriminated union.",
    call: "report(0, 0)",
    result: "No readings",
    link: "/language/errors/#recover-from-an-error",
  },
  {
    label: "Pipelines",
    name: "aboveZero",
    file: "ice",
    source: `export fn aboveZero(xs: Array<number>): number {
    xs |> Array.count((x) => x > 0)
}`,
    typescript: `export function aboveZero(xs: number[]): number {
  return xs.filter(x => x > 0).length;
}`,
    note: "The pipe passes the readings to Array.count. It counts positive values in one pass without building a filtered array.",
    call: "aboveZero([-3, 2, 0, 7])",
    result: 2,
    link: "/language/tour/",
  },
];
