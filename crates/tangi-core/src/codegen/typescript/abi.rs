use crate::checker::Type;
use crate::interop::{TsType, admits_undefined};

use super::generator::TypeContext;
use super::match_emit::project_pattern_type;

type Source<'a> = Option<(&'a TypeContext, &'a Type)>;

pub(super) fn ty(t: &TsType, tangi: bool) -> String {
    render_type(t, tangi, false)
}

pub(super) fn parameter_ty(t: &TsType, tangi: bool) -> String {
    render_type(t, tangi, !tangi)
}

fn union_member_type(t: &TsType, tangi: bool, exact_optional: bool) -> String {
    let rendered = render_type(t, tangi, exact_optional);
    if matches!(t, TsType::Function { .. }) {
        format!("({rendered})")
    } else {
        rendered
    }
}

fn render_type(t: &TsType, tangi: bool, exact_optional: bool) -> String {
    match t {
        TsType::Union(parts) => {
            let types: Vec<_> = parts
                .iter()
                .map(|t| union_member_type(t, tangi, exact_optional))
                .collect();
            types.join(" | ")
        }
        TsType::Array(t) | TsType::Rest(t) => {
            format!("Array<{}>", render_type(t, tangi, exact_optional))
        }
        TsType::Tuple(ts) => format!(
            "[{}]",
            ts.iter()
                .map(|t| render_type(t, tangi, exact_optional))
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
                    if f.optional || (tangi && admits_undefined(&f.ty)) {
                        "?"
                    } else {
                        ""
                    },
                    if tangi && f.optional && !f.ty.is_nullable() {
                        format!("{} | undefined", render_type(&f.ty, tangi, exact_optional))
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
                        render_type(&f.ty, tangi, exact_optional)
                    }
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        TsType::Generic { name, args } => format!(
            "{name}<{}>",
            args.iter()
                .map(|t| render_type(t, tangi, exact_optional))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TsType::StandardMap { key, value } => format!(
            "Map<{}, {}>",
            render_type(key, tangi, exact_optional),
            render_type(value, tangi, exact_optional)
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
                    render_type(&p.ty, tangi, exact_optional)
                ))
                .collect::<Vec<_>>()
                .join(", "),
            render_type(return_type, tangi, exact_optional)
        ),
        TsType::Any | TsType::Unknown => "unknown".into(),
        _ => crate::interop::ts_type_to_string(t),
    }
}

pub(super) fn needs_conversion(t: &TsType) -> bool {
    match t {
        TsType::Array(inner) | TsType::Rest(inner) => needs_conversion(inner),
        TsType::Tuple(items) => items.iter().any(needs_conversion),
        TsType::Object(fields) => fields
            .iter()
            .any(|f| f.optional || admits_undefined(&f.ty) || needs_conversion(&f.ty)),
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

pub(super) fn record_helper(name: &str, shadowed_global: bool) -> String {
    let root = if shadowed_global { "" } else { "globalThis." };
    format!(
        r#"function {name}<T extends object>(source: object, result: T, ...declared: string[]): T {{
  for (const key of {root}Reflect.ownKeys(source)) {{
    if (typeof key === "string" && declared.includes(key)) continue;
    if (!{root}Object.prototype.propertyIsEnumerable.call(source, key)) continue;
    {root}Object.defineProperty(result, key, {{ value: {root}Reflect.get(source, key), enumerable: true, writable: true, configurable: true }});
  }}
  return result;
}}

"#
    )
}

fn convert_payload(helper: &str, parts: &[TsType], value: &str, source: Source<'_>) -> String {
    let mut payload = parts
        .iter()
        .filter(|t| !matches!(t, TsType::Null | TsType::Undefined));
    match (payload.next(), payload.next()) {
        (Some(inner), None) => {
            let payload = source.map(|(ctx, ty)| {
                (
                    ctx,
                    match ty {
                        Type::Settable(inner) => inner.as_ref(),
                        _ => ty.option_inner().unwrap_or(ty),
                    },
                )
            });
            convert(helper, inner, value, payload)
        }
        _ => value.into(),
    }
}

