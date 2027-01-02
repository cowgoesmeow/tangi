use crate::parser::ast::{TypeExprKind, TypedTypeExpr};
use crate::pretty::{self, Document};
use crate::type_layout;
use crate::type_layout::{ERROR_FIELD, OK_FIELD, VALUE_FIELD};

use super::generator::TypeScriptGenerator;

impl<'a> TypeScriptGenerator<'a> {
    // ── Type Expressions ─────────────────────────────────────────

    pub(super) fn emit_type_expr(&mut self, type_expr: &TypedTypeExpr) -> Document {
        self.emit_type_expr_at(type_expr, 0)
    }

    fn emit_type_expr_at(&mut self, type_expr: &TypedTypeExpr, minimum: u8) -> Document {
        let precedence = type_layout::type_expr_precedence(type_expr);
        let doc = self.emit_type_expr_inner(type_expr);
        if precedence < minimum {
            pretty::concat([pretty::str("("), doc, pretty::str(")")])
        } else {
            doc
        }
    }

    fn emit_named_type_operator(&mut self, name: &str, type_args: &[TypedTypeExpr]) -> Document {
        if matches!(name, "StandardSchema.Input" | "StandardSchema.Output")
            && let [schema] = type_args
        {
            let key = if name == "StandardSchema.Input" {
                "input"
            } else {
                "output"
            };
            return pretty::concat([
                pretty::str("NonNullable<("),
                self.emit_type_expr(schema),
                pretty::str(format!(")[\"~standard\"][\"types\"]>[\"{key}\"]")),
            ]);
        }
        if name == "__Indexed" && type_args.len() == 2 {
            return pretty::concat([
                self.emit_type_expr_at(&type_args[0], 4),
                pretty::str("["),
                self.emit_type_expr(&type_args[1]),
                pretty::str("]"),
            ]);
        }
        if matches!(name, "KeyOf" | "ElementOf" | "ValueOf") && type_args.len() == 1 {
            let target = self.emit_type_expr(&type_args[0]);
            return match name {
                "KeyOf" => pretty::concat([pretty::str("keyof ("), target, pretty::str(")")]),
                "ElementOf" => pretty::concat([pretty::str("("), target, pretty::str(")[number]")]),
                _ => pretty::concat([
                    pretty::str("("),
                    target.clone(),
                    pretty::str(")[keyof ("),
                    target,
                    pretty::str(")]"),
                ]),
            };
        }
        if name == "Override" && type_args.len() == 2 {
            return pretty::concat([
                pretty::str("Omit<"),
                self.emit_type_expr(&type_args[0]),
                pretty::str(", keyof ("),
                self.emit_type_expr(&type_args[1]),
                pretty::str(")> & "),
                self.emit_type_expr_at(&type_args[1], 2),
            ]);
        }

        // React 19 declares no global `JSX`, so the emitted file
        // has to import the namespace it names. Record the use
        // here, and `generate` writes the import. See #1498.
        if name == type_layout::TYPE_JSX_ELEMENT {
            self.wrote_jsx_element = true;
        }

        pretty::concat([pretty::str(name), self.emit_type_args(type_args)])
    }

    fn emit_named_type(&mut self, name: &str, type_args: &[TypedTypeExpr]) -> Document {
        if name == "__OptionalSlot"
            && let Some(value) = type_args.first()
        {
            return pretty::concat([self.emit_type_expr(value), pretty::str("?")]);
        }
        if name == "ParseError" && self.ctx.type_binding(name) == name {
            return pretty::str("{ message: string }");
        }
        if name == "FieldMutation" {
            let value = Self::doc_to_string(&self.emit_type_arg_or_unknown(type_args, 0));
            return pretty::str(format!(
                "{{ tag: 'Assign'; value: {value} }} | {{ tag: 'Clear' }} | {{ tag: 'Unchanged' }}"
            ));
        }
        if matches!(name, "Mutation" | "Changes")
            && let Some(arg) = type_args.first()
            && let TypeExprKind::Named {
                name: owner,
                type_args: params,
                ..
            } = &arg.kind
        {
            return pretty::concat([
                pretty::str(format!("{}.{name}", self.ctx.type_binding(owner))),
                self.emit_type_args(params),
            ]);
        }
        if name == type_layout::TYPE_SECRET && type_args.len() == 1 {
            let value = Self::doc_to_string(&self.emit_type_arg_or_unknown(type_args, 0));
            return pretty::str(format!(
                "{{ reveal(): {value}; toJSON(): string; toString(): string }}"
            ));
        }
        if name == "Change" {
            let value = Self::doc_to_string(&self.emit_type_arg_or_unknown(type_args, 0));
            return pretty::str(format!("{{ before: {value}; after: {value} }}"));
        }
        // `Option`, `Settable` and `Result` match on the name alone,
        // and a missing argument means `unknown`. The checker
        // decides these three the same way, in
        // `Checker::resolve_named_type`, which reads the name and
        // defaults every absent argument to `Type::Unknown`.
        //
        // Matching on the arity as well used to part the two
        // passes: the checker read a bare `Option` as
        // `Option<Unknown>` and codegen emitted the bare name
        // `Option`, which TypeScript does not declare. See #1521.
        if name == type_layout::TYPE_OPTION || name == type_layout::TYPE_SETTABLE {
            return pretty::concat([
                type_args.first().map_or_else(
                    || pretty::str(type_layout::TYPE_UNKNOWN),
                    |arg| self.emit_type_expr_at(arg, 2),
                ),
                pretty::str(if name == type_layout::TYPE_OPTION {
                    " | undefined"
                } else {
                    " | null | undefined"
                }),
            ]);
        }
        if name == type_layout::TYPE_RESULT {
            return pretty::concat([
                pretty::str(format!("{{ {OK_FIELD}: true; {VALUE_FIELD}: ")),
                self.emit_type_arg_or_unknown(type_args, 0),
                pretty::str(format!(" }} | {{ {OK_FIELD}: false; {ERROR_FIELD}: ")),
                self.emit_type_arg_or_unknown(type_args, 1),
                pretty::str(" }"),
            ]);
        }
        // Collection annotations use the checker's unknown defaults too.
        if type_args.is_empty() {
            match name {
                type_layout::TYPE_MAP => return pretty::str("Map<unknown, unknown>"),
                type_layout::TYPE_SET => return pretty::str("Set<unknown>"),
                _ => {}
            }
        }
        if name == type_layout::TYPE_UNIT {
            return pretty::str("void");
        }

        if name == type_layout::TYPE_ONE_OF {
            return if type_args.is_empty() {
                pretty::str("never")
            } else {
                self.emit_type_joined(type_args, " | ")
            };
        }

        if name == type_layout::TYPE_INTERSECT {
            return if type_args.is_empty() {
                pretty::str("unknown")
            } else {
                self.emit_type_joined(type_args, " & ")
            };
        }

        self.emit_named_type_operator(name, type_args)
    }

