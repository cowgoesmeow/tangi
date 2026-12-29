use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use tangi_core::parser::ast::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Ty {
    Bool,
    Int,
    Record(Vec<(String, Ty)>),
    Enum(String, Vec<(String, Vec<(String, Ty)>)>),
}

impl Ty {
    pub fn fields(&self) -> Result<&[(String, Ty)]> {
        match self {
            Self::Record(fields) => Ok(fields),
            _ => bail!("expected a record"),
        }
    }
    pub fn variants(&self) -> Result<&[(String, Vec<(String, Ty)>)]> {
        match self {
            Self::Enum(_, variants) => Ok(variants),
            _ => bail!("expected an enum"),
        }
    }
}

pub(super) struct Types<'a> {
    pub declarations: HashMap<&'a str, &'a TypeDecl>,
}

impl<'a> Types<'a> {
    pub fn resolve(&self, annotation: Option<&TypeExpr>) -> Result<Ty> {
        self.resolve_inner(
            annotation.context("explicit type annotation required")?,
            &mut Vec::new(),
        )
    }
    fn resolve_inner(&self, annotation: &TypeExpr, stack: &mut Vec<String>) -> Result<Ty> {
        Ok(match &annotation.kind {
            TypeExprKind::Named {
                name,
                type_args,
                bounds,
            } => {
                ensure!(bounds.is_empty(), "trait bounds are unsupported in proofs");
                if name == "Option" && type_args.len() == 1 {
                    let inner = self.resolve_inner(&type_args[0], stack)?;
                    Ty::Enum(
                        "Option".into(),
                        vec![
                            ("None".into(), vec![]),
                            ("Some".into(), vec![("0".into(), inner)]),
                        ],
                    )
                } else {
                    ensure!(
                        type_args.is_empty(),
                        "generic types are unsupported except Option<T>"
                    );
                    match name.as_str() {
                        "boolean" => Ty::Bool,
                        "number" => Ty::Int,
                        _ => {
                            ensure!(!stack.contains(name), "recursive proof type {name}");
                            let declaration = self
                                .declarations
                                .get(name.as_str())
                                .with_context(|| format!("unsupported type {name}"))?;
                            ensure!(
                                declaration.type_params.is_empty() && !declaration.opaque,
                                "generic or opaque type {name} is unsupported"
                            );
                            stack.push(name.clone());
                            let ty = match &declaration.def {
                                TypeDef::Alias(inner) => self.resolve_inner(inner, stack)?,
                                TypeDef::Record(entries) => {
                                    let mut fields = Vec::new();
                                    for entry in entries {
                                        match entry {
                                            RecordEntry::Field(field) => {
                                                ensure!(
                                                    field.default.is_none(),
                                                    "record defaults are unsupported in proofs"
                                                );
                                                fields.push((
                                                    field.name.clone(),
                                                    self.resolve_inner(&field.type_ann, stack)?,
                                                ));
                                            }
                                            RecordEntry::Spread(spread) => {
                                                let inherited = if let Some(ty) = &spread.type_expr
                                                {
                                                    self.resolve_inner(ty, stack)?
                                                } else {
                                                    self.resolve_inner(
                                                        &named(&spread.type_name, spread.span),
                                                        stack,
                                                    )?
                                                };
                                                fields.extend_from_slice(inherited.fields()?);
                                            }
                                        }
                                    }
                                    fields.sort_by(|a, b| a.0.cmp(&b.0));
                                    ensure!(
                                        fields.windows(2).all(|pair| pair[0].0 != pair[1].0),
                                        "duplicate record fields"
                                    );
                                    Ty::Record(fields)
                                }
                                TypeDef::Union(variants) => Ty::Enum(
                                    name.clone(),
                                    variants
                                        .iter()
                                        .map(|variant| {
                                            Ok((
                                                variant.name.clone(),
                                                variant
                                                    .fields
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(index, field)| {
                                                        Ok((
                                                            field.name.clone().unwrap_or_else(
                                                                || index.to_string(),
                                                            ),
                                                            self.resolve_inner(
                                                                &field.type_ann,
                                                                stack,
                                                            )?,
                                                        ))
                                                    })
                                                    .collect::<Result<Vec<_>>>()?,
                                            ))
                                        })
                                        .collect::<Result<Vec<_>>>()?,
                                ),
                                _ => bail!("unsupported type definition {name}"),
                            };
                            stack.pop();
                            ty
                        }
                    }
                }
            }
            TypeExprKind::Record(fields) => {
                let mut fields = fields
                    .iter()
                    .map(|field| {
                        Ok((
                            field.name.clone(),
                            self.resolve_inner(&field.type_ann, stack)?,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                Ty::Record(fields)
            }
            _ => bail!("unsupported proof type"),
        })
    }
    pub fn named(&self, name: &str) -> Result<Ty> {
        let declaration = self
            .declarations
            .get(name)
            .with_context(|| format!("unknown type {name}"))?;
        let annotation = named(name, declaration_span(declaration));
        self.resolve(Some(&annotation))
    }
}

fn named(name: &str, span: tangi_core::lexer::span::Span) -> TypeExpr {
    TypeExpr {
        kind: TypeExprKind::Named {
            name: name.into(),
            type_args: vec![],
            bounds: vec![],
        },
        span,
    }
}

fn declaration_span(declaration: &TypeDecl) -> tangi_core::lexer::span::Span {
    match &declaration.def {
        TypeDef::Alias(ty) => ty.span,
        TypeDef::Record(entries) => entries
            .first()
            .map(|entry| match entry {
                RecordEntry::Field(field) => field.span,
                RecordEntry::Spread(spread) => spread.span,
            })
            .unwrap_or(tangi_core::lexer::span::Span::new(0, 0, 1, 1)),
        TypeDef::Union(variants) => variants
            .first()
            .map(|variant| variant.span)
            .unwrap_or(tangi_core::lexer::span::Span::new(0, 0, 1, 1)),
        _ => tangi_core::lexer::span::Span::new(0, 0, 1, 1),
    }
}
