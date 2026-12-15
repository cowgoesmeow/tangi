use super::{
    compile, expect_ts_errors, fixture, rejected, require_contracts, run_checked, typecheck,
};
use std::fs;

#[test]
fn option_preserves_falsy_values_and_maps_nullish_to_absence() {
    let dir = fixture(&[(
        "main.fl",
        r#"
export let absent() -> Option<number> = { None }
export let present() -> Option<number> = { Some(0) }
export let classify(x: Option<number>) -> number = {
    match x { Some(n) -> n, None -> -1 }
}
"#,
    )]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        r#"
import { absent, present, classify } from './main';
console.log(JSON.stringify([
  absent() === undefined, present() === 0,
  classify(undefined), classify(null), classify(0), classify(7)
]));
"#,
    );
    assert_eq!(result.trim(), "[true,true,-1,-1,0,7]");
}

#[test]
fn settable_distinguishes_omitted_clear_and_concrete_fields() {
    let dir = fixture(&[(
        "main.fl",
        r#"
export type Patch = { name: Settable<string> = Unchanged }
export let omitted() -> Patch = { Patch {} }
export let untouched() -> Patch = { Patch { name: Unchanged } }
export let cleared() -> Patch = { Patch { name: Clear } }
export let concrete() -> Patch = { Patch { name: Value("") } }
"#,
    )]);
    compile(dir.path(), "main.fl");
    let result = run_checked(
        dir.path(),
        r#"
import { omitted, untouched, cleared, concrete } from './main';
const a = omitted(), b = untouched(), c = cleared(), d = concrete();
console.log(JSON.stringify([
  Object.hasOwn(a, 'name'), Object.hasOwn(b, 'name'),
  Object.hasOwn(c, 'name'), c.name, Object.hasOwn(d, 'name'), d.name
]));
"#,
    );
    assert_eq!(result.trim(), r#"[false,false,true,null,true,""]"#);
}

#[test]
fn nested_options_require_rejection() {
    // The nullable ABI cannot distinguish None from Some(None) or Some(()).
    // Keep that ABI: the supported subset must reject these types, not tag them.
    let dir = fixture(&[(
        "main.fl",
        r#"
export let outer() -> Option<Option<number>> = { None }
export let inner() -> Option<Option<number>> = { Some(None) }
"#,
    )]);
    if require_contracts() {
        rejected(dir.path(), "main.fl", &["E001"; 2]);
    } else {
        compile(dir.path(), "main.fl");
        let output = typecheck(dir.path(), "main.ts", true);
        expect_ts_errors(&output, "TS2304", 1);
        assert!(String::from_utf8_lossy(&output.stdout).contains("Cannot find name 'None'"));
    }
}

#[test]
fn unit_cannot_be_distinguished_from_absence() {
    let dir = fixture(&[(
        "main.fl",
        "export let outer() -> Option<()> = { None }\nexport let inner() -> Option<()> = { Some(()) }\n",
    )]);
    if require_contracts() {
        rejected(dir.path(), "main.fl", &["E001"; 2]);
    } else {
        compile(dir.path(), "main.fl");
        let result = run_checked(
            dir.path(),
            "import { outer, inner } from './main'; console.log(outer() === inner());",
        );
        assert_eq!(result.trim(), "true");
    }
}

#[test]
fn exported_adt_and_newtype_layout_survives_nested_module_paths() {
    let dir = fixture(&[
        (
            "domain/types.fl",
            r#"
export type Token = Token(string)
export type Event = | Idle | Message(string) | Pair(number, boolean)
export let token() -> Token = { Token("id") }
export let idle() -> Event = { Idle }
export let message() -> Event = { Message("hi") }
export let pair() -> Event = { Pair(3, false) }
"#,
        ),
        (
            "app/main.fl",
            r#"
import { Token, token } from "../domain/types"
export let read() -> Token = { token() }
"#,
        ),
    ]);
    for file in ["domain/types.fl", "app/main.fl"] {
        compile(dir.path(), file);
    }
    let result = run_checked(
        dir.path(),
        r#"
import type { Token, Event } from './domain/types.d.fl';
import type { read as declaredRead } from './app/main.d.fl';
import { token, idle, message, pair } from './domain/types';
import { read } from './app/main';
const declared: typeof declaredRead = read;
const id: Token = declared();
const events: Event[] = [idle(), message(), pair()];
console.log(JSON.stringify([id, token(), events]));
"#,
    );
    assert_eq!(
        result.trim(),
        r#"[{"__tag":"Token","value":"id"},{"__tag":"Token","value":"id"},[{"__tag":"Idle"},{"__tag":"Message","value":"hi"},{"__tag":"Pair","_0":3,"_1":false}]]"#
    );

    fs::write(
        dir.path().join("invalid.ts"),
        r#"
import type { Token, Event } from './domain/types.d.fl';
const badToken: Token = { __tag: 'Token', value: 1 };
const badPayload: Event = { __tag: 'Message', value: false };
const badTag: Event = { __tag: 'Other' };
"#,
    )
    .expect("write invalid declaration consumer");
    let output = typecheck(dir.path(), "invalid.ts", true);
    assert!(!output.status.success(), "{output:?}");
    expect_ts_errors(&output, "TS2322", 3);
    assert!(!dir.path().join("dist/invalid.js").exists());

    fs::write(
        dir.path().join("missing.ts"),
        r#"
import type { Token } from './types.d.fl';
const token: Token = { __tag: 'Token', value: 'id' };
"#,
    )
    .expect("write incorrect module path");
    let output = typecheck(dir.path(), "missing.ts", true);
    assert!(!output.status.success(), "{output:?}");
    expect_ts_errors(&output, "TS2307", 1);
    assert!(!dir.path().join("dist/missing.js").exists());
}

#[test]
fn structural_alias_accepts_literals_but_nominal_values_require_identity() {
    let dir = fixture(&[(
        "main.fl",
        r#"
typealias Coordinates = { x: number }
type Point = { x: number }
let structural(p: Coordinates) -> number = { p.x }
let nominal(p: Point) -> number = { p.x }
export let run() -> number = { structural({ x: 2 }) + nominal(Point { x: 3 }) }
"#,
    )]);
    compile(dir.path(), "main.fl");
    assert_eq!(
        run_checked(
            dir.path(),
            "import { run } from './main'; console.log(run());"
        )
        .trim(),
        "5"
    );

    for source in [
        "type Point = { x: number }\ntype Vector = { x: number }\nexport let wrong() -> Point = { Vector { x: 1 } }\n",
        "type Point = { x: number }\nexport let wrong() -> Point = { { x: 1 } }\n",
        "type UserId = UserId(string)\ntype Email = Email(string)\nexport let wrong() -> UserId = { Email(\"a\") }\n",
        "type UserId = UserId(string)\nexport let wrong() -> UserId = { \"a\" }\n",
        "type Event = | Message(string) | Idle\nexport let wrong() -> Event = { Message(1) }\n",
        "export let wrong() -> Option<number> = { Some(\"a\") }\n",
        "export let wrong() -> Settable<string> = { Value(1) }\n",
    ] {
        let invalid = fixture(&[("main.fl", source)]);
        let diagnostic = rejected(invalid.path(), "main.fl", &["E001"]);
        assert!(diagnostic.contains("expected"), "{diagnostic}");
        assert!(diagnostic.contains("main.fl"), "{diagnostic}");
    }
}
