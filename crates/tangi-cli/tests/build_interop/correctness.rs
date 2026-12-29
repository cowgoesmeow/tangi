//! Bounded, dependency-free grammar fuzzing. Every case is a complete program,
//! not random tokens: changing a seed changes operands, nesting and branch choices.
//! Replay: TANGI_CORRECTNESS_SEED=123 cargo test --profile ci --locked -j2
//! -p tangi --test build_interop correctness -- --nocapture
use super::{build_file, fixture, run_checked, success, typecheck};
use std::fs;

#[path = "../../../tangi-core/tests/support/generated_programs.rs"]
mod generated_programs;

#[test]
fn nested_record_pattern_checks_the_payload_and_binds_the_renamed_field() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export struct Row { data: (boolean, number) }
export fn classify(x: Option<Row>): number {
    match x {
        Some({ data: (true, n) }) -> n + 1,
        Some({ data: (false, n) }) -> n,
        None -> 0,
    }
}
"#,
    )]);
    success(build_file(dir.path(), "main.tg"));
    let values = run_checked(
        dir.path(),
        r#"
import { classify } from './main';
console.log(classify({ data: [true, 4] }), classify({ data: [false, 4] }), classify(undefined));
"#,
    );
    assert_eq!(values.trim(), "5 4 0");
}

#[test]
fn nested_record_pattern_preserves_custom_some_and_option_layouts() {
    let dir = fixture(&[(
        "main.tg",
        r#"
export enum Bag { Some(number), Missing, }
export struct Row { bag: Bag }
export fn direct(x: Row): number {
    match x {
        { bag: Some(n) } -> n + 1,
        { bag: Missing } -> 0,
    }
}
export fn wrapped(x: Option<Row>): number {
    match x {
        Some({ bag: Some(n) }) -> n + 2,
        Some({ bag: Missing }) -> 0,
        None -> -1,
    }
}
export fn tupled(x: (Row, boolean)): number {
    match x {
        ({ bag: Some(n) }, _) -> n + 3,
        ({ bag: Missing }, _) -> 0,
    }
}
"#,
    )]);
    success(build_file(dir.path(), "main.tg"));
    let values = run_checked(
        dir.path(),
        r#"
import { direct, wrapped, tupled } from './main';
const full = { bag: { __tag: 'Some' as const, value: 4 } };
const empty = { bag: { __tag: 'Missing' as const } };
console.log(direct(full), direct(empty), wrapped(full), wrapped(empty), wrapped(undefined), tupled([full, true]), tupled([empty, false]));
"#,
    );
    assert_eq!(values.trim(), "5 0 6 0 -1 7 0");
}

