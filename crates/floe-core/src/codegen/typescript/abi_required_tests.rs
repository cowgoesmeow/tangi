use super::{convert, ty};
use crate::interop::{ObjectField, TsType};
use std::{fs, path::Path, process::Command};

#[test]
fn required_nullable_and_nested_accessors_are_read_once() {
    let leaf = TsType::Object(vec![ObjectField {
        name: "label".into(),
        optional: false,
        ty: TsType::Union(vec![TsType::Primitive("string".into()), TsType::Null]),
    }]);
    let shape = TsType::Object(vec![
        ObjectField {
            name: "nested".into(),
            optional: false,
            ty: leaf.clone(),
        },
        ObjectField {
            name: "nullable".into(),
            optional: false,
            ty: TsType::Union(vec![leaf, TsType::Null]),
        },
    ]);
    let source = format!(
        "function inbound(value: {}) {{ return {}; }}\nfunction outbound(value: {}) {{ return {}; }}\nfunction expression() {{ return {}; }}\n{}",
        ty(&shape, false),
        convert(&shape, "value", false),
        ty(&shape, true),
        convert(&shape, "value", true),
        convert(&shape, "produce()", false),
        r#"
for (const outboundDirection of [false, true]) {
  let nested = 0, nullable = 0, labels = 0;
  const value = {
    get nested() { if (++nested !== 1) throw Error('nested repeated'); return { get label() { labels++; return 'kept'; } }; },
    get nullable() { if (++nullable !== 1) throw Error('nullable repeated'); return { get label() { labels++; return 'kept'; } }; },
  };
  const result = outboundDirection ? outbound(value) : inbound(value);
  if (result !== value || Number(nested) !== 0 || Number(nullable) !== 0 || Number(labels) !== 0) throw Error('identity conversion read getters');
  if (result.nested.label !== 'kept' || result.nullable?.label !== 'kept' || nested !== 1 || nullable !== 1 || labels !== 2) throw Error('payload');
}
const received: { nested: { label: string | null }; nullable: { label: string | null } | null } = inbound({ nested: { label: null }, nullable: null });
if (received.nested.label !== null || received.nullable !== null) throw Error('inbound null');
let calls = 0, nullReads = 0;
function produce(): Parameters<typeof inbound>[0] {
  calls++;
  return { nested: { get label() { if (++nullReads !== 1) throw Error('null read repeated'); return null; } }, nullable: null };
}
const expressionResult = expression();
if (calls !== 1 || Number(nullReads) !== 0 || expressionResult.nested.label !== null || nullReads !== 1 || expressionResult.nullable !== null) throw Error('expression conversion');
const sent: { nested: { label: string | null }; nullable: { label: string | null } | null } = outbound({ nested: { label: null }, nullable: null });
if (sent.nested.label !== null || sent.nullable !== null) throw Error('outbound null');
if (!Object.hasOwn(sent, 'nested') || !Object.hasOwn(sent, 'nullable')) throw Error('required keys');
"#,
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("required.ts");
    fs::write(&file, source).unwrap();
    let compiler =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc");
    let checked = Command::new("bun")
        .arg(compiler)
        .args([
            "--strict",
            "--exactOptionalPropertyTypes",
            "--noEmitOnError",
            "--skipLibCheck",
            "--target",
            "ES2022",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let ran = Command::new("node")
        .arg(file.with_extension("js"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}
