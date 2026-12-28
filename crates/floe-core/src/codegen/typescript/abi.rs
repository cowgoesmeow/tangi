use crate::checker::Type;
use crate::interop::TsType;

use super::generator::TypeContext;
use super::match_emit::project_pattern_type;

type Source<'a> = Option<(&'a TypeContext, &'a Type)>;

pub(super) fn ty(t: &TsType, floe: bool) -> String {
    render_type(t, floe, false)
}

pub(super) fn parameter_ty(t: &TsType, floe: bool) -> String {
    render_type(t, floe, !floe)
}

fn union_member_type(t: &TsType, floe: bool, exact_optional: bool) -> String {
    let rendered = render_type(t, floe, exact_optional);
    if matches!(t, TsType::Function { .. }) {
        format!("({rendered})")
    } else {
        rendered
    }
}

fn render_type(t: &TsType, floe: bool, exact_optional: bool) -> String {
    match t {
        TsType::Union(parts) => {
            let types: Vec<_> = parts
                .iter()
                .map(|t| union_member_type(t, floe, exact_optional))
                .collect();
            types.join(" | ")
        }
        TsType::Array(t) | TsType::Rest(t) => {
            format!("Array<{}>", render_type(t, floe, exact_optional))
        }
        TsType::Tuple(ts) => format!(
            "[{}]",
            ts.iter()
                .map(|t| render_type(t, floe, exact_optional))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TsType::Object(fields) => format!(
            "{{ {} }}",
            fields
                .iter()
                .map(|f| format!(
                    "{}{}: {}",
                    serde_json::Value::from(f.name.as_str()),
                    if f.optional { "?" } else { "" },
                    if floe && f.optional && !f.ty.is_nullable() {
                        format!("{} | undefined", render_type(&f.ty, floe, exact_optional))
                    } else if exact_optional && f.optional {
                        // Type queries include the undefined introduced by `?`.
                        // Our outbound objects omit that state, so do not claim
                        // an explicit undefined write under exact optional types.
                        match &f.ty {
                            TsType::Union(parts) => {
                                let types = parts
                                    .iter()
                                    .filter(|part| !matches!(part, TsType::Undefined))
                                    .map(|part| union_member_type(part, false, exact_optional))
                                    .collect::<Vec<_>>();
                                if types.is_empty() {
                                    "never".into()
                                } else {
                                    types.join(" | ")
                                }
                            }
                            TsType::Undefined => "never".into(),
                            _ => render_type(&f.ty, false, exact_optional),
                        }
                    } else {
                        render_type(&f.ty, floe, exact_optional)
                    }
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        TsType::Generic { name, args } => format!(
            "{name}<{}>",
            args.iter()
                .map(|t| render_type(t, floe, exact_optional))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TsType::StandardMap { key, value } => format!(
            "Map<{}, {}>",
            render_type(key, floe, exact_optional),
            render_type(value, floe, exact_optional)
        ),
        TsType::Function {
            params,
            return_type,
        } => format!(
            "({}) => {}",
            params
                .iter()
                .enumerate()
                .map(|(i, p)| format!(
                    "{}p{i}{}: {}",
                    if matches!(p.ty, TsType::Rest(_)) {
                        "..."
                    } else {
                        ""
                    },
                    if p.optional { "?" } else { "" },
                    render_type(&p.ty, floe, exact_optional)
                ))
                .collect::<Vec<_>>()
                .join(", "),
            render_type(return_type, floe, exact_optional)
        ),
        TsType::Any | TsType::Unknown => "unknown".into(),
        _ => crate::interop::ts_type_to_string(t),
    }
}

pub(super) fn needs_conversion(t: &TsType) -> bool {
    match t {
        TsType::Array(inner) | TsType::Rest(inner) => needs_conversion(inner),
        TsType::Tuple(items) => items.iter().any(needs_conversion),
        TsType::Object(fields) => fields.iter().any(|f| f.optional || needs_conversion(&f.ty)),
        // Null and undefined already have their wire representations. A
        // nullable union only needs an adapter when its single payload does.
        // Multi-payload unions are deliberately left untouched by convert.
        TsType::Union(parts) if t.is_nullable() => {
            let mut payload = parts
                .iter()
                .filter(|t| !matches!(t, TsType::Null | TsType::Undefined));
            match (payload.next(), payload.next()) {
                (Some(inner), None) => needs_conversion(inner),
                _ => false,
            }
        }
        _ => false,
    }
}

fn convert_payload(parts: &[TsType], value: &str, outbound: bool, source: Source<'_>) -> String {
    let mut payload = parts
        .iter()
        .filter(|t| !matches!(t, TsType::Null | TsType::Undefined));
    match (payload.next(), payload.next()) {
        (Some(inner), None) => {
            let payload = source.map(|(ctx, ty)| (ctx, match ty {
                Type::Settable(inner) => inner.as_ref(),
                _ => ty.option_inner().unwrap_or(ty),
            }));
            convert_with_source(inner, value, outbound, payload)
        }
        _ => value.into(),
    }
}

/// None is undefined; null remains a distinct value in both directions.
pub(super) fn convert(t: &TsType, value: &str, outbound: bool) -> String {
    convert_with_source(t, value, outbound, None)
}

pub(super) fn convert_with_source(
    t: &TsType, value: &str, outbound: bool, source: Source<'_>,
) -> String {
    match t {
        TsType::Union(parts) if t.is_nullable() => {
            let inner = convert_payload(parts, "$nullable", outbound, source);
            if inner == "$nullable" {
                return value.into();
            }
            let mut converted = inner;
            if parts.contains(&TsType::Null) {
                converted = format!("$nullable === null ? null : {converted}");
            }
            if parts.contains(&TsType::Undefined) {
                converted = format!("$nullable === undefined ? undefined : {converted}");
            }
            format!("(($nullable: {}) => {converted})({value})", ty(t, outbound))
        }
        TsType::Array(inner) | TsType::Rest(inner) => {
            let item = source.map(|(ctx, ty)| (ctx, project_pattern_type(ctx, ty, None, None, 0)));
            let converted = convert_with_source(inner, "$item", outbound, item.as_ref().map(|(ctx, ty)| (*ctx, ty)));
            if converted == "$item" {
                value.into()
            } else {
                format!("{value}.map($item => {converted})")
            }
        }
        TsType::Tuple(parts) => {
            if !needs_conversion(t) {
                return value.into();
            }
            // Capture the tuple and each position once: element accessors and
            // the expression producing the tuple may both have effects.
            // `satisfies` retains a mutable tuple without asserting payloads.
            format!(
                "((([{}]: {}) => ([{}] satisfies [{}]))({value}))",
                (0..parts.len())
                    .map(|i| format!("$tuple{i}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                ty(t, outbound),
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let item = source.map(|(ctx, ty)| (ctx, project_pattern_type(ctx, ty, None, None, i)));
                        convert_with_source(t, &format!("$tuple{i}"), outbound, item.as_ref().map(|(ctx, ty)| (*ctx, ty)))
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                parts
                    .iter()
                    .map(|_| "unknown")
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        TsType::Object(fields) => {
            if !needs_conversion(t) {
                return value.into();
            }
            // Exclude declared keys from the rest copy before converting them:
            // spreading the original object would read their accessors twice.
            let bindings = fields.iter().enumerate().map(|(i, f)| {
                let key = serde_json::Value::from(f.name.as_str());
                format!("[{key}]: $value{i}")
            }).collect::<Vec<_>>().join(", ");
            format!(
                "(($object: {}) => {{ const {{ {bindings}, ...$rest }} = $object; return {{ ...$rest, {} }}; }})({value})",
                ty(t, outbound),
                fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        let key = serde_json::Value::from(f.name.as_str());
                        let field = format!("$value{i}");
                        let projected = source.filter(|_| needs_conversion(&f.ty))
                            .map(|(ctx, ty)| (ctx, project_pattern_type(ctx, ty, None, Some(&f.name), 0)));
                        let source = projected.as_ref().map(|(ctx, ty)| (*ctx, ty));
                        let preserve = f.preserves_clear();
                        if !f.optional {
                            return format!("[{key}]: {}", convert_with_source(&f.ty, &field, outbound, source));
                        }
                        // Read an accessor once. The presence check narrows the same
                        // value we convert, even when the getter is stateful.
                        let (nullable, payload) = match &f.ty {
                            TsType::Union(parts) => (
                                preserve,
                                convert_payload(parts, "$field", outbound, source),
                            ),
                            other => (matches!(other, TsType::Null), convert_with_source(other, "$field", outbound, source)),
                        };
                        let absent = "=== undefined";
                        let present = if nullable && payload != "$field" {
                            format!("($field === null ? null : {payload})")
                        } else {
                            payload
                        };
                        if !outbound {
                            return format!("...(($field => $field === undefined ? (Object.hasOwn($object, {key}) ? {{ [{key}]: undefined }} : {{}}) : {{ [{key}]: {present} }})({field}))");
                        }
                        format!("...(($field => $field {absent} ? {{}} : {{ [{key}]: {present} }})({field}))")
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        _ => value.into(),
    }
}

#[cfg(all(test, feature = "native"))]
#[path = "abi_tuple_tests.rs"]
mod tuple_tests;

#[cfg(all(test, feature = "native"))]
#[path = "abi_required_tests.rs"]
mod required_tests;

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::{convert, ty};
    use crate::interop::{ObjectField, TsType, native::Project};
    use std::{collections::BTreeMap, fs, path::PathBuf, process::Command};

    #[test]
    fn callback_optional_contracts_preserve_exact_writes() {
        let shape = TsType::Object(vec![ObjectField {
            name: "label".into(),
            optional: true,
            ty: TsType::Union(vec![TsType::Primitive("string".into()), TsType::Undefined]),
        }]);
        let callback = TsType::Function {
            params: Vec::new(),
            return_type: Box::new(shape),
        };
        let rendered = super::parameter_ty(&callback, false);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("consumer.ts");
        fs::write(
            &file,
            format!(
                "declare const callback: {rendered};\n\
             const publicCallback: () => {{ label?: string }} = callback;\n\
             declare const originalCallback: () => {{ label?: string }};\n\
             const candidateCallback: typeof callback = originalCallback;\n\
             const result = publicCallback();\n\
             const label: string | undefined = result.label;\n\
             // @ts-expect-error a string payload must not become unchecked\n\
             const invalid: number = result.label;\n"
            ),
        )
        .unwrap();
        let compiler = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../node_modules/typescript/bin/tsc");
        let checked = Command::new("bun")
            .arg(compiler)
            .args([
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noEmit",
                "--skipLibCheck",
                "--target",
                "ES2022",
            ])
            .arg(file)
            .output()
            .unwrap();
        assert!(
            checked.status.success(),
            "{}{}",
            String::from_utf8_lossy(&checked.stdout),
            String::from_utf8_lossy(&checked.stderr)
        );
        let empty = TsType::Object(vec![ObjectField {
            name: "absent".into(),
            optional: true,
            ty: TsType::Undefined,
        }]);
        assert_eq!(super::parameter_ty(&empty, false), "{ \"absent\"?: never }");
    }

    #[test]
    fn optional_nested_payload_without_union_guards_absence() {
        let payload = TsType::Object(vec![ObjectField {
            name: "label".into(),
            optional: false,
            ty: TsType::Union(vec![TsType::Primitive("string".into()), TsType::Null]),
        }]);
        let shape = TsType::Object(vec![
            ObjectField {
                name: "object".into(),
                optional: true,
                ty: payload.clone(),
            },
            ObjectField {
                name: "array".into(),
                optional: true,
                ty: TsType::Array(Box::new(payload.clone())),
            },
            ObjectField {
                name: "tuple".into(),
                optional: true,
                ty: TsType::Tuple(vec![payload]),
            },
        ]);
        let source = format!(
            "function bridge(value: {}) {{ return {}; }}\nfunction outbound(value: {}) {{ return {}; }}\n{}",
            ty(&shape, false),
            convert(&shape, "value", false),
            ty(&shape, true),
            convert(&shape, "value", true),
            r#"
const missing = bridge({});
let reads = 0;
const once = bridge({ get object() {
  if (++reads !== 1) throw Error('repeated optional read');
  return { label: null };
} });
if (reads !== 1 || once.object?.label !== null || !once.object) throw Error('optional read');
const writeOnce = outbound({ get object() {
  if (++reads !== 2) throw Error('repeated outbound read');
  return { label: null };
} });
if (writeOnce.object?.label !== null) throw Error('outbound conversion');
const readonlyContract: { tuple?: readonly [{ label: string | null | undefined }] | null | undefined } = bridge({});
const mutableContract: { tuple?: [{ label: string | null | undefined }] | null | undefined } = bridge({ tuple: [{ label: 'mutable' }] });
if (readonlyContract.tuple !== undefined || mutableContract.tuple?.[0].label !== 'mutable') throw Error('tuple contracts');
const wire: { tuple?: [{ label: string | null }] } = outbound({ tuple: [{ label: null }] });
if (!wire.tuple || wire.tuple[0].label !== null) throw Error('outbound tuple');
wire.tuple[0] = { label: 'writable' };
if (wire.tuple[0].label !== 'writable') throw Error('mutable outbound tuple');
if (missing.object !== undefined || missing.array !== undefined || missing.tuple !== undefined) throw Error('missing payload');
const extraSymbol = Symbol('extra');
for (const outboundDirection of [false, true]) {
  let declaredReads = 0, extraReads = 0, symbolReads = 0;
  const wider = {
    get object() { if (++declaredReads !== 1) throw Error('repeated declared accessor'); return { label: 'kept' }; },
    get extra() { if (++extraReads !== 1) throw Error('repeated extra accessor'); return 42; },
    get [extraSymbol]() { if (++symbolReads !== 1) throw Error('repeated symbol accessor'); return 'kept'; },
  };
  Object.defineProperty(wider, 'hidden', { get() { throw Error('read hidden property'); } });
  Object.setPrototypeOf(wider, { get inherited() { throw Error('read inherited property'); } });
  const result = outboundDirection ? outbound(wider) : bridge(wider);
  if (result.object?.label !== 'kept' || declaredReads !== 1 || extraReads !== 1 || symbolReads !== 1) throw Error('width getter counts');
  if (Object.getOwnPropertyDescriptor(result, 'extra')?.value !== 42 ||
      Object.getOwnPropertyDescriptor(result, extraSymbol)?.value !== 'kept') throw Error('extra own property lost');
  if (Object.hasOwn(result, 'hidden') || Object.hasOwn(result, 'inherited')) throw Error('copied hidden or inherited key');
}
for (const key of ['object', 'array', 'tuple']) {
  if (Object.hasOwn(missing, key)) throw Error('missing optional key must remain omitted');
}
const present = bridge({ object: { label: null }, array: [{ label: null }, { label: 'present' }], tuple: [{ label: null }] });
if (!present.object || !present.array || !present.tuple) throw Error('dropped present payload');
if (present.object?.label !== null || present.array?.[0]?.label !== null || present.tuple?.[0].label !== null || present.array?.[1]?.label !== 'present') throw Error('nested conversion');
"#
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("consumer.ts");
        fs::write(&file, &source).unwrap();
        let compiler = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../node_modules/typescript/bin/tsc");
        let checked = Command::new("bun")
            .arg(compiler)
            .args([
                "--strict",
                "--exactOptionalPropertyTypes",
                "--noEmit",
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
        let emitted = Project::open(dir.path())
            .unwrap()
            .emit_batch(
                &BTreeMap::from([(PathBuf::from("consumer.ts"), source)]),
                true,
                None,
            )
            .unwrap();
        let javascript = dir.path().join("consumer.js");
        fs::write(&javascript, &emitted[&PathBuf::from("consumer.js")]).unwrap();
        let ran = Command::new("bun").arg(&javascript).output().unwrap();
        assert!(
            ran.status.success(),
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
    }
}