#[test]
fn correctness_generated_runtime_matches_independent_rust_semantics() {
    for seed in generated_programs::seeds() {
        let cases = generated_programs::cases(seed);
        let mut source = String::from(generated_programs::PRELUDE);
        let mut calls = Vec::new();
        let mut expected = Vec::new();
        for (case, (expression, value)) in cases.iter().enumerate() {
            source.push_str(&format!(
                "\nexport fn generated{case}(): number {{ {expression} }}\n"
            ));
            calls.push(format!("actual.generated{case}()"));
            expected.push(value.to_string());
        }
        let dir = fixture(&[("main.tg", &source)]);
        let outcome = std::panic::catch_unwind(|| {
            success(build_file(dir.path(), "main.tg"));
            let driver = format!(
                "import * as actual from './main';\n\
                 const values: number[] = [{}];\n\
                 const expected: number[] = [{}];\n\
                 values.forEach((value, index) => {{\n\
                   if (value !== expected[index]) throw new Error(JSON.stringify({{index, value, expected: expected[index]}}));\n\
                 }});\nconsole.log('matched');",
                calls.join(","),
                expected.join(",")
            );
            assert_eq!(run_checked(dir.path(), &driver).trim(), "matched");
        });
        if let Err(error) = outcome {
            let retained = dir.keep();
            eprintln!(
                "TANGI_ROBUSTNESS_SEED={seed}; retained runtime reproducer: {}",
                retained.display()
            );
            std::panic::resume_unwind(error);
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // Explicit wrapping arithmetic makes the corpus platform/profile independent.
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
}

fn seeds() -> Vec<u64> {
    match std::env::var("TANGI_CORRECTNESS_SEED") {
        Ok(seed) => vec![seed.parse().expect("TANGI_CORRECTNESS_SEED must be a u64")],
        Err(std::env::VarError::NotPresent) => vec![0, 1, 0x5eed, u64::MAX],
        Err(error) => panic!("invalid seed: {error}"),
    }
}

#[test]
fn correctness_seeded_inference_matches_strict_typescript_and_runtime() {
    for seed in seeds() {
        let mut rng = Rng(seed);
        let mut tangi = String::from(
            r#"
struct Box<T> { value: T, extra: number = 3 }
fn identity<T>(x: T): T { x }
fn pair<A, B>(a: A, b: B): (A, B) { (a, b) }
fn apply<T, U>(x: T, f: (T) -> U): U { f(x) }
fn mapResult<T, U, E>(r: Result<T, E>, f: (T) -> U): Result<U, E> {
    match r { Ok(x) -> Ok(f(x)), Err(e) -> Err(e) }
}
"#,
        );
        let mut oracle = String::from("export const expected: number[] = [];\n");
        let mut calls = Vec::new();
        // A full product, not probabilistic coverage of the semantic branches:
        // Option present/absent x Result success/error x positive/negative input.
        for case in 0..8 {
            let magnitude = (rng.next() % 41 + 1) as i64;
            let x = if case & 4 == 0 { magnitude } else { -magnitude };
            let offset = (rng.next() % 17) as i64 - 8;
            let depth = (rng.next() % 4 + 1) as usize;
            let mut expression = "n".to_owned();
            for _ in 0..depth {
                expression = format!("identity({expression} + ({offset}))");
            }
            let option = if case & 1 == 0 {
                format!("Some({x})")
            } else {
                "None".to_owned()
            };
            let result = if case & 2 == 0 { "Ok(value)" } else { "Err(7)" };
            tangi.push_str(&format!(
                r#"
export fn case{case}(): number {{
    const input: Option<number> = {option}
    const value = match input {{ Some(n) -> apply(n, (n) => {expression}), None -> {offset} }}
    const wrapped = Box {{ value: identity(value) }}
    const (left, right) = pair(wrapped.value, wrapped.extra)
    const result: Result<number, number> = {result}
    match mapResult(result, (n) => n + left + right) {{ Ok(n) -> n, Err(e) -> 0 - e }}
}}
"#
            ));
            // Independently expressed TS reference: no Tangi runtime layout assumptions.
            oracle.push_str(&format!(
                "{{ const input: number | undefined = {}; const value = input === undefined ? {offset} : input + ({offset}) * {depth}; expected.push({}); }}\n",
                if case & 1 == 0 { x.to_string() } else { "undefined".to_owned() },
                if case & 2 == 0 { "value * 2 + 3" } else { "-7" }
            ));
            calls.push(format!("actual.case{case}()"));
        }
        let dir = fixture(&[("main.tg", &tangi), ("oracle.ts", &oracle)]);
        let root = dir.path();
        let outcome = std::panic::catch_unwind(|| {
            success(build_file(root, "main.tg"));
            let emitted = fs::read_to_string(root.join("main.ts")).expect("generated TypeScript");
            assert!(!emitted.contains("@ts-nocheck"), "unchecked output");
            let driver = format!(
                "import * as actual from './main'; import {{expected}} from './oracle';\nconst values: number[] = [{}];\nif (JSON.stringify(values) !== JSON.stringify(expected)) throw new Error(JSON.stringify({{values, expected}}));\nconsole.log('matched');",
                calls.join(",")
            );
            assert_eq!(run_checked(root, &driver).trim(), "matched");
        });
        if let Err(error) = outcome {
            let retained = dir.keep();
            eprintln!(
                "correctness seed={seed}; retained complete reproducer: {}",
                retained.display()
            );
            std::panic::resume_unwind(error);
        }
    }
}

#[test]
fn correctness_invalid_inference_is_rejected_before_publication() {
    // Each mutation is well-formed syntax, but violates a different inferred
    // relationship. Strict TS independently rejects the equivalent relationship.
    let cases = [
        (
            "fn id<T>(x: T): T { x }\nexport fn bad(): number { id(\"wrong\") }",
            "function id<T>(x:T):T{return x;} const bad:number=id('wrong');",
        ),
        (
            "fn apply<T, U>(x: T, f: (T) -> U): U { f(x) }\nexport fn bad(): number { apply(1, (n) => \"wrong\") }",
            "function apply<T,U>(x:T,f:(x:T)=>U):U{return f(x);} const bad:number=apply(1,n=>'wrong');",
        ),
        (
            "export fn bad(x: Option<number>): number { match x { Some(n) -> n, None -> \"wrong\" } }",
            "function bad(x:number|undefined):number{return x===undefined?'wrong':x;}",
        ),
        (
            "struct Box<T> { value: T }\nexport fn bad(): Box<number> { Box { value: \"wrong\" } }",
            "type Box<T>={value:T}; const bad:Box<number>={value:'wrong'};",
        ),
        (
            "fn pair<A, B>(a: A, b: B): (A, B) { (a, b) }\nexport fn bad(): (number, string) { pair(\"wrong\", 1) }",
            "function pair<A,B>(a:A,b:B):readonly[A,B]{return [a,b];} const bad:readonly[number,string]=pair('wrong',1);",
        ),
        (
            "export fn bad(x: Result<number, string>): number { match x { Ok(n) -> n, Err(e) -> e } }",
            "type R={ok:true,value:number}|{ok:false,error:string}; function bad(x:R):number{return x.ok?x.value:x.error;}",
        ),
        (
            "struct Pair<T> { first: T, second: T }\nexport fn bad(): number { const p = Pair { first: 1, second: \"wrong\" }\np.first }",
            "type Pair<T>={first:T,second:T}; const bad:Pair<number>={first:1,second:'wrong'};",
        ),
    ];
    for (index, (tangi, ts)) in cases.iter().enumerate() {
        let dir = fixture(&[("main.tg", tangi), ("invalid.ts", ts)]);
        let output = build_file(dir.path(), "main.tg");
        assert_eq!(
            output.status.code(),
            Some(1),
            "mutation {index}: {tangi}\n{output:?}"
        );
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        assert!(
            diagnostics.contains("Error:"),
            "mutation {index}: {diagnostics}"
        );
        assert!(
            !dir.path().join("main.ts").exists(),
            "mutation {index} published invalid output"
        );
        let reference = typecheck(dir.path(), "invalid.ts");
        assert!(
            !reference.status.success(),
            "TS accepted mutation {index}: {ts}"
        );
        assert!(
            String::from_utf8_lossy(&reference.stdout).contains("TS2322"),
            "mutation {index}: {reference:?}"
        );
    }
}

#[test]
fn correctness_seeded_invalid_generic_results_fail_in_both_checkers() {
    for seed in seeds() {
        let mut rng = Rng(seed);
        let mut tangi = String::from("fn identity<T>(x: T): T { x }\n");
        let mut ts = String::from("function identity<T>(x:T):T{return x;}\n");
        for case in 0..8 {
            let operand = (rng.next() % 101) as i64 - 50;
            let depth = (rng.next() % 4 + 1) as usize;
            let mut expression = operand.to_string();
            for _ in 0..depth {
                expression = format!("identity({expression})");
            }
            // Mutate only the promised result, never syntax: both languages
            // must reject this regardless of the generated operand/nesting.
            tangi.push_str(&format!(
                "export fn bad{case}(): string {{ {expression} }}\n"
            ));
            ts.push_str(&format!(
                "export function bad{case}():string{{return {expression};}}\n"
            ));
        }
        let dir = fixture(&[("main.tg", &tangi), ("invalid.ts", &ts)]);
        let outcome = std::panic::catch_unwind(|| {
            let output = build_file(dir.path(), "main.tg");
            assert_eq!(output.status.code(), Some(1), "seed {seed}: {output:?}");
            let diagnostics = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                diagnostics
                    .matches("expected return type `string`, found `number`")
                    .count(),
                8,
                "{diagnostics}"
            );
            assert!(
                !dir.path().join("main.ts").exists(),
                "invalid output published"
            );
            let reference = typecheck(dir.path(), "invalid.ts");
            assert!(!reference.status.success(), "TS accepted seed {seed}");
            let diagnostics = String::from_utf8_lossy(&reference.stdout);
            assert_eq!(
                diagnostics.matches("error TS2322:").count(),
                8,
                "{reference:?}"
            );
        });
        if let Err(error) = outcome {
            let retained = dir.keep();
            eprintln!(
                "invalid correctness seed={seed}; retained reproducer: {}",
                retained.display()
            );
            std::panic::resume_unwind(error);
        }
    }
}
