use super::{emit_projection_checked, run_projection_checked};
use crate::checker::Checker;
use crate::diagnostic::Severity;
use crate::parser::Parser;

fn diagnostics(source: &str) -> Vec<crate::diagnostic::Diagnostic> {
    let program = Parser::new(source).parse_program().unwrap();
    Checker::new().check(&program)
}

#[test]
fn runtime_is_match_and_predicates_narrow_both_branches() {
    let source = r#"
export fn isString(value: unknown): value is string { value is string }
export fn length(value: string | number): number {
    if isString(value) { value.length } else { value + 1 }
}
export fn matched(value: unknown): number {
    match value { is string -> value.length, is number -> value + 1, _ -> 0 }
}
export fn inferred(value: unknown) { value is string }
export fn logical(value: unknown): boolean { value is string && value.length > 0 }
export fn remaining(value: string | number): number { match value { is string -> value.length, _ -> value + 1 } }
export fn negated(value: string | number): number { if !isString(value) { value + 1 } else { value.length } }
export fn guarded(value: unknown): number { match value { is string when value.length > 1 -> value.length, _ -> 0 } }
export fn operatorBinding(is: number): boolean { is == 1 }
export fn contextualBinding(is: unknown): boolean { is is string }
"#;
    let output = run_projection_checked(
        source,
        r#"
if (!isString('yes') || isString(1)) throw Error('predicate identity');
if (length('abc') !== 3 || length(5) !== 6) throw Error('two-sided narrowing');
if (matched('abc') !== 3 || matched(5) !== 6 || matched(null) !== 0) throw Error('match narrowing');
if (!logical('x') || logical(null) || logical('')) throw Error('short circuit');
if (remaining(5) !== 6 || remaining('abc') !== 3 || negated(5) !== 6 || negated('abc') !== 3) throw Error('negative narrowing');
if (guarded('abc') !== 3 || guarded('a') !== 0 || guarded(2) !== 0) throw Error('guard refinement');
if (!operatorBinding(1) || operatorBinding(2) || !contextualBinding('text') || contextualBinding(1)) throw Error('contextual is');
console.log('ok');
"#,
    );
    assert_eq!(output, "ok\n");
    let output = emit_projection_checked(source);
    assert!(output.contains("value is string"), "{output}");
    assert!(
        output.contains("inferred(value: unknown): boolean"),
        "{output}"
    );
}

#[test]
fn selective_catches_preserve_subclasses_unmatched_identity_and_finally() {
    let source = r#"
#[class]
export struct Fault { message: string }
export fn selective(value: unknown, cleanup: () -> ()): string {
    try { throw value } catch (error: Fault) { error.message } finally { cleanup() }
}
export fn ordered(value: unknown): string {
    try { throw value } catch (error: string) { error } catch (error: Fault) { error.message } catch { "fallback" }
}
export async fn rejected(promise: Promise<number>, cleanup: () -> ()): number {
    try { promise.await } catch (error: string) { error.length } finally { cleanup() }
}
"#;
    let output = run_projection_checked(
        source,
        r#"
class Child extends Fault {}
let events = [];
const child = new Child({message: 'child'});
if (selective(child, () => events.push('finally')) !== 'child' || events.join() !== 'finally') throw Error('subclass/finally');
for (const value of [null, 7, 'primitive', {}, Symbol('identity')]) {
    let cleaned = false;
    try { selective(value, () => { cleaned = true; }); throw Error('not rethrown'); }
    catch (error) { if (error !== value || !cleaned) throw Error('unmatched identity'); }
}
if (ordered('primitive') !== 'primitive' || ordered(child) !== 'child' || ordered(7) !== 'fallback') throw Error('ordered catches');
let cleaned = false;
if (await rejected(Promise.reject('four'), () => { cleaned = true; }) !== 4 || !cleaned) throw Error('async catch/finally');
const identity = {};
cleaned = false;
try { await rejected(Promise.reject(identity), () => { cleaned = true; }); throw Error('resolved'); }
catch (error) { if (error !== identity || !cleaned) throw Error('async identity'); }
console.log('ok');
"#,
    );
    assert_eq!(output, "ok\n");
}

#[test]
fn erased_records_are_not_runtime_identity_tests() {
    let shadowed =
        "struct Error { message: string }\nfn invalid(value: unknown): boolean { value is Error }";
    assert!(
        diagnostics(shadowed)
            .iter()
            .any(|d| d.severity == Severity::Error && d.message.contains("runtime identity"))
    );
    for expression in [
        "value is Shape",
        "match value { is Shape -> true, _ -> false }",
        "try { throw value } catch (error: Shape) { true } catch { false }",
    ] {
        let source = format!(
            "struct Shape {{ field: string }}\nfn invalid(value: unknown): boolean {{ {expression} }}"
        );
        assert!(
            diagnostics(&source)
                .iter()
                .any(|d| d.severity == Severity::Error && d.message.contains("runtime identity")),
            "{source}"
        );
    }
}

#[test]
fn partial_predicates_do_not_claim_negative_narrowing() {
    for source in [
        "fn invalid(value: unknown): value is string { false }",
        "fn invalid(value: unknown): value is string { value is string && value.length > 0 }",
        "fn invalid(value: unknown): absent is string { value is string }",
    ] {
        assert!(
            diagnostics(source)
                .iter()
                .any(|d| d.severity == Severity::Error && d.message.contains("both branches")),
            "{source}"
        );
    }
}

#[test]
fn known_exception_warnings_follow_calls_typed_filters_and_await() {
    let cases = [
        ("fn fail(): number { throw 7 }\nfail()", true),
        (
            "fn fail(): number { throw 7 }\ntry { fail() } catch (error: number) { 0 }",
            false,
        ),
        (
            "fn fail(): number { throw 7 }\ntry { fail() } catch (error: string) { 0 }",
            true,
        ),
        (
            "async fn fail(): number { throw 7 }\ntry { const pending = fail()\n() } catch { () }",
            true,
        ),
        (
            "async fn fail(): number { throw 7 }\nasync fn handled(): number { try { fail().await } catch (error: number) { 0 } }",
            false,
        ),
        ("export fn boundary(): number { throw 7 }", false),
        (
            "fn fail(): number { throw 7 }\nResult.try(() => fail())",
            false,
        ),
    ];
    for (source, expected) in cases {
        let warnings = diagnostics(source)
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("W013"))
            .count();
        assert_eq!(warnings > 0, expected, "{source}");
    }
}

#[test]
fn runtime_narrowing_formatter_preserves_type_targets_and_roundtrips() {
    let source = r#"fn show(error: unknown): string { match error { is Error -> error.message, is string -> error, _ -> "Refresh failed" } }
fn isString(value: unknown): value is string { value is string }
fn caught(value: unknown): string { try { throw value } catch (error: Error) { error.message } catch (error: string) { error } catch { "fallback" } }"#;
    let formatted = crate::formatter::format(source).unwrap();
    assert!(formatted.contains("is Error ->"), "{formatted}");
    assert!(formatted.contains("is string ->"), "{formatted}");
    assert!(formatted.contains("value is string"), "{formatted}");
    Parser::new(&formatted).parse_program().unwrap();
    assert_eq!(crate::formatter::format(&formatted).unwrap(), formatted);
    let driver = r#"console.log(show(new Error("broken")), show("text"), show(1), isString("yes"), caught(new Error("caught")));"#;
    assert_eq!(
        run_projection_checked(&formatted, driver),
        run_projection_checked(source, driver)
    );
}
