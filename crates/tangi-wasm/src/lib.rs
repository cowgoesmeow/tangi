use serde::Serialize;
use wasm_bindgen::prelude::*;

use tangi_core::checker::Checker;
use tangi_core::codegen::Codegen;
use tangi_core::diagnostic;
use tangi_core::parser::Parser;

/// Expose the same instantiated registry and signature printer as `tangi docs`.
#[wasm_bindgen]
pub fn stdlib_signatures() -> Result<JsValue, JsValue> {
    let registry = tangi_core::stdlib::StdlibRegistry::new();
    let entries: Vec<_> = registry
        .all_functions()
        .iter()
        .map(|f| (f.module, f.name, f.to_string()))
        .collect();
    serde_wasm_bindgen::to_value(&entries).map_err(Into::into)
}

/// A diagnostic message returned to JavaScript.
#[derive(Serialize)]
pub struct JsDiagnostic {
    pub severity: String,
    pub message: String,
    pub line: u32,
    pub column: u32,
    pub code: Option<String>,
}

/// The result of compiling Tangi source code.
#[derive(Serialize)]
pub struct CompileResult {
    pub output: String,
    pub diagnostics: Vec<JsDiagnostic>,
    pub has_jsx: bool,
    pub success: bool,
}

/// Compile Tangi source to TypeScript.
///
/// Returns a JSON-serialized `CompileResult` with the output code
/// and any diagnostics (errors/warnings).
#[wasm_bindgen]
pub fn compile(source: &str) -> JsValue {
    let result = compile_inner(source);
    serde_wasm_bindgen::to_value(&result).unwrap_or(JsValue::NULL)
}

fn compile_inner(source: &str) -> CompileResult {
    let mut all_diagnostics = Vec::new();

    // Parse
    let program = match Parser::new(source).parse_program() {
        Ok(program) => program,
        Err(errors) => {
            let diags = diagnostic::from_parse_errors(&errors);
            for d in &diags {
                all_diagnostics.push(JsDiagnostic {
                    severity: format!("{:?}", d.severity),
                    message: d.message.clone(),
                    line: d.span.line as u32,
                    column: d.span.column as u32,
                    code: d.code.clone(),
                });
            }
            return CompileResult {
                output: String::new(),
                diagnostics: all_diagnostics,
                has_jsx: false,
                success: false,
            };
        }
    };

    // Type check
    let (check_diags, expr_types, invalid_exprs, shadowed_keywords) =
        Checker::new().check_full(&program);
    let has_errors = check_diags
        .iter()
        .any(|d| d.severity == diagnostic::Severity::Error);

    for d in &check_diags {
        all_diagnostics.push(JsDiagnostic {
            severity: format!("{:?}", d.severity),
            message: d.message.clone(),
            line: d.span.line as u32,
            column: d.span.column as u32,
            code: d.code.clone(),
        });
    }

    // Convert to typed AST for codegen (even with type errors, for playground preview).
    let typed_program = tangi_core::checker::lower_to_typed(
        program,
        &expr_types,
        &invalid_exprs,
        &shadowed_keywords,
        &std::collections::HashMap::new(),
    );
    let output = Codegen::new().generate_mapped(
        &typed_program,
        std::path::Path::new("playground.tg"),
        source,
    );
    // Codegen reports the expressions it could not emit, so the
    // playground shows them next to the checker's (#1493).
    for d in &output.diagnostics {
        all_diagnostics.push(JsDiagnostic {
            severity: format!("{:?}", d.severity),
            message: d.message.clone(),
            line: d.span.line as u32,
            column: d.span.column as u32,
            code: d.code.clone(),
        });
    }

    CompileResult {
        output: output.code,
        diagnostics: all_diagnostics,
        has_jsx: output.has_jsx,
        success: !has_errors
            && !output
                .diagnostics
                .iter()
                .any(|d| d.severity == diagnostic::Severity::Error),
    }
}

/// Check Tangi source without generating output.
/// Returns diagnostics only.
#[wasm_bindgen]
pub fn check(source: &str) -> JsValue {
    let mut all_diagnostics = Vec::new();

    match Parser::new(source).parse_program() {
        Ok(program) => {
            let check_diags = Checker::new().check(&program);
            for d in &check_diags {
                all_diagnostics.push(JsDiagnostic {
                    severity: format!("{:?}", d.severity),
                    message: d.message.clone(),
                    line: d.span.line as u32,
                    column: d.span.column as u32,
                    code: d.code.clone(),
                });
            }
        }
        Err(errors) => {
            let diags = diagnostic::from_parse_errors(&errors);
            for d in &diags {
                all_diagnostics.push(JsDiagnostic {
                    severity: format!("{:?}", d.severity),
                    message: d.message.clone(),
                    line: d.span.line as u32,
                    column: d.span.column as u32,
                    code: d.code.clone(),
                });
            }
        }
    }

    serde_wasm_bindgen::to_value(&all_diagnostics).unwrap_or(JsValue::NULL)
}

/// Format only the supplied document. Invalid syntax must never replace a buffer.
#[wasm_bindgen]
pub fn format_document(source: &str) -> Option<String> {
    tangi_core::formatter::format(source)
}

/// Get the compiler version.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(test)]
mod tests {
    use super::compile_inner;

    #[test]
    fn playground_prints_mapped_tsx_and_rejects_malformed_input() {
        let output = compile_inner("export fn Greeting(): JSX.Element { <div>Hello</div> }");
        assert!(
            output.success && output.has_jsx,
            "{:?}",
            output
                .diagnostics
                .iter()
                .map(|d| &d.message)
                .collect::<Vec<_>>()
        );
        assert!(output.output.contains("<div>Hello</div>"));
        assert!(output.output.contains("sourceMappingURL="));
        assert!(!output.output.contains("@ts-nocheck"));
        let broken = compile_inner("export fn broken( = {");
        assert!(!broken.success && broken.output.is_empty());
        assert!(broken.diagnostics.iter().any(|d| d.line == 1));
    }
}
