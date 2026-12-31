use super::*;
use crate::analyse::{ModuleInputs, analyse_module};
use crate::diagnostic::Severity;

fn checked(source: &str) -> TypedProgram {
    let module = analyse_module(source, ModuleInputs::default());
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error),
        "{:?}",
        module.diagnostics
    );
    module.program
}

fn planned(program: &TypedProgram, enabled: bool) -> (crate::lowering::Lowering, Report) {
    with_options(
        Options {
            enabled,
            explain: true,
        },
        || {
            with_source(Path::new("optimizer.tg"), || {
                crate::lowering::Lowering::new(program)
            })
        },
    )
}

#[test]
fn known_primitive_calls_inline_without_losing_required_call_plans() {
    let source = "#[inline]\nfn identity(n: number): number { n }\n#[inline]\nfn scale(n: number): number { (n + 1) * 2 }\nexport fn main(): number { scale(identity(20)) }";
    let program = checked(source);
    let (optimized, report) = planned(&program, true);
    let (plain, disabled) = planned(&program, false);
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.decision == "applied" && d.start == source.find("identity(20)").unwrap())
    );
    // The effectful-looking outer argument remains a call at this stage. No
    // speculative repeated rounds are needed to admit the inner identity.
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.reason == "ARGUMENT_EFFECTS_NOT_PROVEN")
    );
    assert!(plain.optimizations.replacements.is_empty());
    assert!(disabled.decisions.iter().all(|d| d.decision == "skipped"));
    assert!(
        disabled
            .decisions
            .iter()
            .any(|d| d.reason == "OPTIMIZATION_DISABLED")
    );
    for (id, call) in &optimized.calls {
        let plain = &plain.calls[id];
        assert_eq!(call.bindings, plain.bindings);
        assert_eq!(call.slots, plain.slots);
        assert_eq!(call.target, plain.target);
    }
    let applied = report
        .decisions
        .iter()
        .find(|d| d.decision == "applied")
        .unwrap();
    assert_eq!(applied.file, Path::new("optimizer.tg"));
    assert_eq!(applied.line, 5);
    assert!(applied.column > 1);
    let json = serde_json::to_value(report).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["decisions"][0]["optimization"], "inline");
}

#[test]
fn primitive_specialization_rejects_effectful_arguments_and_captures() {
    let source = r#"
#[inline]
fn twice(n: number): number { n + n }
const captured = 10
#[inline]
fn capture(n: number): number { n + captured }
export fn main(tick: () -> number): number {
    twice(3) + twice(tick()) + capture(1)
}
"#;
    let program = checked(source);
    let (lowering, report) = planned(&program, true);
    assert_eq!(lowering.optimizations.replacements.len(), 1);
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.decision == "applied" && d.start == source.find("twice(3)").unwrap())
    );
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.reason == "ARGUMENT_EFFECTS_NOT_PROVEN"
                && d.start == source.find("twice(tick())").unwrap())
    );
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.reason == "INLINE_SAFETY_NOT_PROVEN"
                && d.start == source.find("capture(1)").unwrap())
    );
}

#[test]
fn shadowed_functions_and_async_boundaries_are_not_substituted() {
    let source = r#"
#[inline]
fn identity(n: number): number { n }
#[inline]
async fn deferred(): number { 42 }
export fn shadow(identity: (number) -> number): number { identity(1) }
export fn promise(): Promise<number> { deferred() }
"#;
    let program = checked(source);
    let (lowering, report) = planned(&program, true);
    assert!(lowering.optimizations.replacements.is_empty());
    assert!(report.decisions.iter().all(|d| d.decision == "skipped"));
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.reason == "INLINE_SAFETY_NOT_PROVEN")
    );
}

#[test]
fn effectful_or_observable_eager_array_chains_are_explained_but_not_fused() {
    let program = checked(
        r#"
export fn main(xs: Array<number>): Array<number> {
    xs |> Array.map((n) => n + 1) |> Array.filter((n) => n > 0)
}
"#,
    );
    let (_, report) = planned(&program, true);
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.optimization == "eager-array-fusion"
                && d.decision == "skipped"
                && d.reason == "EAGER_ARRAY_OBSERVABILITY")
    );
}

#[test]
fn explanation_collection_is_opt_in_and_nested_options_restore() {
    let program = checked("fn value(): number { 42 }\nexport fn main(): number { value() }");
    let (_, report) = with_options(
        Options {
            enabled: false,
            explain: false,
        },
        || {
            assert!(!options().enabled);
            let (_, nested) = with_options(Options::default(), || {
                crate::lowering::Lowering::new(&program)
            });
            assert!(nested.decisions.is_empty());
            assert!(!options().enabled);
            crate::lowering::Lowering::new(&program)
        },
    );
    assert!(report.decisions.is_empty());
    assert!(options().enabled);
}

#[test]
fn nonliteral_operand_reads_cannot_be_reordered_dropped_or_duplicated() {
    let source = r#"
#[inline]
fn reverse(a: number, b: number): number { b - a }
#[inline]
fn duplicate(n: number): number { n + n }
#[inline]
fn ignore(n: number): number { 42 }
export fn main(a: number, b: number): number {
    reverse(a, b) + duplicate(a) + ignore(b) + reverse(1, 2)
}
"#;
    let program = checked(source);
    let (lowering, report) = planned(&program, true);
    assert_eq!(lowering.optimizations.replacements.len(), 1);
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.decision == "applied" && d.start == source.find("reverse(1, 2)").unwrap())
    );
    for call in ["reverse(a, b)", "duplicate(a)", "ignore(b)"] {
        assert!(
            report
                .decisions
                .iter()
                .any(|d| d.reason == "ARGUMENT_EFFECTS_NOT_PROVEN"
                    && d.start == source.find(call).unwrap())
        );
    }
}

#[test]
fn identity_keeps_propagation_in_required_lowering() {
    let program = checked(
        r#"
#[inline]
fn identity(n: number): number { n }
export fn main(value: Option<number>): Option<number> { Some(identity(value?)) }
"#,
    );
    let (lowering, report) = planned(&program, true);
    assert!(lowering.optimizations.replacements.is_empty());
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.reason == "CALL_BOUNDARY_REQUIRED")
    );
}

#[test]
fn fresh_dense_primitive_maps_fuse_but_unknown_callbacks_and_captures_do_not() {
    let program = checked(
        r#"
export fn dense(): Array<number> { [1, 2, 3] |> Array.map((n) => n + 1) |> Array.map((n) => n * n) }
export fn direct(): Array<number> { Array.map(Array.map([1, 2], (n) => n + 1), (n) => n * 2) }
export fn unknown(mapper: (number) -> number): Array<number> { [1, 2] |> Array.map(mapper) |> Array.map((n) => n + 1) }
export fn captured(c: number): Array<number> { [1, 2] |> Array.map((n) => n + c) |> Array.map((n) => n + 1) }
"#,
    );
    let (lowering, report) = planned(&program, true);
    assert_eq!(
        lowering
            .optimizations
            .replacements
            .values()
            .filter(|r| matches!(r, Replacement::FusedMaps))
            .count(),
        2
    );
    assert_eq!(
        report
            .decisions
            .iter()
            .filter(|d| d.reason == "DENSE_PRIMITIVE_MAP_CHAIN" && d.decision == "applied")
            .count(),
        2
    );
    assert_eq!(
        report
            .decisions
            .iter()
            .filter(|d| d.reason == "EAGER_ARRAY_OBSERVABILITY")
            .count(),
        2
    );
    let (disabled, _) = planned(&program, false);
    assert!(disabled.optimizations.replacements.is_empty());
}
