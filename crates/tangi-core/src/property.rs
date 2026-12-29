//! Finite, type-directed schemas shared by property validation and emission.
use crate::parser::ast::{RecordEntry, TypeDef, TypeExpr, TypeExprKind};
use std::collections::HashMap;

pub(crate) fn schema<'a, T: Clone + 'a>(
    ty: &TypeExpr<T>,
    lookup: &impl Fn(&str) -> Option<(&'a [String], &'a TypeDef<T>)>,
) -> Result<String, String> {
    expand(ty, lookup, &HashMap::new(), &mut Vec::new())
}
fn quote(s: &str) -> String {
    format!("\"{}\"", crate::codegen::escape_string(s))
}
// Substitute in the caller's environment before entering the declaration.
fn subst<T: Clone>(t: &TypeExpr<T>, v: &HashMap<String, TypeExpr<T>>) -> TypeExpr<T> {
    let mut t = t.clone();
    match &mut t.kind {
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            if let Some(x) = v.get(name) {
                return x.clone();
            }
            for a in type_args {
                *a = subst(a, v);
            }
        }
        TypeExprKind::Array(x) => **x = subst(x, v),
        TypeExprKind::Tuple(xs) | TypeExprKind::Intersection(xs) => {
            for x in xs {
                *x = subst(x, v)
            }
        }
        TypeExprKind::Record(fs) => {
            for f in fs {
                f.type_ann = subst(&f.type_ann, v)
            }
        }
        _ => {}
    }
    t
}

fn expand_declaration<'a, T: Clone + 'a>(
    def: &TypeDef<T>,
    lookup: &impl Fn(&str) -> Option<(&'a [String], &'a TypeDef<T>)>,
    local: &HashMap<String, TypeExpr<T>>,
    stack: &mut Vec<String>,
) -> Result<String, String> {
    match def {
        TypeDef::Alias(x) => expand(x, lookup, local, stack),
        TypeDef::StringLiteralUnion(xs) => Ok(format!(
            "[\"choice\",[{}]]",
            xs.iter()
                .map(|x| format!("[\"literal\",{}]", quote(x)))
                .collect::<Vec<_>>()
                .join(",")
        )),
        TypeDef::Record(entries) => {
            let mut fields = Vec::new();
            for entry in entries {
                match entry {
                    RecordEntry::Field(f) => fields.push(format!(
                        "[{},{}]",
                        quote(&f.name),
                        expand(&f.type_ann, lookup, local, stack)?
                    )),
                    RecordEntry::Spread(s) => {
                        let x = s.type_expr.clone().unwrap_or(TypeExpr {
                            kind: TypeExprKind::Named {
                                name: s.type_name.clone(),
                                type_args: vec![],
                                bounds: vec![],
                            },
                            span: s.span,
                        });
                        let spread = expand(&x, lookup, local, stack)?;
                        let inside = spread
                            .strip_prefix("[\"record\",[")
                            .and_then(|s| s.strip_suffix("]]"))
                            .ok_or("property record spread must be a record")?;
                        if !inside.is_empty() {
                            fields.push(inside.to_string());
                        }
                    }
                }
            }
            Ok(format!("[\"record\",[{}]]", fields.join(",")))
        }
        TypeDef::Union(variants) => {
            let mut choices = Vec::new();
            for v in variants {
                let count = v.fields.len();
                let mut fields = vec![format!(
                    "[{},[\"literal\",{}]]",
                    quote(crate::type_layout::TAG_FIELD),
                    quote(&v.name)
                )];
                for (i, f) in v.fields.iter().enumerate() {
                    let key = f
                        .name
                        .clone()
                        .unwrap_or_else(|| crate::type_layout::positional_field_name(i, count));
                    fields.push(format!(
                        "[{},{}]",
                        quote(&key),
                        expand(&f.type_ann, lookup, local, stack)?
                    ));
                }
                choices.push(format!("[\"record\",[{}]]", fields.join(",")));
            }
            if choices.is_empty() {
                return Err("empty property enum is unsupported".into());
            }
            Ok(format!("[\"choice\",[{}]]", choices.join(",")))
        }
    }
}

fn expand<'a, T: Clone + 'a>(
    ty: &TypeExpr<T>,
    lookup: &impl Fn(&str) -> Option<(&'a [String], &'a TypeDef<T>)>,
    vars: &HashMap<String, TypeExpr<T>>,
    stack: &mut Vec<String>,
) -> Result<String, String> {
    if stack.len() >= 32 {
        return Err("property type expansion exceeds 32 declarations".into());
    }
    let list = |xs: &[TypeExpr<T>], stack: &mut Vec<String>| -> Result<String, String> {
        Ok(xs
            .iter()
            .map(|x| expand(x, lookup, vars, stack))
            .collect::<Result<Vec<_>, _>>()?
            .join(","))
    };
    match &ty.kind {
        TypeExprKind::Array(x) => Ok(format!("[\"array\",{}]", expand(x, lookup, vars, stack)?)),
        TypeExprKind::Tuple(xs) => Ok(format!("[\"tuple\",[{}]]", list(xs, stack)?)),
        TypeExprKind::StringLiteral(s) => Ok(format!("[\"literal\",{}]", quote(s))),
        TypeExprKind::Record(fields) => Ok(format!(
            "[\"record\",[{}]]",
            fields
                .iter()
                .map(|f| Ok(format!(
                    "[{},{}]",
                    quote(&f.name),
                    expand(&f.type_ann, lookup, vars, stack)?
                )))
                .collect::<Result<Vec<_>, String>>()?
                .join(",")
        )),
        TypeExprKind::Named {
            name, type_args, ..
        } => {
            if let Some(value) = vars.get(name) {
                return expand(value, lookup, &HashMap::new(), stack);
            }
            match name.as_str() {
                "number" | "boolean" | "string" | "null" | "undefined" => {
                    return Ok(format!("[{}]", quote(name)));
                }
                "Array" if type_args.len() == 1 => {
                    return Ok(format!(
                        "[\"array\",{}]",
                        expand(&type_args[0], lookup, vars, stack)?
                    ));
                }
                "Option" if type_args.len() == 1 => {
                    return Ok(format!(
                        "[\"option\",{}]",
                        expand(&type_args[0], lookup, vars, stack)?
                    ));
                }
                "OneOf" => return Ok(format!("[\"choice\",[{}]]", list(type_args, stack)?)),
                "Result" if type_args.len() == 2 => {
                    return Ok(format!(
                        "[\"choice\",[[\"record\",[[\"ok\",[\"literal\",true]],[\"value\",{}]]],[\"record\",[[\"ok\",[\"literal\",false]],[\"error\",{}]]]]]",
                        expand(&type_args[0], lookup, vars, stack)?,
                        expand(&type_args[1], lookup, vars, stack)?
                    ));
                }
                _ => {}
            }
            if stack.contains(name) {
                return Err(format!("recursive property type {name} is unsupported"));
            }
            let (params, def) =
                lookup(name).ok_or_else(|| format!("unsupported property type {name}"))?;
            if params.len() != type_args.len() {
                return Err(format!(
                    "property type {name} requires concrete type arguments"
                ));
            }
            let local = params
                .iter()
                .cloned()
                .zip(type_args.iter().map(|x| subst(x, vars)))
                .collect();
            stack.push(name.clone());
            let result = expand_declaration(def, lookup, &local, stack);
            stack.pop();
            result.and_then(|schema| {
                if schema.len() > 65536 {
                    Err("property schema exceeds 64 KiB".into())
                } else {
                    Ok(schema)
                }
            })
        }
        _ => Err("unsupported property type expression".into()),
    }
}
