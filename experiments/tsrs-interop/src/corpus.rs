pub struct Case {
    pub name: &'static str,
    pub valid: &'static str,
    pub invalid: &'static str,
    pub anchor: &'static str,
}

pub const CASES: &[Case] = &[
    Case {
        name: "stdlib_pipe_argument",
        valid: "export let probe() -> Array<number> = { [1, 2, 3] |> Array.take(2) }",
        invalid: r#"export let probe() -> Array<number> = { [1, 2, 3] |> Array.take("two") }"#,
        anchor: "\"two\"",
    },
    Case {
        name: "immutable_array",
        valid: "export let probe(xs: Array<number>) -> number = { xs |> Array.length }",
        invalid: "export let probe(xs: Array<number>) -> number = { xs.push(1) }",
        anchor: "xs.push(1)",
    },
    Case {
        name: "primitive_arithmetic",
        valid: "export let probe(x: number) -> number = { x + 1 }",
        invalid: "export let probe(x: number) -> number = { x + true }",
        anchor: "x + true",
    },
    Case {
        name: "inferred_closure_parameter",
        valid: r#"let apply(f: (number) -> number) -> number = { f(3) }
export let probe() -> number = { apply((x) -> x + 1) }"#,
        invalid: r#"let apply(f: (number) -> number) -> number = { f(3) }
export let probe() -> number = { apply((x) -> x + true) }"#,
        anchor: "x + true",
    },
    Case {
        name: "polymorphic_identity",
        valid: r#"let identity<T>(x: T) -> T = { x }
export let probe() -> number = {
    let _text: string = identity("text")
    identity(42)
}"#,
        invalid: r#"let identity<T>(x: T) -> T = { x }
export let probe() -> number = {
    let _text: string = identity("text")
    identity(true)
}"#,
        anchor: "identity(true)",
    },
    Case {
        name: "recursive_function",
        valid: r#"let count(n: number) -> number = {
    match n == 0 {
        true -> 0
        false -> count(n - 1)
    }
}
export let probe() -> number = { count(3) }"#,
        invalid: r#"let count(n: number) -> number = {
    match n == 0 {
        true -> 0
        false -> count(false)
    }
}
export let probe() -> number = { count(3) }"#,
        anchor: "count(false)",
    },
    Case {
        name: "generic_record",
        valid: r#"type Box<T> = { value: T }
export let probe() -> number = {
    let box: Box<number> = Box { value: 7 }
    box.value
}"#,
        invalid: r#"type Box<T> = { value: T }
export let probe() -> number = {
    let box: Box<number> = Box { value: "wrong" }
    box.value
}"#,
        anchor: "Box { value: \"wrong\" }",
    },
    Case {
        name: "generic_imported_callback",
        valid: r#"import trusted { mapOne } from "foreign"
export let probe() -> number = { mapOne(4, (x) -> x + 1) }"#,
        invalid: r#"import trusted { mapOne } from "foreign"
export let probe() -> number = { mapOne(4, (x) -> x + true) }"#,
        anchor: "x + true",
    },
    Case {
        name: "pipe_with_shadowing",
        valid: r#"let double(x: number) -> number = { x + x }
export let probe() -> number = {
    let double = 5 |> double
    double
}"#,
        invalid: r#"let double(x: number) -> number = { x + x }
export let probe() -> number = {
    let double = 5 |> double
    2 |> double
}"#,
        anchor: "2 |> double",
    },
    Case {
        name: "partial_application",
        valid: r#"let add(a: number, b: number) -> number = { a + b }
export let probe() -> number = {
    let addTen = add(10, _)
    addTen(5)
}"#,
        invalid: r#"let add(a: number, b: number) -> number = { a + b }
export let probe() -> number = {
    let addTen = add(10, _)
    addTen("wrong")
}"#,
        anchor: "addTen(\"wrong\")",
    },
    Case {
        name: "adt_constructor",
        valid: r#"type Shape = | Circle(number) | Empty
export let probe() -> Shape = { Circle(2) }"#,
        invalid: r#"type Shape = | Circle(number) | Empty
export let probe() -> Shape = { Circle("wrong") }"#,
        anchor: "Circle(\"wrong\")",
    },
    Case {
        name: "nonexhaustive_match",
        valid: r#"type State = | Loading | Ready(number)
export let probe(s: State) -> number = {
    match s {
        Loading -> 0
        Ready(n) -> n
    }
}"#,
        invalid: r#"type State = | Loading | Ready(number)
export let probe(s: State) -> number = {
    match s {
        Ready(n) -> n
    }
}"#,
        anchor: "match s {\n        Ready(n) -> n\n    }",
    },
    // The adapter must resolve these as distinct Floe modules, not TS records.
    Case {
        name: "same_named_nominal_types",
        valid: r#"import { Item as LeftItem } from "./nominal-a"
import { Item as RightItem } from "./nominal-b"
export let probe(x: LeftItem, _y: RightItem) -> LeftItem = { x }"#,
        invalid: r#"import { Item as LeftItem } from "./nominal-a"
import { Item as RightItem } from "./nominal-b"
export let probe(x: LeftItem, y: RightItem) -> LeftItem = { y }"#,
        anchor: "{ y }",
    },
    Case {
        name: "result_early_return",
        valid: r#"export let probe(input: Result<number, string>) -> Result<number, string> = {
    let value = input?
    Ok(value + 1)
}"#,
        invalid: r#"export let probe(input: Result<number, string>) -> number = {
    let value = input?
    value + 1
}"#,
        anchor: "input?",
    },
    Case {
        name: "nullable_foreign_call",
        valid: r#"import trusted { maybe } from "foreign"
export let probe() -> number = {
    match maybe() {
        Some(value) -> value
        None -> 0
    }
}"#,
        invalid: r#"import trusted { maybe } from "foreign"
export let probe() -> number = { maybe() + 1 }"#,
        anchor: "maybe() + 1",
    },
    Case {
        name: "async_rejection",
        valid: r#"import { risky } from "foreign"
export async let probe() -> Result<number, Error> = {
    let result = risky() |> await
    let value = result?
    Ok(value + 1)
}"#,
        invalid: r#"import { risky } from "foreign"
export async let probe() -> number = {
    let result = risky() |> await
    result + 1
}"#,
        anchor: "result + 1",
    },
    // Competing trait methods must not silently select the last registration.
    Case {
        name: "trait_method_ambiguity",
        valid: r#"type Item = { value: number }
trait First { let measure(self) -> number }
impl First for Item { let measure(self) -> number = { self.value } }
export let probe(x: Item) -> number = { x |> measure }"#,
        invalid: r#"type Item = { value: number }
trait First { let measure(self) -> number }
trait Second { let measure(self) -> number }
impl First for Item { let measure(self) -> number = { self.value } }
impl Second for Item { let measure(self) -> number = { self.value + 1 } }
export let probe(x: Item) -> number = { x |> measure }"#,
        anchor: "x |> measure",
    },
    Case {
        name: "native_option_handling",
        valid: r#"export let probe(input: Option<number>) -> number = {
    match input {
        Some(value) -> value
        None -> 0
    }
}"#,
        invalid: r#"export let probe(input: Option<number>) -> number = { input + 1 }"#,
        anchor: "input + 1",
    },
    Case {
        name: "same_type_equality",
        valid: r#"export let probe(x: number) -> boolean = { x == 2 }"#,
        invalid: r#"export let probe(x: number) -> boolean = { x == "wrong" }"#,
        anchor: "x == \"wrong\"",
    },
];
