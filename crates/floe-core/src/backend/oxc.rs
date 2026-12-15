//! Direct typed-AST emission. No generated source is parsed back into nodes.
mod expressions;
mod items;
mod matches;
mod types;

use std::collections::HashMap;

use oxc_allocator::Allocator;
use oxc_ast::{
    AstBuilder,
    ast::{BindingPattern, Expression, PropertyKey},
};
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_isolated_declarations::IsolatedDeclarations;
use oxc_semantic::SemanticBuilder;
use oxc_span::{SourceType, Span};
use oxc_syntax::keyword::is_reserved_keyword;

use super::{Emit, Module};
use crate::codegen::CodegenOutput;
use crate::diagnostic::Diagnostic;
use crate::lexer::span::Span as Origin;
use crate::lowering::Lowering;
use crate::parser::ast::TypedProgram;
use crate::resolve::ResolvedImports;

pub(super) struct Oxc;
type Result<T, E = Box<Diagnostic>> = std::result::Result<T, E>;

impl Emit for Oxc {
    fn emit(&self, module: Module<'_>) -> CodegenOutput {
        build(&module).unwrap_or_else(|error| CodegenOutput {
            code: String::new(),
            dts: String::new(),
            has_jsx: false,
            diagnostics: vec![*error],
        })
    }
}

fn build(module: &Module<'_>) -> Result<CodegenOutput> {
    let arena = Allocator::default();
    let ast = AstBuilder::new(&arena);
    let program = module.program;
    let lowering = Lowering::new(program);
    let mut emitter = Emitter {
        ast,
        program,
        lowering: &lowering,
        imports: module.imports,
    };
    let mut body = ast.vec_with_capacity(program.items.len());
    for item in &program.items {
        emitter.item(item, &mut body)?;
    }
    let target = ast.program(
        Span::new(0, module.source.len() as u32),
        SourceType::ts(),
        module.source,
        ast.vec(),
        None,
        ast.vec(),
        body,
    );
    let error = |message: String| Diagnostic::error(message, program.span).with_code("E059");
    let checked = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&target);
    if let Some(first) = checked.errors.first() {
        return Err(error(format!("Oxc target: {first}")).into());
    }
    let declarations = IsolatedDeclarations::new(&arena, Default::default()).build(&target);
    if let Some(first) = declarations.errors.first() {
        return Err(error(format!("Oxc declaration: {first}"))
            .with_help("add explicit types to exported declarations")
            .into());
    }
    let dts = Codegen::new().build(&declarations.program).code;
    let printed = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: module.path.file_name().map(Into::into),
            ..Default::default()
        })
        .build(&target);
    let mut code = printed.code;
    let map = printed
        .map
        .ok_or_else(|| error("Oxc did not produce a source map".into()))?;
    code.push_str("//# sourceMappingURL=");
    code.push_str(&map.to_data_url());
    code.push('\n');
    Ok(CodegenOutput {
        code,
        dts,
        has_jsx: false,
        diagnostics: vec![],
    })
}

struct Emitter<'a, 'm> {
    ast: AstBuilder<'a>,
    program: &'m TypedProgram,
    imports: &'m HashMap<String, ResolvedImports>,
    lowering: &'m Lowering,
}

// Both Rowan and Oxc use half-open byte ranges, not UTF-16 columns.
fn span(origin: Origin) -> Span {
    Span::new(origin.start as u32, origin.end as u32)
}

fn reserved(name: &str) -> bool {
    is_reserved_keyword(name) || matches!(name, "arguments" | "eval")
}

impl<'a> Emitter<'a, '_> {
    fn text(&self, value: &str) -> &'a str {
        self.ast.allocator.alloc_str(value)
    }

    fn local(&self, name: &str) -> &'a str {
        if reserved(name) {
            self.ast.ident_from_strs_array(["$", name]).as_str()
        } else {
            self.text(name)
        }
    }

    fn ident(&self, at: Span, name: &str) -> Expression<'a> {
        self.ast.expression_identifier(at, self.local(name))
    }

    fn binding(&self, at: Span, name: &str) -> BindingPattern<'a> {
        self.ast
            .binding_pattern_binding_identifier(at, self.local(name))
    }

    fn key(&self, at: Span, field: &str) -> PropertyKey<'a> {
        self.ast
            .property_key_static_identifier(at, self.text(field))
    }

    #[allow(clippy::unused_self)]
    fn unsupported<T>(&self, origin: Origin, feature: &str) -> Result<T> {
        Err(Box::new(
            Diagnostic::error(format!("Oxc backend does not support {feature}"), origin)
                .with_code("E059")
                .with_label("unsupported by the experimental backend")
                .with_help("use --backend legacy for this module"),
        ))
    }
}
