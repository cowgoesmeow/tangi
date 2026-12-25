use crate::interop::TsType;

pub(super) fn ty(t: &TsType, floe: bool) -> String {
    render_type(t, floe, false)
}

pub(super) fn parameter_ty(t: &TsType, floe: bool) -> String {
    render_type(t, floe, !floe)
}

fn render_type(t: &TsType, floe: bool, exact_optional: bool) -> String {
    match t {
        TsType::Union(parts) => {
            let mut types: Vec<_> = parts
                .iter()
                .map(|t| render_type(t, floe, exact_optional))
                .collect();
            if floe && t.is_nullable() {
                if !parts.contains(&TsType::Null) {
                    types.push("null".into());
                }
                if !parts.contains(&TsType::Undefined) {
                    types.push("undefined".into());
                }
            }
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
                        format!(
                            "{} | null | undefined",
                            render_type(&f.ty, floe, exact_optional)
                        )
                    } else if exact_optional && f.optional {
                        // Type queries include the undefined introduced by `?`.
                        // Our outbound objects omit that state, so do not claim
                        // an explicit undefined write under exact optional types.
                        match &f.ty {
                            TsType::Union(parts) => parts
                                .iter()
                                .filter(|part| !matches!(part, TsType::Undefined))
                                .map(|part| render_type(part, false, exact_optional))
                                .collect::<Vec<_>>()
                                .join(" | "),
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
                    ty(&p.ty, floe)
                ))
                .collect::<Vec<_>>()
                .join(", "),
            ty(return_type, floe)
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
        _ => t.is_nullable(),
    }
}

/// None is directional; Settable's null is a distinct, preserved state.
pub(super) fn convert(t: &TsType, value: &str, outbound: bool) -> String {
    match t {
        TsType::Union(parts) if t.is_nullable() => {
            let mut payload = parts
                .iter()
                .filter(|t| !matches!(t, TsType::Null | TsType::Undefined));
            let inner = if let (Some(inner), None) = (payload.next(), payload.next()) {
                convert(inner, value, outbound)
            } else {
                value.into()
            };
            let absent = if outbound && !parts.iter().any(|t| matches!(t, TsType::Undefined)) {
                "null"
            } else {
                "undefined"
            };
            format!("({value} == null ? {absent} : {inner})")
        }
        TsType::Array(inner) | TsType::Rest(inner) => {
            let converted = convert(inner, "$item", outbound);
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
            // Contextual tuple typing retains arity and element positions
            // without making the result readonly or asserting its payload types.
            format!(
                "([{}] satisfies [{}])",
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, t)| convert(t, &format!("{value}[{i}]"), outbound))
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
            format!(
                "({{ {} }})",
                fields
                    .iter()
                    .map(|f| {
                        let key = serde_json::Value::from(f.name.as_str());
                        let field = format!("{value}[{key}]");
                        let nullable =
                            matches!(&f.ty, TsType::Union(parts) if parts.contains(&TsType::Null));
                        let converted = if f.optional && outbound {
                            // The surrounding spread already excluded absence. Avoid
                            // reintroducing undefined into an exact optional write.
                            let payload = if let TsType::Union(parts) = &f.ty {
                                let mut parts = parts.iter().filter(|part| {
                                    !matches!(part, TsType::Null | TsType::Undefined)
                                });
                                match (parts.next(), parts.next()) {
                                    (Some(inner), None) => convert(inner, &field, outbound),
                                    _ => field.clone(),
                                }
                            } else {
                                convert(&f.ty, &field, outbound)
                            };
                            if nullable {
                                format!("({field} === null ? null : {payload})")
                            } else {
                                payload
                            }
                        } else if f.optional && nullable {
                            format!(
                                "({field} === null ? null : {})",
                                convert(&f.ty, &field, outbound)
                            )
                        } else if f.optional && !f.ty.is_nullable() {
                            // Parsed declarations can encode absence only in `?`, not
                            // in the payload type. Guard before walking nested values.
                            format!(
                                "({field} == null ? undefined : {})",
                                convert(&f.ty, &field, outbound)
                            )
                        } else {
                            convert(&f.ty, &field, outbound)
                        };
                        if f.optional && outbound {
                            // Option accepts both absence spellings, whereas Settable
                            // preserves null as Clear on optional nullable properties.
                            let absent = if !nullable {
                                format!("{field} == null")
                            } else {
                                format!("{field} === undefined")
                            };
                            format!("...({absent} ? {{}} : {{ [{key}]: {converted} }})")
                        } else {
                            format!("[{key}]: {converted}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        _ => value.into(),
    }
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::{convert, ty};
    use crate::interop::{ObjectField, TsType, native::Project};
    use std::{collections::BTreeMap, fs, path::PathBuf, process::Command};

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
const readonlyContract: { tuple: readonly [{ label: string | null | undefined }] | null | undefined } = bridge({});
const mutableContract: { tuple: [{ label: string | null | undefined }] | null | undefined } = bridge({ tuple: [{ label: 'mutable' }] });
if (readonlyContract.tuple !== undefined || mutableContract.tuple?.[0].label !== 'mutable') throw Error('tuple contracts');
const wire: { tuple?: [{ label: string | null }] } = outbound({ tuple: [{ label: undefined }] });
if (!wire.tuple || wire.tuple[0].label !== null) throw Error('outbound tuple');
wire.tuple[0] = { label: 'writable' };
if (wire.tuple[0].label !== 'writable') throw Error('mutable outbound tuple');
if (missing.object !== undefined || missing.array !== undefined || missing.tuple !== undefined) throw Error('missing payload');
for (const key of ['object', 'array', 'tuple']) {
  if (!Object.hasOwn(missing, key)) throw Error('missing absence field');
}
const present = bridge({ object: { label: null }, array: [{ label: null }, { label: 'present' }], tuple: [{ label: null }] });
if (!present.object || !present.array || !present.tuple) throw Error('dropped present payload');
if (present.object?.label !== undefined || present.array?.[0]?.label !== undefined || present.tuple?.[0].label !== undefined || present.array?.[1]?.label !== 'present') throw Error('nested conversion');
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
