---
title: Type-Driven Features
---

Tangi's compiler knows the full structure of your types at compile time. This powers features that would normally require runtime libraries in TypeScript -- validation, test data generation, and more. Everything is generated as plain code with zero runtime dependencies.

## Why This Exists

In TypeScript, types are erased at compile time. Validating incoming JSON requires Zod or io-ts. Test fixtures require faker.js or hand-written factories. Every time you change a type, you update the schema and the factory too.

Tangi's compiler already has the type information. It generates validators and test data directly -- always in sync because they come from the same source.

## `parse<T>` -- Runtime validation

`parse<T>` validates unknown data against a Tangi type at runtime. The compiler generates the checking code inline -- no schema library needed.

```tangi
// Validate JSON from an API
const user = json |> parse<User>?

// Validate with inline types
const point = data |> parse<{ x: number, y: number }>?

// Validate arrays
const items = raw |> parse<Array<Product>>?
```

### Return type

`parse<T>` always returns `Result<T, Error>`. Use `?` to unwrap or `match` to handle errors:

```tangi
match data |> parse<User> {
  Ok(user) -> Console.log(user.name),
  Err(e) -> Console.error(e.message),
}
```

A callback field named `error` can hold any thrown value. If its type is unknown, check it with `parse<{ message: string }>(error)` before reading the message, and handle `Err` for other values.

### What it checks

For `struct User { name: string, age: number }`, `parse<User>(json)` evaluates `json` once. It requires a record with its own string `name` and numeric `age`. Extra fields are allowed. A missing field, an inherited required field, or a string such as `"30"` in place of a number returns `Err`.

Checks are generated from the type. They reject cycles along validated paths but allow two fields to share the same object. Successful validation does not copy or freeze the input.

### Supported types

The compiler validates the type it resolved, not the name you wrote. A
`type Id = string` validates as a string.

| Type | Validation |
|------|-----------|
| `string`, `number`, `boolean` | `typeof` check |
| Nominal and structural records | Check required own fields recursively; an absent Option field means `None` |
| `Array<T>` | `Array.isArray` + element validation loop |
| Tuple types | `Array.isArray` + length check + element validation |
| `OneOf<"GET", "POST">` | Exact literal membership |
| `Option<T>` | Accept undefined as None; otherwise validate `T`, including null only when `T` permits it |
| `type X = ...` | Resolve the alias first, then validate the target |
| `brand X = ...` | Construct from the checked representation; never bypass a validator |
| `unknown` | No check. Nothing is known about the shape |

### `parse<T>` needs a concrete type

**E058** means the compiler cannot generate a complete runtime check. This includes recursive schemas, functions, promises, maps, sets, foreign classes and tagged sums such as `Result`. Write an explicit decoder for these types. Testing whether a value is callable cannot prove its signature.

`T` cannot be a type parameter. The validation runs inside the generic
function, so it cannot know what `T` is, and it would return `Ok` for
every value while the caller reads that value as a `T`. The compiler
reports **E058** instead:

```tangi
// E058: parse cannot validate the type parameter `T` at run time
fn pGen<T>(raw: unknown): Result<T, Error> { parse<T>(raw) }
```

Call `parse` with a concrete type, or take an already validated value as
a parameter.

### Common patterns

```tangi
// API response validation
fn fetchUsers(): Promise<Result<Array<User>, Error>> {
  const response = Http.get("/api/users") |> Promise.await?
  const data = Http.json(response) |> Promise.await?
  data |> parse<Array<User>>
}

// Form input validation
fn validateForm(data: unknown): Result<ContactForm, Error> {
  data |> parse<ContactForm>
}
```

---

## `mock<T>` -- Test data generation

`mock<T>` generates test data from a type definition. The compiler emits object literals directly -- no faker.js, no test factories, no runtime cost.

```tangi
struct User {
  id: string,
  name: string,
  age: number,
}

const testUser = mock<User>
// { id: "mock-id-1", name: "mock-name-2", age: 3 }
```

### Field overrides

Override specific fields when you need control over certain values:

```tangi
const admin = mock<User>(name: "Alice", age: 30)
// { id: "mock-id-1", name: "Alice", age: 30 }
```

