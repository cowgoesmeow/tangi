#![cfg(feature = "native")]

use std::{fs, path::Path, process::Command};
use tangi_core::build::PackageCompiler;

#[test]
fn lifted_options_reject_promise_payload_assimilation() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = PackageCompiler::new(tmp.path().to_owned());
    for source in [
        r#"export fn make(fallback: () -> Promise<Option<Promise<number>>>) { Option.orElse(_, fallback) }"#,
        r#"export fn pending(value: Option<Promise<number>>): Promise<Option<Promise<number>>> { value }"#,
        r#"export fn f(r: Promise<Option<Promise<number>>>, h: (Promise<number>) -> string) {
        const x = r |> await
        Some(h(x?))
}"#,
        r#"export fn f(r: Promise<Option<Promise<number>>>) { Promise.await(r) }"#,
        r#"export fn f(r: Promise<Option<number>>, g: (number) -> Option<Promise<number>>, h: (Promise<number>) -> string) { r.flatMap(g).map(h) }"#,
        r#"export fn f(r: Promise<Option<Promise<number>>>, h: (Promise<number>) -> string) { r.map(h) }"#,
        r#"export fn f(r: Option<Promise<number>>, g: () -> Promise<Option<Promise<number>>>) { r.orElse(g) }"#,
        r#"export fn f(r: Promise<Option<Promise<number>>>, g: () -> Option<Promise<number>>) { r.orElse(g) }"#,
        r#"type Pending = Promise<number>
export fn f(r: Promise<Option<number>>, g: (number) -> Option<Pending>) { r.flatMap(g) }"#,
        r#"export fn f(r: Promise<Option<number>>, g: (number) -> Option<Promise<number> | null>) { r.flatMap(g) }"#,
        r#"async fn pending(n: number): Option<Promise<number>> { Some(Promise.resolve(n)) }
export fn f(r: Option<number>) { r.flatMap(pending) }"#,
        r#"export async fn pending(n: number): Option<Promise<number>> { Some(Promise.resolve(n)) }"#,
        r#"export async fn pending(n: number): Option<Promise<number>> { unreachable }"#,
        r#"export async fn pending(): Option<Promise<number>> { None }"#,
        r#"export fn callback() {
    const pending: (number) -> Promise<Option<Promise<number>>> = (n) => {
        const _loaded = Promise.resolve(n) |> await
        None
    }
    pending
}"#,
        r#"export fn pending(n: number) {
    const loaded = Promise.resolve(n) |> await
    Some(Promise.resolve(loaded))
}"#,
        r#"export struct Holder { task: Promise<number> }
export impl Holder { async fn pending(self): Option<Promise<number>> { Some(self.task) } }"#,
        r#"export struct Holder { task: Promise<number> }
export impl Holder { async fn pending(self): Option<Promise<number>> { unreachable } }"#,
        r#"export fn callback() {
    (n: number) => {
        const loaded = Promise.resolve(n) |> await
        Some(Promise.resolve(loaded))
    }
}"#,
        r#"export fn f(r: Promise<Option<Promise<number>>>, h: (Promise<number>) -> string) {
    Some(h(r.await?))
}"#,
        r#"async fn pending(n: number): Option<Promise<number>> { Some(Promise.resolve(n)) }
export fn f(h: (Promise<number>) -> string) { Some(h(pending(1).await?)) }"#,
    ] {
        let compiled = compiler.compile_file(&tmp.path().join("bad.tg"), source.into());
        let diagnostic = compiled
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains("cannot preserve a promise"))
            .unwrap_or_else(|| {
                panic!(
                    "expected promise payload representation error for {source}: {:?}",
                    compiled.diagnostics
                )
            });
        assert_eq!(diagnostic.code.as_deref(), Some("E001"));
        assert!(
            diagnostic
                .help
                .as_deref()
                .is_some_and(|help| help.contains("wrap the promise in a record")),
            "{diagnostic:?}"
        );
    }
}

