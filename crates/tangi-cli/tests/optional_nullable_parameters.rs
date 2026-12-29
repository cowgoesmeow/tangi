use std::{fs, path::Path, process::Command};

fn checked(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}\n{output:?}");
}

#[test]
fn optional_nullable_parameters_preserve_three_states_and_legacy_options() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("package.json"), "{\"type\":\"commonjs\"}").unwrap();
    fs::write(
        root.join("wire.ts"),
        r#"
export function inspect(flag?: boolean | null, count?: number | null): string {
  return `${arguments.length}:${String(flag)}:${String(count)}`;
}
export function overloaded(flag?: boolean | null): string;
export function overloaded(flag?: boolean | null, count?: number | null): string;
export function overloaded(flag?: boolean | null, count?: number | null): string {
  return `${arguments.length}:${String(flag)}:${String(count)}`;
}
export function property(value: { flag?: boolean | null }): string {
  return Object.hasOwn(value, 'flag') ? String(value.flag) : 'absent';
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("main.tg"),
        r#"
import trusted { inspect, overloaded, property } from "./wire"
export fn states(flag: Settable<boolean>, count: Settable<number>): string { inspect(flag, count) }
export fn legacy(flag: Option<boolean>, count: Option<number>): string { inspect(flag, count) }
export fn overload(flag: Settable<boolean>): string { overloaded(flag) }
export fn omitted(): string { inspect() }
export fn literals(): string { inspect(false, 0) }
export fn prop(flag: Settable<boolean>): string { property({ flag: flag }) }
fn getCount(): Option<number> { Some(0) }
export fn liftedLegacy(flag: Option<boolean>): Option<string> { Some(inspect(flag, getCount()?)) }
export fn liftedPatch(flag: Settable<boolean>): Option<string> { Some(inspect(flag, getCount()?)) }
export fn implicitLegacy(flag: Option<boolean>): Option<string> { Some(flag |> inspect(getCount()?)) }
export fn explicitLegacy(flag: Option<boolean>): Option<string> { Some(flag |> inspect(_, getCount()?)) }
export fn implicitPatch(flag: Settable<boolean>): Option<string> { Some(flag |> inspect(getCount()?)) }
export fn explicitPatch(flag: Settable<boolean>): Option<string> { Some(flag |> inspect(_, getCount()?)) }
export fn bareLegacy(flag: Option<boolean>): string { flag |> inspect }
export fn barePatch(flag: Settable<boolean>): string { flag |> inspect }
export fn explicitClear(): string { inspect(Clear, Value(0)) }
export fn explicitUnchanged(): string { inspect(Unchanged, Value(0)) }
"#,
    )
    .unwrap();
    fs::write(root.join("driver.ts"), r#"
import { states, legacy, overload, omitted, literals, prop, liftedLegacy, liftedPatch, implicitLegacy, explicitLegacy, implicitPatch, explicitPatch, bareLegacy, barePatch, explicitClear, explicitUnchanged } from './main';
const checks: [string, string][] = [
  [states(undefined, undefined), '0:undefined:undefined'],
  [states(null, undefined), '1:null:undefined'],
  [states(undefined, null), '2:undefined:null'],
  [states(false, 0), '2:false:0'],
  [states(null, 0), '2:null:0'],
  [legacy(undefined, 0), '2:undefined:0'],
  [legacy(false, undefined), '1:false:undefined'],
  [legacy(undefined, undefined), '0:undefined:undefined'],
  [liftedLegacy(undefined) ?? 'failed', '2:undefined:0'],
  [liftedLegacy(false) ?? 'failed', '2:false:0'],
  [liftedPatch(null) ?? 'failed', '2:null:0'],
  [liftedPatch(undefined) ?? 'failed', '2:undefined:0'],
  [implicitLegacy(undefined) ?? 'failed', '2:undefined:0'],
  [explicitLegacy(undefined) ?? 'failed', '2:undefined:0'],
  [implicitLegacy(false) ?? 'failed', '2:false:0'],
  [explicitLegacy(false) ?? 'failed', '2:false:0'],
  [implicitPatch(null) ?? 'failed', '2:null:0'],
  [explicitPatch(null) ?? 'failed', '2:null:0'],
  [implicitPatch(undefined) ?? 'failed', '2:undefined:0'],
  [explicitPatch(undefined) ?? 'failed', '2:undefined:0'],
  [bareLegacy(undefined), '0:undefined:undefined'],
  [bareLegacy(false), '1:false:undefined'],
  [barePatch(null), '1:null:undefined'],
  [barePatch(undefined), '0:undefined:undefined'],
  [explicitClear(), '2:null:0'],
  [explicitUnchanged(), '2:undefined:0'],
  [overload(null), '1:null:undefined'],
  [omitted(), '0:undefined:undefined'],
  [literals(), '2:false:0'],
  [prop(undefined), 'absent'], [prop(null), 'null'], [prop(false), 'false'],
];
for (const [actual, expected] of checks) if (actual !== expected) throw Error(`${actual} != ${expected}`);
if (false) {
  // @ts-expect-error null is not absence in an ordinary Option
  legacy(null, 0);
}
"#).unwrap();
    let modules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules");
    let path = std::env::var_os("PATH").unwrap();
    let paths = std::iter::once(modules.join(".bin")).chain(std::env::split_paths(&path));
    checked(
        Command::new(env!("CARGO_BIN_EXE_tangi"))
            .current_dir(root)
            .env("PATH", std::env::join_paths(paths).unwrap())
            .args(["build", "main.tg", "--out-dir", "."]),
    );
    checked(
        Command::new("node")
            .current_dir(root)
            .arg(modules.join("typescript/bin/tsc"))
            .args([
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noEmitOnError",
                "--target",
                "es2022",
                "--module",
                "node16",
                "--outDir",
                "dist",
                "driver.ts",
            ]),
    );
    for runtime in ["node", "bun"] {
        checked(
            Command::new(runtime)
                .current_dir(root)
                .arg("dist/driver.js"),
        );
    }
}
