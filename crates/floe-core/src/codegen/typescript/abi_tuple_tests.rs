use super::{convert, ty};
use crate::interop::{ObjectField, TsType};
use std::{fs, path::Path, process::Command};

#[test]
fn fixed_tuple_optional_fields_are_exact_and_evaluated_once() {
    let optional = |name: &str, payload: &str| ObjectField {
        name: name.into(),
        optional: true,
        ty: TsType::Union(vec![TsType::Primitive(payload.into()), TsType::Undefined]),
    };
    let shape = TsType::Tuple(vec![
        TsType::Object(vec![optional("label", "string"), optional("count", "number")]),
        TsType::Object(vec![optional("enabled", "boolean"), optional("note", "string")]),
    ]);
    let source = format!(
        "function outbound(value: {}) {{ return {}; }}\n\
         function inbound(value: {}) {{ return {}; }}\n\
         function expression() {{ return {}; }}\n{}",
        ty(&shape, true),
        convert(&shape, "value", true),
        ty(&shape, false),
        convert(&shape, "value", false),
        convert(&shape, "produce()", true),
        r#"
let calls = 0;
let positions = [0, 0];
let fields = [0, 0, 0, 0];
function produce(): [{ label?: string | undefined; count?: number | undefined }, { enabled?: boolean | undefined; note?: string | undefined }] {
  calls++;
  return [
    { get label() { fields[0]++; return undefined; }, get count() { fields[1]++; return 0; } },
    { get enabled() { fields[2]++; return false; }, get note() { fields[3]++; return ''; } },
  ];
}
const tuple = produce();
const accessorTuple: typeof tuple = [
  undefined as never, undefined as never,
];
Object.defineProperty(accessorTuple, '0', { get() { positions[0]++; return tuple[0]; } });
Object.defineProperty(accessorTuple, '1', { get() { positions[1]++; return tuple[1]; } });
const wire: [{ label?: string; count?: number }, { enabled?: boolean; note?: string }] = outbound(accessorTuple);
if (positions.some(n => n !== 1) || fields.some(n => n !== 1)) throw Error('repeated tuple or field read');
if (wire.length !== 2 || Object.hasOwn(wire[0], 'label') || wire[0].count !== 0 || wire[1].enabled !== false || wire[1].note !== '') throw Error('tuple payload');
wire[0] = { label: 'mutable' };
// @ts-expect-error position one must retain its distinct fields and payloads
wire[1] = { enabled: 'wrong' };
const empty: [{ label?: string; count?: number }, { enabled?: boolean; note?: string }] = outbound([{ label: undefined, count: undefined }, { enabled: undefined, note: undefined }]);
if (Object.keys(empty[0]).length || Object.keys(empty[1]).length) throw Error('absent own keys');
fields = [0, 0, 0, 0];
const expr = expression();
if (calls !== 2 || fields.some(n => n !== 1) || expr[0].count !== 0 || expr[1].enabled !== false) throw Error('repeated expression');
positions = [0, 0];
fields = [0, 0, 0, 0];
const inboundTuple: Parameters<typeof inbound>[0] = [undefined as never, undefined as never];
Object.defineProperty(inboundTuple, '0', { get() { positions[0]++; return { get label() { fields[0]++; return undefined; }, get count() { fields[1]++; return 0; } }; } });
Object.defineProperty(inboundTuple, '1', { get() { positions[1]++; return { get enabled() { fields[2]++; return false; }, get note() { fields[3]++; return ''; } }; } });
const received: [{ label?: string | null | undefined; count?: number | null | undefined }, { enabled?: boolean | null | undefined; note?: string | null | undefined }] = inbound(inboundTuple);
if (positions.some(n => n !== 1) || fields.some(n => n !== 1) || received[0].count !== 0 || received[1].enabled !== false) throw Error('inbound effects');
if (!Object.hasOwn(received[0], 'label') || received[0].label !== undefined) throw Error('explicit undefined read lost its key');
const omitted = inbound([{}, {}]);
if (Object.hasOwn(omitted[0], 'label') || Object.hasOwn(omitted[1], 'note')) throw Error('omitted read acquired a key');
"#,
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tuple.ts");
    fs::write(&file, source).unwrap();
    let compiler = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(compiler)
        .args(["--strict", "--exactOptionalPropertyTypes", "--noEmitOnError", "--skipLibCheck", "--target", "ES2022"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(checked.status.success(), "{}{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr));
    let ran = Command::new("node").arg(file.with_extension("js")).output().unwrap();
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}