    fn emit_type_expr_inner(&mut self, type_expr: &TypedTypeExpr) -> Document {
        match &type_expr.kind {
            TypeExprKind::Named {
                name, type_args, ..
            } => self.emit_named_type(name, type_args),
            TypeExprKind::Record(fields) => self.emit_record_type(fields),
            TypeExprKind::Function {
                params,
                return_type,
                type_params,
            } => {
                let mut docs = vec![self.emit_type_params(type_params), pretty::str("(")];
                for (i, param) in params.iter().enumerate() {
                    if i > 0 {
                        docs.push(pretty::str(", "));
                    }
                    let name = param.label.clone().unwrap_or_else(|| format!("_p{i}"));
                    let rest = if param.rest { "..." } else { "" };
                    let optional = if param.optional { "?" } else { "" };
                    docs.push(pretty::str(format!("{rest}{name}{optional}: ")));
                    docs.push(self.emit_type_expr(&param.type_ann));
                }
                docs.push(pretty::str(") => "));
                docs.push(self.emit_type_expr(return_type));
                pretty::concat(docs)
            }
            TypeExprKind::Array(inner) => {
                pretty::concat([self.emit_type_expr_at(inner, 4), pretty::str("[]")])
            }
            TypeExprKind::Tuple(types) => {
                let mut docs = vec![pretty::str("[")];
                for (i, t) in types.iter().enumerate() {
                    if i > 0 {
                        docs.push(pretty::str(", "));
                    }
                    docs.push(self.emit_type_expr(t));
                }
                docs.push(pretty::str("]"));
                pretty::concat(docs)
            }
            TypeExprKind::TypeOf(name) => pretty::str(format!("typeof {name}")),
            TypeExprKind::Intersection(types) => self.emit_type_joined(types, " & "),
            TypeExprKind::StringLiteral(value) => {
                pretty::str(serde_json::Value::from(value.as_str()).to_string())
            }
        }
    }

    /// Emit a type-argument list as `<A, B>`, or nothing when the list is
    /// empty. Both a named type (`Result<T, E>`) and a call site
    /// (`useState<Filter>(All)`) print their arguments this way.
    ///
    /// A call site prints only the arguments the user wrote. Codegen never
    /// prints an argument the checker inferred: Tangi's inference and
    /// TypeScript's are separate, so a printed guess would pin the call to
    /// Tangi's answer and break every call where the two differ. An absent
    /// list leaves the call to TypeScript, which is what it did before.
    ///
    /// A stdlib call carries no list either. Its template rewrites the whole
    /// call, and the checker drops explicit arguments on that path as well,
    /// so the two passes stay on one answer.
    pub(super) fn emit_type_args(&mut self, type_args: &[TypedTypeExpr]) -> Document {
        if type_args.is_empty() {
            return pretty::nil();
        }

        let mut docs = vec![pretty::str("<")];
        for (i, arg) in type_args.iter().enumerate() {
            if i > 0 {
                docs.push(pretty::str(", "));
            }
            docs.push(self.emit_type_expr(arg));
        }
        docs.push(pretty::str(">"));

        pretty::concat(docs)
    }

    /// Emit the type argument at `index`, or `unknown` when the user wrote
    /// no argument there. The checker defaults an absent argument to
    /// `Type::Unknown`, so this keeps the two passes on the same answer.
    fn emit_type_arg_or_unknown(&mut self, type_args: &[TypedTypeExpr], index: usize) -> Document {
        let Some(arg) = type_args.get(index) else {
            return pretty::str(type_layout::TYPE_UNKNOWN);
        };

        self.emit_type_expr(arg)
    }

    fn emit_type_joined(&mut self, types: &[TypedTypeExpr], sep: &str) -> Document {
        let mut docs = Vec::with_capacity(types.len() * 2);
        for (i, ty) in types.iter().enumerate() {
            if i > 0 {
                docs.push(pretty::str(sep.to_string()));
            }
            docs.push(self.emit_type_expr_at(ty, if sep == " & " { 3 } else { 2 }));
        }
        pretty::concat(docs)
    }
}
