pub struct Case {
    pub name: &'static str,
    pub valid: &'static str,
    pub invalid: &'static str,
    pub anchor: &'static str,
}

pub const CASES: &[Case] = &[
    Case {
        name: "stdlib_pipe_argument",
        valid: "export fn probe(): Array<number> { [1, 2, 3] |> Array.take(2) }",
        invalid: r#"export fn probe(): Array<number> { [1, 2, 3] |> Array.take("two") }"#,
        anchor: "\"two\"",
    },
    Case {
        name: "immutable_array",
        valid: "export fn probe(xs: Array<number>): number { xs |> Array.length }",
        invalid: "export fn probe(xs: Array<number>): number { xs.push(1) }",
        anchor: "xs.push(1)",
    },
    Case {
        name: "primitive_arithmetic",
        valid: "export fn probe(x: number): number { x + 1 }",
        invalid: "export fn probe(x: number): number { x + true }",
        anchor: "x + true",
    },
    Case {
        name: "inferred_closure_parameter",
        valid: r#"fn apply(f: (number) -> number): number { f(3) }
export fn probe(): number { apply((x) => x + 1) }"#,
        invalid: r#"fn apply(f: (number) -> number): number { f(3) }
export fn probe(): number { apply((x) => x + true) }"#,
        anchor: "x + true",
    },
    Case {
        name: "polymorphic_identity",
        valid: r#"fn identity<T>(x: T): T { x }
export fn probe(): number {
    const _text: string = identity("text")
    identity(42)
}"#,
        invalid: r#"fn identity<T>(x: T): T { x }
export fn probe(): number {
    const _text: string = identity("text")
    identity(true)
}"#,
        anchor: "identity(true)",
    },
    Case {
        name: "recursive_function",
        valid: r#"fn count(n: number): number {
    match n == 0 {
        true -> 0
        false -> count(n - 1)
    }
}
export fn probe(): number { count(3) }"#,
        invalid: r#"fn count(n: number): number {
    match n == 0 {
        true -> 0
        false -> count(false)
    }
}
export fn probe(): number { count(3) }"#,
        anchor: "count(false)",
    },
    Case {
        name: "generic_record",
        valid: r#"struct Box<T> { value: T }
export fn probe(): number {
    const box: Box<number> = Box { value: 7 }
    box.value
}"#,
        invalid: r#"struct Box<T> { value: T }
export fn probe(): number {
    const box: Box<number> = Box { value: "wrong" }
    box.value
}"#,
        anchor: "Box { value: \"wrong\" }",
    },
    Case {
        name: "generic_imported_callback",
        valid: r#"import trusted { mapOne } from "foreign"
export fn probe(): number { mapOne(4, (x) => x + 1) }"#,
        invalid: r#"import trusted { mapOne } from "foreign"
export fn probe(): number { mapOne(4, (x) => x + true) }"#,
        anchor: "x + true",
    },
    Case {
        name: "pipe_with_shadowing",
        valid: r#"fn double(x: number): number { x + x }
export fn probe(): number {
    const double = 5 |> double
    double
}"#,
        invalid: r#"fn double(x: number): number { x + x }
export fn probe(): number {
    const double = 5 |> double
    2 |> double
}"#,
        anchor: "2 |> double",
    },
    Case {
        name: "partial_application",
        valid: r#"fn add(a: number, b: number): number { a + b }
export fn probe(): number {
    const addTen = add(10, _)
    addTen(5)
}"#,
        invalid: r#"fn add(a: number, b: number): number { a + b }
export fn probe(): number {
    const addTen = add(10, _)
    addTen("wrong")
}"#,
        anchor: "addTen(\"wrong\")",
    },
    Case {
        name: "adt_constructor",
        valid: r#"enum Shape { Circle(number), Empty, }
export fn probe(): Shape { Circle(2) }"#,
        invalid: r#"enum Shape { Circle(number), Empty, }
export fn probe(): Shape { Circle("wrong") }"#,
        anchor: "Circle(\"wrong\")",
    },
    Case {
        name: "nonexhaustive_match",
        valid: r#"enum State { Loading, Ready(number), }
export fn probe(s: State): number {
    match s {
        Loading -> 0
        Ready(n) -> n
    }
}"#,
        invalid: r#"enum State { Loading, Ready(number), }
export fn probe(s: State): number {
    match s {
        Ready(n) -> n
    }
}"#,
        anchor: "match s {\n        Ready(n) -> n\n    }",
    },
    // The adapter must resolve these as distinct Tangi modules, not TS records.
    Case {
        name: "same_named_nominal_types",
        valid: r#"import { Item as LeftItem } from "./nominal-a"
import { Item as RightItem } from "./nominal-b"
export fn probe(x: LeftItem, _y: RightItem): LeftItem { x }"#,
        invalid: r#"import { Item as LeftItem } from "./nominal-a"
import { Item as RightItem } from "./nominal-b"
export fn probe(x: LeftItem, y: RightItem): LeftItem { y }"#,
        anchor: "{ y }",
    },
    Case {
        name: "result_early_return",
        valid: r#"export fn probe(input: Result<number, string>): Result<number, string> {
    const value = input?
    Ok(value + 1)
}"#,
        invalid: r#"export fn probe(input: Result<number, string>): number {
    const value = input?
    value + 1
}"#,
        anchor: "input?",
    },
    Case {
        name: "nullable_foreign_call",
        valid: r#"import trusted { maybe } from "foreign"
export fn probe(): number {
    match maybe() {
        Some(value) -> value
        None -> 0
    }
}"#,
        invalid: r#"import trusted { maybe } from "foreign"
export fn probe(): number { maybe() + 1 }"#,
        anchor: "maybe() + 1",
    },
    Case {
        name: "async_rejection",
        valid: r#"import { risky } from "foreign"
export async fn probe(): Result<number, Error> {
    const result = risky() |> await
    const value = result?
    Ok(value + 1)
}"#,
        invalid: r#"import { risky } from "foreign"
export async fn probe(): number {
    const result = risky() |> await
    result + 1
}"#,
        anchor: "result + 1",
    },
    // Competing trait methods must not silently select the last registration.
    Case {
        name: "trait_method_ambiguity",
        valid: r#"struct Item { value: number }
trait First { fn measure(self): number }
impl First for Item { fn measure(self): number { self.value } }
export fn probe(x: Item): number { x |> measure }"#,
        invalid: r#"struct Item { value: number }
trait First { fn measure(self): number }
trait Second { fn measure(self): number }
impl First for Item { fn measure(self): number { self.value } }
impl Second for Item { fn measure(self): number { self.value + 1 } }
export fn probe(x: Item): number { x |> measure }"#,
        anchor: "x |> measure",
    },
    Case {
        name: "native_option_handling",
        valid: r#"export fn probe(input: Option<number>): number {
    match input {
        Some(value) -> value
        None -> 0
    }
}"#,
        invalid: r#"export fn probe(input: Option<number>): number { input + 1 }"#,
        anchor: "input + 1",
    },
    Case {
        name: "same_type_equality",
        valid: r#"export fn probe(x: number): boolean { x == 2 }"#,
        invalid: r#"export fn probe(x: number): boolean { x == "wrong" }"#,
        anchor: "x == \"wrong\"",
    },
];
