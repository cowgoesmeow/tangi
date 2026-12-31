use crate::parser::ast::{Arg, ExprKind, PatchOptions, TypeAttributes, Validator};
use crate::parser::{ParseError, ParseErrorKind};
use crate::syntax::{SyntaxKind, SyntaxNode};

use super::Lowerer;

fn attributes(node: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    node.children()
        .take_while(|child| child.kind() == SyntaxKind::ATTRIBUTE)
}

impl Lowerer<'_> {
    fn invalid_attribute(&mut self, node: &SyntaxNode, message: impl Into<String>) {
        self.errors.push(ParseError {
            message: message.into(),
            span: self.node_span(node),
            kind: ParseErrorKind::General,
        });
    }

    pub(super) fn marker(&mut self, node: &SyntaxNode, expected: &str) -> bool {
        let mut found = false;
        for attr in attributes(node) {
            if self
                .collect_idents_direct(&attr)
                .first()
                .is_none_or(|name| name != expected)
            {
                self.invalid_attribute(&attr, format!("only `#[{expected}]` is supported here"));
            } else {
                self.read_marker(&attr, expected, &mut found);
            }
        }
        found
    }

    fn read_marker(&mut self, attr: &SyntaxNode, name: &str, found: &mut bool) {
        if *found {
            self.invalid_attribute(attr, format!("duplicate `#[{name}]`"));
        } else if self.has_token(attr, SyntaxKind::L_PAREN) {
            self.invalid_attribute(attr, format!("`#[{name}]` takes no arguments"));
        }
        *found = true;
    }

    pub(super) fn type_attributes(
        &mut self,
        node: &SyntaxNode,
        brand: bool,
        record: bool,
    ) -> (TypeAttributes, bool) {
        let mut attrs = TypeAttributes {
            brand,
            ..Default::default()
        };
        let mut opaque = false;
        let mut config = None;
        let mut derive = None;
        for attr in attributes(node) {
            let names = self.collect_idents_direct(&attr);
            let Some(name) = names.first() else { continue };
            match name.as_str() {
                "opaque" => self.read_marker(&attr, name, &mut opaque),
                "sensitive" => self.read_marker(&attr, name, &mut attrs.sensitive),
                "validate" if brand => {
                    if let Some(check) = self.validator(&attr) {
                        attrs.validators.push(check);
                    }
                }
                "derive" if derive.is_none() => {
                    self.derives(&attr, &mut attrs, record);
                    derive = Some(attr);
                }
                "patch" if record && config.is_none() => config = Some(attr),
                "validate" => self.invalid_attribute(&attr, "`#[validate]` requires a brand"),
                "patch" if !record => self.invalid_attribute(&attr, "`#[patch]` requires a struct"),
                "derive" | "patch" => {
                    self.invalid_attribute(&attr, format!("duplicate `{name}` attribute"))
                }
                _ => self.invalid_attribute(&attr, format!("`{name}` is not a type attribute")),
            }
        }
        if let Some(config) = config {
            if let Some(options) = &mut attrs.patch {
                self.patch_options(&config, options);
            } else {
                self.invalid_attribute(&config, "`#[patch]` requires `#[derive(Patch)]`");
            }
        }
        if opaque
            && attrs.patch.is_some()
            && let Some(attr) = derive
        {
            self.invalid_attribute(
                &attr,
                "Patch would expose the private representation of an opaque struct",
            );
        }
        (attrs, opaque)
    }

    fn derives(&mut self, attr: &SyntaxNode, attrs: &mut TypeAttributes, record: bool) {
        if attr.children().next().is_none() {
            self.invalid_attribute(attr, "expected capabilities in `#[derive(...)]`");
        }
        for arg in attr.children() {
            let Some(Arg::Positional(expr)) = self.lower_arg(&arg) else {
                self.invalid_attribute(&arg, "expected a derive name");
                continue;
            };
            let ExprKind::Identifier(name) = expr.kind else {
                self.invalid_attribute(&arg, "expected a derive name");
                continue;
            };
            match name.as_str() {
                "Eq" if !attrs.eq => attrs.eq = true,
                "Patch" if !record => self.invalid_attribute(&arg, "Patch requires a struct"),
                "Patch" if attrs.patch.is_none() => attrs.patch = Some(PatchOptions::default()),
                "Eq" | "Patch" => {
                    self.invalid_attribute(&arg, format!("duplicate derive `{name}`"))
                }
                _ => self.invalid_attribute(&arg, format!("unsupported derive `{name}`")),
            }
        }
    }

    fn validator(&mut self, attr: &SyntaxNode) -> Option<Validator> {
        let mut args = attr.children();
        let Some(Arg::Positional(predicate)) = args.next().and_then(|arg| self.lower_arg(&arg))
        else {
            self.invalid_attribute(
                attr,
                "expected a predicate as the first argument of `#[validate]`",
            );
            return None;
        };
        let mut check = Validator {
            predicate,
            message: None,
            code: None,
            span: self.node_span(attr),
        };
        for arg in args {
            if let Some(Arg::Named { label, value }) = self.lower_arg(&arg)
                && let ExprKind::String(text) = value.kind
            {
                match label.as_str() {
                    "message" if check.message.is_none() => check.message = Some(text),
                    "code" if check.code.is_none() => check.code = Some(text),
                    _ => self.invalid_attribute(
                        &arg,
                        format!("unknown or duplicate validator option `{label}`"),
                    ),
                }
            } else {
                self.invalid_attribute(
                    &arg,
                    "expected `message:` or `code:` followed by a string literal",
                );
            }
        }
        Some(check)
    }

    fn patch_options(&mut self, attr: &SyntaxNode, options: &mut PatchOptions) {
        let mut nested = None;
        if attr.children().next().is_none() {
            self.invalid_attribute(attr, "expected `only:`, `skip:` or `nested:` in `#[patch]`");
        }
        for arg in attr.children() {
            let Some(Arg::Named { label, value }) = self.lower_arg(&arg) else {
                self.invalid_attribute(&arg, "expected a named patch option");
                continue;
            };
            let ExprKind::Array(items) = value.kind else {
                self.invalid_attribute(&arg, "expected a list of field names");
                continue;
            };
            let mut fields = Vec::with_capacity(items.len());
            for item in items {
                if let ExprKind::Identifier(name) = item.kind
                    && !fields.contains(&name)
                {
                    fields.push(name);
                } else {
                    self.invalid_attribute(&arg, "expected distinct field names");
                }
            }
            match label.as_str() {
                "only" if options.only.is_none() => options.only = Some(fields),
                "skip" if options.skip.is_none() => options.skip = Some(fields),
                "nested" if nested.is_none() => nested = Some(fields),
                _ => self.invalid_attribute(
                    &arg,
                    format!("unknown or duplicate patch option `{label}`"),
                ),
            }
        }
        if options.only.is_some() && options.skip.is_some() {
            self.invalid_attribute(attr, "`only` and `skip` are mutually exclusive");
        }
        options.nested = nested.unwrap_or_default();
    }
}
