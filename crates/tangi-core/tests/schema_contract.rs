#![cfg(feature = "native")]

use std::fs;
use std::process::Command;

use tangi_core::build::PackageCompiler;
use tangi_core::diagnostic::Severity;
use tangi_core::optimizer::{Options, with_options};

#[test]
fn schema_validation_does_not_capture_imported_string_methods() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("text.tg"),
        "export impl string { fn validate(self): boolean { self != \"\" } }",
    )
    .unwrap();
    let source = "import { for string } from \"./text\"\nexport fn accepted(input: string): boolean { input |> validate }";
    let path = root.join("main.tg");
    fs::write(&path, source).unwrap();
    let diagnostics = PackageCompiler::new(root.to_owned()).check_file(&path, source);
    assert!(
        !diagnostics.iter().any(|d| d.severity == Severity::Error),
        "{diagnostics:?}"
    );
}

#[test]
fn a_decoder_keeps_transforms_issue_paths_and_thenable_payloads() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("schema.ts"),
        r#"
export const issues = [{ message: 'invalid', path: ['items', { key: 1 }] }] as const;
export const payload = { then() { throw Error('success was assimilated'); } };
export const schema = { '~standard': {
    version: 1 as const, vendor: 'example',
    types: undefined as {input: string; output: number} | undefined,
    validate(value: unknown) {
        if (this.vendor !== 'example') throw Error('lost receiver');
        if (typeof value !== 'string') return Promise.resolve({ issues });
        return { value: value.length };
    }
} };
export const deferred = { '~standard': { version: 1 as const, vendor: 'example',
    validate(_value: unknown) { return { value: payload }; }
} };
"#,
    )
    .unwrap();
    let source = r#"
import { schema, deferred } from "./schema"
export type Wire = StandardSchema.Input<typeof schema>
export type Domain = StandardSchema.Output<typeof schema>
export fn decode(input: unknown) { StandardSchema.validate(schema, input) }
export fn deferredValue(input: unknown) { StandardSchema.validate(deferred, input) }
"#;
    let compiler = PackageCompiler::new(dir.to_owned());
    let path = dir.join("decoder.tg");
    let diagnostics = compiler.check_file(&path, source);
    assert!(
        !diagnostics.iter().any(|d| d.severity == Severity::Error),
        "{diagnostics:?}"
    );
    let output = compiler.compile_file(&path, source.into());
    assert!(!output.has_errors(), "{:?}", output.diagnostics);
    fs::write(dir.join("decoder.ts"), output.code).unwrap();
    fs::write(
        dir.join("consumer.ts"),
        r#"
import { decode, deferredValue, type Domain, type Wire } from './decoder';
import { issues, payload } from './schema';
const input: Wire = 'abc';
// @ts-expect-error a transform does not accept its decoded type as input
const bad: Wire = 3;
const ok = await decode(input);
if (!ok.ok) throw Error('valid input rejected');
const size: Domain = ok.value;
// @ts-expect-error the decoder returns the transformed number
const raw: string = ok.value;
if (size !== 3) throw Error('wrong output');
const rejected = await decode(4);
if (rejected.ok || rejected.error !== issues) throw Error('lost issue path or identity');
const deferred = await deferredValue(null);
if (!deferred.ok || deferred.value !== payload) throw Error('lost thenable');
"#,
    )
    .unwrap();
    check_consumer(dir);
    let invalid = "export fn wrong(input: unknown) { StandardSchema.validate(42, input) }";
    assert!(
        compiler
            .check_file(&path, invalid)
            .iter()
            .any(|d| d.severity == Severity::Error)
    );
}

fn check_consumer(dir: &std::path::Path) {
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    for result in [
        Command::new("bun")
            .current_dir(dir)
            .arg(tsc)
            .args([
                "--noEmit",
                "--strict",
                "--skipLibCheck",
                "--module",
                "esnext",
                "--moduleResolution",
                "bundler",
                "--target",
                "es2022",
                "consumer.ts",
            ])
            .output()
            .unwrap(),
        Command::new("bun")
            .current_dir(dir)
            .arg("consumer.ts")
            .output()
            .unwrap(),
    ] {
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
#[ignore = "requires experiments/tsrs-interop installed npm dependencies"]
fn zod_transforms_keep_distinct_input_and_output_across_a_public_decoder() {
    let experiment = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../experiments/tsrs-interop")
        .canonicalize()
        .unwrap();
    let tmp = tempfile::tempdir_in(experiment).unwrap();
    let root = tmp.path();
    fs::write(
        root.join("sdk.ts"),
        r#"
import { z } from "zod";
export const count = z.string().transform(value => value.length);
"#,
    )
    .unwrap();
    let source = r#"import { count } from "./sdk"
export type Wire = StandardSchema.Input<typeof count>
export type Size = StandardSchema.Output<typeof count>
export fn decode(input: unknown) { StandardSchema.validate(count, input) }
export const sizeCodec = { decode, encode: (size: Size) => `${size}` }
"#;
    let compiler = PackageCompiler::new(root.to_owned()).in_revision();
    let path = root.join("decode.tg");
    let diagnostics = compiler.check_file(&path, source);
    assert!(
        diagnostics.iter().all(|d| d.severity != Severity::Error),
        "{diagnostics:?}"
    );
    let output = compiler.compile_file(&path, source.into());
    fs::write(root.join("decode.ts"), output.code).unwrap();
    fs::write(
        root.join("consumer.ts"),
        r#"
import { decode, sizeCodec, type Wire, type Size } from "./decode";
const text: Wire = "abc";
// @ts-expect-error input cannot be the output number
const wrong: Wire = 3;
const result = await sizeCodec.decode(text);
if (!result.ok) throw Error("unexpected validation failure");
const size: Size = result.value;
if (sizeCodec.encode(size) !== "3") throw Error("wrong outbound policy");
// @ts-expect-error a transformed result is no longer a string
const invalid: string = result.value;
const invalidInput = await decode(3);
if (size !== 3 || invalidInput.ok) throw Error("wrong transform");
const path: readonly (PropertyKey | { readonly key: PropertyKey })[] | undefined = invalidInput.error[0].path;
"#,
    )
    .unwrap();
    check_consumer(root);
}

#[test]
fn static_catalog_arguments_remain_visible_to_a_bundler() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("consumer.ts"),
        "export function catalog<T>(data: T): T { return data }",
    )
    .unwrap();
    let source = r#"import { catalog } from "./consumer"
export const entries = catalog({ paths: ["home", "settings"] })"#;
    for enabled in [false, true] {
        let (output, report) = with_options(
            Options {
                enabled,
                explain: true,
            },
            || {
                PackageCompiler::new(dir.to_owned())
                    .compile_file(&dir.join("routes.tg"), source.into())
            },
        );
        assert!(!output.has_errors(), "{:?}", output.diagnostics);
        let compact: String = output.code.split_whitespace().collect();
        assert!(
            compact.contains("catalog({paths:[") || compact.contains("catalog({\"paths\":["),
            "{}",
            output.code
        );
        assert!(
            report
                .decisions
                .iter()
                .any(|decision| decision.optimization == "static-literal")
        );
    }
}
