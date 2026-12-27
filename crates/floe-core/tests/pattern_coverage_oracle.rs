use floe_core::{
    checker::{self, Checker},
    codegen::Codegen,
    diagnostic::Severity,
    parser::Parser,
};
use std::process::Command;

// This oracle describes concrete values, not the checker's pattern representation.
// A bit is one value in declaration/product order. Guards can fail, so only
// unguarded arms contribute guaranteed coverage. Reachability warnings are not
// currently a language diagnostic; first-arm witnesses are checked independently.
struct Arm {
    source: &'static str,
    values: u16,
    guarded: bool,
}

fn assert_coverage(declarations: &str, ty: &str, arms: &[&Arm], complete: bool) {
    let body = arms
        .iter()
        .enumerate()
        .map(|(index, arm)| {
            format!(
                "{}{} -> {index}",
                arm.source,
                if arm.guarded { " when false" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!("{declarations}\nfn classify(x: {ty}) {{ match x {{ {body} }} }}");
    let program = Parser::new(&source).parse_program().expect(&source);
    let diagnostics = Checker::new().check(&program);
    let missing = diagnostics
        .iter()
        .any(|d| d.message.contains("non-exhaustive"));
    assert_eq!(!missing, complete, "{source}\n{diagnostics:?}");
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error || d.message.contains("non-exhaustive")),
        "{source}\n{diagnostics:?}"
    );
}

fn enumerate(declarations: &str, ty: &str, values: &[&str], candidates: &[Arm]) {
    let count = values.len();
    let universe = (1_u16 << count) - 1;
    let mut runtime = declarations.to_owned();
    let mut driver = String::new();
    for subset in 1..(1_usize << candidates.len()) {
        let arms = candidates
            .iter()
            .enumerate()
            .filter_map(|(index, arm)| (subset & (1 << index) != 0).then_some(arm))
            .collect::<Vec<_>>();
        let mut covered = 0;
        let mut first = vec![None; count as usize];
        for (index, arm) in arms.iter().enumerate() {
            if !arm.guarded {
                for (value, winner) in first.iter_mut().enumerate() {
                    if winner.is_none() && arm.values & (1 << value) != 0 {
                        *winner = Some(index);
                    }
                }
                covered |= arm.values;
            }
        }
        assert_eq!(first.iter().all(Option::is_some), covered == universe);
        assert_coverage(declarations, ty, &arms, covered == universe);
        let body = arms
            .iter()
            .enumerate()
            .map(|(index, arm)| {
                format!(
                    "{}{} -> {index}",
                    arm.source,
                    if arm.guarded { " when allow" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        runtime.push_str(&format!(
            "\nfn case{subset}(x: {ty}, allow: boolean) {{ match x {{ {body}, _ -> -1 }} }}"
        ));
        for (value_index, value) in values.iter().enumerate() {
            for allow in [false, true] {
                let name = format!("result{subset}_{value_index}_{allow}");
                runtime.push_str(&format!("\nconst input{name}: {ty} = {value}\nexport const {name} = case{subset}(input{name}, {allow})"));
                let expected = if allow {
                    arms.iter()
                        .position(|arm| arm.values & (1 << value_index) != 0)
                } else {
                    first[value_index]
                }
                .map_or(-1, |index| index as i32);
                driver.push_str(&format!(
                    "if ({name} !== {expected}) throw Error('{name}: ' + {name});\n"
                ));
            }
        }
    }
    execute(&runtime, &driver);
}

fn execute(runtime: &str, driver: &str) {
    let program = Parser::new(runtime)
        .parse_program()
        .expect("runtime oracle parses");
    let (diagnostics, types, invalid, shadowed) = Checker::new().check_full(&program);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let typed = checker::lower_to_typed(program, &types, &invalid, &shadowed, &Default::default());
    let emitted = Codegen::new().preview_lowering(&typed);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("oracle.ts");
    std::fs::write(&path, format!("{}\n{driver}", emitted.code)).expect("write runtime oracle");
    let js = directory.path().join("oracle.js");
    let transform = Command::new("bun").args(["-e", "await Bun.write(Bun.argv[2], new Bun.Transpiler({loader: 'ts'}).transformSync(await Bun.file(Bun.argv[1]).text()));"])
        .arg(&path).arg(&js).output().expect("Bun is required");
    assert!(
        transform.status.success(),
        "{}",
        String::from_utf8_lossy(&transform.stderr)
    );
    for path in [&path, &js] {
        let output = Command::new("bun")
            .arg(path)
            .output()
            .expect("Bun is required");
        assert!(
            output.status.success(),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn finite_boolean_first_arm_enumeration() {
    enumerate(
        "",
        "boolean",
        &["true", "false"],
        &[
            Arm {
                source: "true",
                values: 1,
                guarded: false,
            },
            Arm {
                source: "false",
                values: 2,
                guarded: false,
            },
            Arm {
                source: "true",
                values: 1,
                guarded: true,
            },
            Arm {
                source: "_",
                values: 3,
                guarded: true,
            },
            Arm {
                source: "_",
                values: 3,
                guarded: false,
            },
        ],
    );
}

#[test]
fn bounded_product_first_arm_enumeration() {
    enumerate(
        "",
        "(boolean, boolean)",
        &[
            "(false, false)",
            "(false, true)",
            "(true, false)",
            "(true, true)",
        ],
        &[
            Arm {
                source: "(false, _)",
                values: 0b0011,
                guarded: false,
            },
            Arm {
                source: "(_, false)",
                values: 0b0101,
                guarded: false,
            },
            Arm {
                source: "(true, true)",
                values: 0b1000,
                guarded: false,
            },
            Arm {
                source: "(true, false)",
                values: 0b0100,
                guarded: false,
            },
            Arm {
                source: "(false, true)",
                values: 0b0010,
                guarded: true,
            },
            Arm {
                source: "(_, true)",
                values: 0b1010,
                guarded: false,
            },
        ],
    );
}

#[test]
fn nested_tagged_product_first_arm_enumeration() {
    enumerate(
        "type Flag = Off | On(boolean)\ntype Row = { flag: Flag, enabled: boolean }",
        "Row",
        &[
            "Row { flag: Off, enabled: false }",
            "Row { flag: Off, enabled: true }",
            "Row { flag: On(false), enabled: false }",
            "Row { flag: On(false), enabled: true }",
            "Row { flag: On(true), enabled: false }",
            "Row { flag: On(true), enabled: true }",
        ],
        &[
            Arm {
                source: "{ flag: Off }",
                values: 0b000011,
                guarded: false,
            },
            Arm {
                source: "{ flag: On(false) }",
                values: 0b001100,
                guarded: false,
            },
            Arm {
                source: "{ flag: On(true), enabled: false }",
                values: 0b010000,
                guarded: false,
            },
            Arm {
                source: "{ flag: On(_), enabled: true }",
                values: 0b101000,
                guarded: false,
            },
            Arm {
                source: "{ enabled: false }",
                values: 0b010101,
                guarded: true,
            },
            Arm {
                source: "{ enabled: true }",
                values: 0b101010,
                guarded: false,
            },
        ],
    );
}

#[test]
fn unbounded_domains_require_explicit_boundary_witnesses() {
    // Finite numeric intervals leave fractional and exterior values uncovered;
    // enumerating integers is not a proof over JavaScript numbers.
    for (arms, complete) in [
        ("0..10 -> 0, 5..20 -> 1", false),
        ("0..10 -> 0, 5..20 -> 1, _ when false -> 2", false),
        ("0..10 -> 0, 5..20 -> 1, _ -> 2", true),
    ] {
        let source = format!("fn classify(x: number) {{ match x {{ {arms} }} }}");
        let program = Parser::new(&source).parse_program().expect(&source);
        let diagnostics = Checker::new().check(&program);
        assert_eq!(
            !diagnostics
                .iter()
                .any(|d| d.message.contains("non-exhaustive")),
            complete,
            "{source}: {diagnostics:?}"
        );
    }
    execute(
        "export fn ranges(x: number) { match x { 0..10 -> 0, 5..20 -> 1, _ -> -1 } }\n\
         export fn lengths(x: Array<boolean>) { match x { [] -> 0, [true] -> 1, [false] -> 2, [_, _, .._] -> 3 } }",
        "for (const [value, expected] of [[-1,-1],[0,0],[5,0],[9.5,0],[10,0],[10.5,1],[19.5,1],[20,1],[20.5,-1]]) {\n\
         if (ranges(value) !== expected) throw Error('range boundary: ' + value);\n\
         }\n\
         for (const [value, expected] of [[[],0],[[true],1],[[false],2],[[true,false],3],[[false,true,false],3], [Array(100).fill(false),3]]) {\n\
         if (lengths(value) !== expected) throw Error('length boundary: ' + value.length);\n\
         }",
    );
    // For these prefixes, lengths 0, 1, 2 and 3 partition every possible
    // length: all lengths >= 3 behave identically under the rest pattern.
    for (arms, complete) in [
        ("[] -> 0, [_] -> 1, [_, _] -> 2", false),
        ("[] -> 0, [_] -> 1, [_, _, .._] -> 2", true),
        ("[] -> 0, [true] -> 1, [_, _, .._] -> 2", false),
        ("[] -> 0, [true] -> 1, [false] -> 2, [_, _, .._] -> 3", true),
        ("[] -> 0, [_] -> 1, [_, _, .._] when false -> 2", false),
    ] {
        let source = format!("fn classify(x: Array<boolean>) {{ match x {{ {arms} }} }}");
        let program = Parser::new(&source).parse_program().expect(&source);
        let diagnostics = Checker::new().check(&program);
        assert_eq!(
            !diagnostics
                .iter()
                .any(|d| d.message.contains("non-exhaustive")),
            complete,
            "{source}: {diagnostics:?}"
        );
    }
}