#[test]
fn synchronous_options_and_boxed_lifted_payloads_keep_promise_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = r#"
export fn synchronous(value: Option<Promise<number>>, fallback: () -> Option<Promise<number>>) {
    value.orElse(fallback)
}
export fn resultData(value: Promise<Result<number, string>>, mapper: (number) -> Result<Promise<number>, string>) {
    value.flatMap(mapper)
}
export struct Pending { task: Promise<number> }
export impl Pending {
    async fn boxed(self): Option<Pending> { Some(self) }
    async fn result(self): Result<Promise<number>, string> { Ok(self.task) }
}
export async fn asyncResult(task: Promise<number>): Result<Promise<number>, string> { Ok(task) }
export fn boxed(value: Promise<Option<number>>, mapper: (number) -> Option<Pending>) {
    value.flatMap(mapper)
}
export fn awaited(value: Promise<Option<number>>, mapper: (number) -> Promise<number>) {
    value.map(mapper)
}
export fn fallback(value: Option<number>, otherwise: () -> Promise<Option<number>>) {
    value.orElse(otherwise)
}
"#;
    fs::write(root.join("main.tg"), source).unwrap();
    let compiled =
        PackageCompiler::new(root.to_owned()).compile_file(&root.join("main.tg"), source.into());
    assert!(!compiled.has_errors(), "{:?}", compiled.diagnostics);
    fs::write(root.join("main.ts"), compiled.code).unwrap();
    fs::write(root.join("consumer.ts"), r#"
import { synchronous, resultData, boxed, awaited, fallback, asyncResult, Pending } from './main';
const task = Promise.resolve(7);
if (synchronous(task, () => undefined) !== task) throw Error('sync Option adopted promise');
if (synchronous(undefined, () => task) !== task) throw Error('sync fallback adopted promise');
const result: { ok: true; value: Promise<number> } | { ok: false; error: string } =
    await resultData(Promise.resolve({ ok: true, value: 1 }), () => ({ ok: true, value: task }));
if (!result.ok || result.value !== task || await result.value !== 7) throw Error('Result promise data');
const present: Pending | undefined = await boxed(Promise.resolve(1), () => ({ task }));
if (present?.task !== task) throw Error('record payload promise data');
const absent: Pending | undefined = await boxed(Promise.resolve(undefined), () => { throw Error('absent callback'); });
if (absent !== undefined) throw Error('absent boxed Option');
const mapped: number | undefined = await awaited(Promise.resolve(3), async n => n * 2);
if (mapped !== 6) throw Error('async mapper should await');
const recovered: number | undefined = await fallback(undefined, async () => 5);
if (recovered !== 5) throw Error('representable async fallback');
const methodOption: Pending | undefined = await Pending.boxed({ task });
if (methodOption?.task !== task) throw Error('async method boxed promise');
const methodResult = await Pending.result({ task });
if (!methodResult.ok || methodResult.value !== task) throw Error('async method Result promise data');
const namedResult = await asyncResult(task);
if (!namedResult.ok || namedResult.value !== task) throw Error('async named Result promise data');
"#).unwrap();
    let checked = Command::new("bun")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args([
            "--strict",
            "--noEmit",
            "--skipLibCheck",
            "--target",
            "ES2022",
            "--module",
            "ESNext",
            "--moduleResolution",
            "bundler",
        ])
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = Command::new("bun")
        .arg(root.join("consumer.ts"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[test]
fn imported_promised_options_do_not_expose_assimilated_promises_to_propagation_callbacks() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("foreign.d.ts"),
        "export declare function pending(): Promise<Promise<number> | undefined>;",
    )
    .unwrap();
    let source = r#"
import trusted { pending } from "./foreign"
export fn rejected(h: (Promise<number>) -> string) { Some(h(pending().await?)) }
"#;
    fs::write(tmp.path().join("main.tg"), source).unwrap();
    let compiled = PackageCompiler::new(tmp.path().to_owned())
        .compile_file(&tmp.path().join("main.tg"), source.into());
    assert!(
        compiled.has_errors(),
        "an adopted number cannot be supplied as a Promise"
    );
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E001")),
        "{:?}",
        compiled.diagnostics
    );
}