/// Adapt outgoing optional properties. Inbound values already use the wire representation.
pub(super) fn convert(helper: &str, t: &TsType, value: &str, source: Source<'_>) -> String {
    match t {
        TsType::Union(parts) if t.is_nullable() => {
            let inner = convert_payload(helper, parts, "$nullable", source);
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
            format!("(($nullable: {}) => {converted})({value})", ty(t, true))
        }
        TsType::Array(inner) | TsType::Rest(inner) => {
            let item = source.map(|(ctx, ty)| (ctx, project_pattern_type(ctx, ty, None, None, 0)));
            let converted = convert(
                helper,
                inner,
                "$item",
                item.as_ref().map(|(ctx, ty)| (*ctx, ty)),
            );
            if converted == "$item" {
                value.into()
            } else {
                // Map once so accessor-backed elements are read and adapted in
                // order, and holes retain map's existing sparse semantics.
                // Returning the source on the unchanged path preserves foreign
                // mutations of the caller's container.
                format!(
                    "(($array: {}) => {{ let $changed = false; const $result = $array.map($item => {{ const $converted = {converted}; if ($converted !== $item) $changed = true; return $converted; }}); return $changed ? $result : $array as {}; }})({value})",
                    ty(t, true),
                    parameter_ty(t, false),
                )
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
                "(($tuple: {}) => ([{}] satisfies [{}]))({value})",
                ty(t, true),
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let item = source
                            .map(|(ctx, ty)| (ctx, project_pattern_type(ctx, ty, None, None, i)));
                        convert(
                            helper,
                            t,
                            &format!("$tuple[{i}]"),
                            item.as_ref().map(|(ctx, ty)| (*ctx, ty)),
                        )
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
            // A Tangi Option can omit a key which the foreign parameter
            // requires even when its value is undefined. Preserve identity
            // when every required key is already present.
            let existing = if fields
                .iter()
                .all(|f| !f.optional && !needs_conversion(&f.ty))
            {
                let checks = fields
                    .iter()
                    .filter(|f| admits_undefined(&f.ty))
                    .map(|f| {
                        format!(
                            "Object.prototype.hasOwnProperty.call($object, {})",
                            serde_json::Value::from(f.name.as_str())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" && ");
                format!("{checks} ? $object as {} : ", ty(t, false))
            } else {
                String::new()
            };
            // Finish converting each declared property before reading the next.
            // Copy only additional enumerable own keys after every conversion succeeds.
            let declared = fields
                .iter()
                .map(|f| {
                    let key = serde_json::Value::from(f.name.as_str());
                    key.to_string()
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "(($object: {}) => {existing}{helper}($object, {{ {} }}, {declared}))({value})",
                ty(t, true),
                fields
                    .iter()
                    .map(|f| {
                        let key = serde_json::Value::from(f.name.as_str());
                        let field = format!("$object[{key}]");
                        let projected = source.filter(|_| needs_conversion(&f.ty))
                            .map(|(ctx, ty)| (ctx, project_pattern_type(ctx, ty, None, Some(&f.name), 0)));
                        let source = projected.as_ref().map(|(ctx, ty)| (*ctx, ty));
                        let preserve = f.preserves_clear();
                        if !f.optional {
                            return format!("[{key}]: {}", convert(helper, &f.ty, &field, source));
                        }
                        // Read an accessor once. The presence check narrows the same
                        // value we convert, even when the getter is stateful.
                        let (nullable, payload) = match &f.ty {
                            TsType::Union(parts) => (
                                preserve,
                                convert_payload(helper, parts, "$field", source),
                            ),
                            other => (matches!(other, TsType::Null), convert(helper, other, "$field", source)),
                        };
                        let absent = "=== undefined";
                        let present = if nullable && payload != "$field" {
                            format!("($field === null ? null : {payload})")
                        } else {
                            payload
                        };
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
            "{}function outbound(value: {}) {{ return {}; }}\n{}",
            super::record_helper("$copy", false),
            ty(&shape, true),
            convert("$copy", &shape, "value", None),
            r#"
const missing = outbound({});
let reads = 0;
const once = outbound({ get object() {
  if (++reads !== 1) throw Error('repeated optional read');
  return { label: null };
} });
if (reads !== 1 || once.object?.label !== null || !once.object) throw Error('optional read');
const writeOnce = outbound({ get object() {
  if (++reads !== 2) throw Error('repeated outbound read');
  return { label: null };
} });
if (writeOnce.object?.label !== null) throw Error('outbound conversion');
const readonlyContract: { tuple?: readonly [{ label: string | null | undefined }] | null | undefined } = outbound({});
const wire: { tuple?: [{ label: string | null }] } = outbound({ tuple: [{ label: null }] });
if (!wire.tuple || wire.tuple[0].label !== null) throw Error('outbound tuple');
wire.tuple[0] = { label: 'writable' };
if (wire.tuple[0].label !== 'writable') throw Error('mutable outbound tuple');
if (missing.object !== undefined || missing.array !== undefined || missing.tuple !== undefined) throw Error('missing payload');
const extraSymbol = Symbol('extra');
{
  let declaredReads = 0, extraReads = 0, symbolReads = 0;
  const wider = {
    get object() { if (++declaredReads !== 1) throw Error('repeated declared accessor'); return { label: 'kept' }; },
    get extra() { if (++extraReads !== 1) throw Error('repeated extra accessor'); return 42; },
    get [extraSymbol]() { if (++symbolReads !== 1) throw Error('repeated symbol accessor'); return 'kept'; },
  };
  Object.defineProperty(wider, 'hidden', { get() { throw Error('read hidden property'); } });
  Object.setPrototypeOf(wider, { get inherited() { throw Error('read inherited property'); } });
  const result = outbound(wider);
  if (result.object?.label !== 'kept' || declaredReads !== 1 || extraReads !== 1 || symbolReads !== 1) throw Error('width getter counts');
  if (Object.getOwnPropertyDescriptor(result, 'extra')?.value !== 42 ||
      Object.getOwnPropertyDescriptor(result, extraSymbol)?.value !== 'kept') throw Error('extra own property lost');
  if (Object.hasOwn(result, 'hidden') || Object.hasOwn(result, 'inherited')) throw Error('copied hidden or inherited key');
}
for (const key of ['object', 'array', 'tuple']) {
  if (Object.hasOwn(missing, key)) throw Error('missing optional key must remain omitted');
}
const present = outbound({ object: { label: null }, array: [{ label: null }, { label: 'present' }], tuple: [{ label: null }] });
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