Non-overridden fields are still auto-generated. This is useful when your test cares about specific values but not others.

### Generation rules

| Type | Generated Value |
|------|----------------|
| `string` | `"mock-fieldname-N"` (uses the field name for context) |
| `number` | Sequential integers (1, 2, 3, ...) |
| `boolean` | Alternates true/false |
| `Array<T>` | Array with 1 mock element |
| Record types | All fields mocked recursively |
| Unions | First variant |
| `Option<T>` | The inner value (not undefined) |
| String literal unions | First variant |
| Newtypes | Mock the inner type |

### Using with tests

`mock<T>` pairs naturally with Tangi's inline test blocks:

```tangi
struct Task {
  id: string,
  text: string,
  done: boolean,
}

fn toggleDone(task: Task): Task {
  Task(done: !task.done, ..task)
}

test "toggle flips done status" {
  const task = mock<Task>(done: false)
  const toggled = toggleDone(task)
  assert toggled.done == true
}

test "toggle preserves other fields" {
  const task = mock<Task>
  const toggled = toggleDone(task)
  assert toggled.id == task.id
  assert toggled.text == task.text
}
```

### Complex types

`mock<T>` handles nested and complex types recursively:

```tangi
struct Order {
  id: string,
  items: Array<OrderItem>,
  status: OrderStatus,
}

struct OrderItem {
  productId: string,
  quantity: number,
}

enum OrderStatus { Pending, Shipped { trackingId: string }, Delivered, }

const testOrder = mock<Order>
// {
//   id: "mock-id-1",
//   items: [{ productId: "mock-productId-2", quantity: 3 }],
//   status: { __tag: "Pending" }
// }
```

---

## Comparison with TypeScript

| Task | TypeScript | Tangi |
|------|-----------|------|
| Validate API data | Zod, io-ts, or hand-written checks | `parse<T>` |
| Generate test data | faker.js, factories, or hand-written objects | `mock<T>` |
| Keep in sync | Manual -- update schema when type changes | Automatic -- same source |
| Runtime cost | Schema library bundled in production | Zero -- compiled away |

---

## Testing

Tangi supports inline test blocks that live alongside the code they test. Tests are type-checked with the rest of your code but stripped from production output.

### Writing Tests

Use the `test` keyword followed by a name and a block of `assert` statements:

```tangi
fn add(a: number, b: number): number { a + b }

test "addition" {
  assert add(1, 2) == 3
  assert add(-1, 1) == 0
  assert add(0, 0) == 0
}
```

`assert` takes any expression that evaluates to `boolean`. The compiler enforces this at compile time.

### Co-located Tests

Tests live in the same file as the code they test:

```tangi
enum Validation { Valid(string), Empty, TooShort, TooLong, }

fn validate(input: string): Validation {
  const len = input |> String.length
  match len {
    0 -> Empty,
    1 -> TooShort,
    _ -> match len > 100 {
      true -> TooLong,
      false -> Valid(input),
    },
  }
}

test "validation" {
  assert validate("") == Empty
  assert validate("a") == TooShort
  assert validate("hello") == Valid("hello")
}
```

### Running Tests

```bash
tangi test src/          # all tests in a directory
tangi test src/math.tg   # tests in a specific file
tangi test              # sources and tests/, every applicable environment
tangi test --environment server
```

| Command | Test blocks |
|---------|-------------|
| `tangi test` | Compiled and executed |
| `tangi check` | Type-checked, not executed |
| `tangi build` | Stripped from output |

Keep inline blocks for private functions. External `src/math.test.tg` or
`tests/math.test.tg` suites use ordinary imports and only see public exports.
Configured Node/Bun suites use their native runners; browser and worker suites
use a real page or dedicated worker. Shared suites run in every matching
environment. See the [CLI reference](/docs/reference/cli/#tangi-test) for
emit-only manifests, filters, watch and browser harness setup.

### Test Rules

- `test` is a contextual keyword -- it only starts a test block when followed by a string literal
- `assert` is only valid inside test blocks
- Test blocks cannot be exported
- Multiple test blocks per file are allowed
