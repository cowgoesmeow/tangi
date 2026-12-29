use anyhow::{Result, bail, ensure};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrayExpressionElement, BindingIdentifier, BindingPattern,
    CallExpression, ExportDefaultDeclarationKind, Expression, IdentifierReference,
    ImportDeclarationSpecifier, ImportOrExportKind, ModuleExportName, ObjectPropertyKind, Program,
    PropertyKey, PropertyKind, Statement, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;
use std::collections::HashMap;

#[derive(Default)]
struct Names {
    bindings: HashMap<String, usize>,
    references: HashMap<String, usize>,
    calls: HashMap<String, usize>,
}

impl<'a> Visit<'a> for Names {
    fn visit_binding_identifier(&mut self, node: &BindingIdentifier<'a>) {
        *self.bindings.entry(node.name.to_string()).or_default() += 1;
    }

    fn visit_identifier_reference(&mut self, node: &IdentifierReference<'a>) {
        *self.references.entry(node.name.to_string()).or_default() += 1;
    }

    fn visit_call_expression(&mut self, node: &CallExpression<'a>) {
        if let Expression::Identifier(name) = &node.callee {
            *self.calls.entry(name.name.to_string()).or_default() += 1;
        }
        walk::walk_call_expression(self, node);
    }
}

fn imported_name<'a>(name: &'a ModuleExportName<'_>) -> &'a str {
    match name {
        ModuleExportName::IdentifierName(name) => name.name.as_str(),
        ModuleExportName::IdentifierReference(name) => name.name.as_str(),
        ModuleExportName::StringLiteral(name) => name.value.as_str(),
    }
}

fn callee_name<'a>(call: &'a CallExpression<'_>) -> Option<&'a str> {
    match &call.callee {
        Expression::Identifier(name) if !call.optional => Some(name.name.as_str()),
        _ => None,
    }
}

/// Plan byte insertions only: the existing configuration is never printed or reformatted.
pub(super) fn integrate(source: &str, tanstack: bool) -> Result<String> {
    install(source, "vite", "./tangi/vite.ts", Some(tanstack))
}

pub(super) fn install(
    source: &str,
    tool: &str,
    plugin: &str,
    starter: Option<bool>,
) -> Result<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
    ensure!(
        parsed.errors.is_empty(),
        "cannot integrate an invalid {tool} configuration"
    );
    let program = &parsed.program;
    let mut names = Names::default();
    names.visit_program(program);
    let Imports {
        define,
        react,
        react_refresh,
        start,
        tangi_import,
    } = imports(program, &names, tool, plugin)?;
    if let Some(tanstack) = starter {
        ensure!(react.is_some(), "expected an official Vite React plugin");
        ensure!(
            start.is_some() == tanstack,
            "template does not match TanStack Start plugin configuration"
        );
    }
    let (position, plugins) = plugin_array(program, &names, define)?;
    ensure!(
        plugins.is_some() || starter.is_none(),
        "expected a static plugins array"
    );
    let tangi_calls = validate_plugins(plugins, &names, react, start, tangi_import)?;

    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut result = source.to_owned();
    if react_refresh && let (Some(array), Some(name)) = (plugins, react) {
        enable_refresh(&mut result, array, name);
    }
    if tangi_calls == 0 {
        if let Some(array) = plugins {
            result.insert_str(array.span.start as usize + 1, "tangi(), ");
        } else {
            result.insert_str(position, "plugins: [tangi()], ");
        }
    }
    if !tangi_import {
        // Insert before the first statement, leaving a hashbang and leading comments intact.
        let position = program.body.first().map_or(source.len(), |statement| {
            use oxc_span::GetSpan;
            statement.span().start as usize
        });
        result.insert_str(position, &format!("import tangi from '{plugin}'{newline}"));
    }
    Ok(result)
}

// Let the React plugin own registration and hook signatures. Never override a
// custom filter, dynamic options, or the SWC plugin's different configuration.
fn enable_refresh(result: &mut String, plugins: &ArrayExpression<'_>, name: &str) {
    const FILTER: &str = r"include: /\.(?:[jt]sx?|tg)$/";
    for element in &plugins.elements {
        let ArrayExpressionElement::CallExpression(call) = element else {
            continue;
        };
        if callee_name(call) != Some(name) {
            continue;
        }
        match call.arguments.as_slice() {
            [] => result.insert_str(call.span.end as usize - 1, &format!("{{ {FILTER} }}")),
            [Argument::ObjectExpression(options)] => {
                for item in &options.properties {
                    let ObjectPropertyKind::ObjectProperty(prop) = item else {
                        return;
                    };
                    if prop.computed
                        || matches!(
                            prop.key.static_name().as_deref(),
                            Some("include" | "refreshInclude")
                        )
                    {
                        return;
                    }
                }
                result.insert_str(options.span.start as usize + 1, &format!(" {FILTER}, "));
            }
            _ => {}
        }
        return;
    }
}

struct Imports<'a> {
    define: &'a str,
    react: Option<&'a str>,
    react_refresh: bool,
    start: Option<&'a str>,
    tangi_import: bool,
}

fn imports<'a>(
    program: &'a Program<'_>,
    names: &Names,
    tool: &str,
    plugin: &str,
) -> Result<Imports<'a>> {
    let mut define = None;
    let mut react_refresh = false;
    let mut react = None;
    let mut start = None;
    let mut tangi_import = false;
    for statement in &program.body {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        let module = import.source.value.as_str();
        ensure!(
            !matches!(
                module,
                "@tangilang/vite-plugin" | "@tangilang/bun-plugin" | "@tangilang/rolldown-plugin"
            ),
            "existing Tangi plugin import"
        );
        let is_tangi = module.starts_with("./tangi/")
            && module.trim_end_matches(".js").trim_end_matches(".ts")
                == plugin.trim_end_matches(".ts");
        if is_tangi {
            ensure!(
                !tangi_import && module == plugin,
                "conflicting or duplicate Tangi import"
            );
            let Some(specifiers) = &import.specifiers else {
                bail!("Tangi requires a default import")
            };
            ensure!(
                specifiers.len() == 1
                    && import.import_kind == ImportOrExportKind::Value
                    && import.with_clause.is_none()
                    && import.phase.is_none(),
                "unsupported Tangi import"
            );
            ensure!(
                matches!(&specifiers[0], ImportDeclarationSpecifier::ImportDefaultSpecifier(spec) if spec.local.name == "tangi"),
                "Tangi must use the default binding tangi"
            );
            tangi_import = true;
        }
        if import.import_kind != ImportOrExportKind::Value {
            continue;
        }
        for specifier in import.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(spec)
                    if spec.import_kind == ImportOrExportKind::Value =>
                {
                    let slot = if module == tool && imported_name(&spec.imported) == "defineConfig"
                    {
                        Some(&mut define)
                    } else if module == "@tanstack/react-start/plugin/vite"
                        && imported_name(&spec.imported) == "tanstackStart"
                    {
                        Some(&mut start)
                    } else {
                        None
                    };
                    if let Some(slot) = slot {
                        ensure!(slot.is_none(), "duplicate framework/config import");
                        *slot = Some(spec.local.name.as_str());
                    }
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(spec)
                    if matches!(module, "@vitejs/plugin-react" | "@vitejs/plugin-react-swc") =>
                {
                    ensure!(react.is_none(), "duplicate React plugin import");
                    react = Some(spec.local.name.as_str());
                    react_refresh = module == "@vitejs/plugin-react";
                }
                _ => {}
            }
        }
    }
    let define =
        define.ok_or_else(|| anyhow::anyhow!("expected defineConfig imported from {tool}"))?;
    for name in [Some(define), react, start].into_iter().flatten() {
        ensure!(
            name != "tangi" && names.bindings.get(name) == Some(&1),
            "conflicting or shadowed plugin/config binding: {name}"
        );
    }
    ensure!(
        names.bindings.get("tangi").copied().unwrap_or(0) == usize::from(tangi_import),
        "conflicting tangi binding"
    );
    Ok(Imports {
        define,
        react,
        react_refresh,
        start,
        tangi_import,
    })
}

fn plugin_array<'a>(
    program: &'a Program<'a>,
    names: &Names,
    define: &str,
) -> Result<(usize, Option<&'a ArrayExpression<'a>>)> {
    let exports: Vec<_> = program
        .body
        .iter()
        .filter_map(|statement| {
            if let Statement::ExportDefaultDeclaration(export) = statement {
                Some(export)
            } else {
                None
            }
        })
        .collect();
    ensure!(
        exports.len() == 1,
        "expected one default configuration export"
    );
    let call = match &exports[0].declaration {
        ExportDefaultDeclarationKind::CallExpression(call) => call.as_ref(),
        ExportDefaultDeclarationKind::Identifier(exported) => {
            let mut found = None;
            for statement in &program.body {
                let Statement::VariableDeclaration(declaration) = statement else {
                    continue;
                };
                for declarator in &declaration.declarations {
                    if matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == exported.name)
                    {
                        ensure!(
                            declaration.kind == VariableDeclarationKind::Const
                                && found.is_none()
                                && names.bindings.get(exported.name.as_str()) == Some(&1),
                            "configuration must be a unique const binding"
                        );
                        let Some(Expression::CallExpression(call)) = &declarator.init else {
                            bail!("configuration must directly call defineConfig")
                        };
                        found = Some(call.as_ref());
                    }
                }
            }
            found.ok_or_else(|| anyhow::anyhow!("unsupported configuration export"))?
        }
        _ => bail!("configuration must export a static defineConfig call"),
    };
    ensure!(
        callee_name(call) == Some(define)
            && names.calls.get(define) == Some(&1)
            && call.arguments.len() == 1,
        "expected one static defineConfig call"
    );
    let Argument::ObjectExpression(config) = &call.arguments[0] else {
        bail!("dynamic configurations are unsupported")
    };
    let mut plugins = None;
    for property in &config.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            bail!("spread configurations are unsupported")
        };
        ensure!(
            !property.computed,
            "computed configuration keys are unsupported"
        );
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.as_str(),
            PropertyKey::StringLiteral(key) => key.value.as_str(),
            _ => continue,
        };
        if key == "plugins" {
            ensure!(
                plugins.is_none() && property.kind == PropertyKind::Init && !property.method,
                "duplicate or unsupported plugins property"
            );
            let Expression::ArrayExpression(array) = &property.value else {
                bail!("plugins must be a static array")
            };
            plugins = Some(array.as_ref());
        }
    }
    Ok((config.span.start as usize + 1, plugins))
}

fn validate_plugins(
    plugins: Option<&ArrayExpression<'_>>,
    names: &Names,
    react: Option<&str>,
    start: Option<&str>,
    tangi_import: bool,
) -> Result<usize> {
    let mut plugin_names = HashMap::<&str, usize>::new();
    for element in plugins.into_iter().flat_map(|array| &array.elements) {
        let ArrayExpressionElement::CallExpression(call) = element else {
            bail!("dynamic plugin array entries are unsupported")
        };
        let name = callee_name(call).ok_or_else(|| anyhow::anyhow!("unsupported plugin call"))?;
        *plugin_names.entry(name).or_default() += 1;
        if name == "tangi" {
            ensure!(
                call.arguments.is_empty() && call.type_arguments.is_none(),
                "expected tangi() without arguments"
            );
        }
    }
    if let Some(react) = react {
        ensure!(
            plugin_names.get(react) == Some(&1),
            "expected exactly one React plugin in plugins"
        );
    }
    if let Some(start) = start {
        ensure!(
            plugin_names.get(start) == Some(&1),
            "expected exactly one TanStack Start plugin in plugins"
        );
    }
    let tangi_calls = plugin_names.get("tangi").copied().unwrap_or(0);
    ensure!(
        tangi_calls <= 1 && tangi_calls == names.calls.get("tangi").copied().unwrap_or(0),
        "duplicate or misplaced tangi() call"
    );
    ensure!(
        tangi_calls == 0 || tangi_import,
        "tangi() has no matching import"
    );
    ensure!(
        names.references.get("tangi").copied().unwrap_or(0) == tangi_calls,
        "unexpected reference to tangi outside the plugin array"
    );
    Ok(tangi_calls)
}

#[cfg(test)]
mod tests {
    use super::integrate;

    const VITE: &str = "import react from '@vitejs/plugin-react'\nimport { defineConfig } from 'vite'\n\n// https://vite.dev/config/\nexport default defineConfig({\n  plugins: [react()],\n})\n";
    const START: &str = "import { defineConfig } from 'vite'\n\nimport { tanstackStart } from '@tanstack/react-start/plugin/vite'\n\nimport viteReact from '@vitejs/plugin-react'\n\nconst config = defineConfig({\n  resolve: { tsconfigPaths: true },\n  plugins: [tanstackStart(), viteReact()],\n})\n\nexport default config\n";

    #[test]
    fn official_templates_and_repeat() {
        for (source, tanstack) in [(VITE, false), (START, true)] {
            let result = integrate(source, tanstack).unwrap();
            assert_eq!(
                result,
                format!(
                    "import tangi from './tangi/vite.ts'\n{}",
                    source
                        .replacen("plugins: [", "plugins: [tangi(), ", 1)
                        .replace("eact()", r"eact({ include: /\.(?:[jt]sx?|tg)$/ })")
                )
            );
            assert_eq!(integrate(&result, tanstack).unwrap(), result);
        }
    }

    #[test]
    fn preserves_comments_aliases_and_crlf() {
        let source = "// license\r\nimport r from '@vitejs/plugin-react-swc';\r\nimport {defineConfig as config} from 'vite';\r\nexport default config({server: {port: 42}, 'plugins': [/* keep */ r(), // tail\r\n],});\r\n";
        let result = integrate(source, false).unwrap();
        assert_eq!(
            result,
            source
                .replacen(
                    "import r",
                    "import tangi from './tangi/vite.ts'\r\nimport r",
                    1
                )
                .replacen("[/* keep */", "[tangi(), /* keep */", 1)
        );
        assert_eq!(integrate(&result, false).unwrap(), result);
    }

    #[test]
    fn enables_refresh_in_existing_apps_without_overwriting_user_filters() {
        let installed = format!(
            "import tangi from './tangi/vite.ts'\n{}",
            VITE.replace("[react()]", "[tangi(), react({ jsxRuntime: 'automatic' })]")
        );
        let upgraded = integrate(&installed, false).unwrap();
        assert!(upgraded.contains(r"include: /\.(?:[jt]sx?|tg)$/"));
        assert!(upgraded.contains("jsxRuntime: 'automatic'"));
        assert_eq!(integrate(&upgraded, false).unwrap(), upgraded);
        for options in [
            "{ include: /custom/ }",
            "{ 'refreshInclude': /custom/ }",
            "{ ...options }",
            "options",
        ] {
            let custom = installed.replace("{ jsxRuntime: 'automatic' }", options);
            assert_eq!(integrate(&custom, false).unwrap(), custom);
        }
    }

    #[test]
    fn completes_existing_import_without_duplication() {
        let source = format!("import tangi from './tangi/vite.ts'\n{VITE}");
        assert_eq!(
            integrate(&source, false).unwrap(),
            source.replacen(
                "[react()]",
                r"[tangi(), react({ include: /\.(?:[jt]sx?|tg)$/ })]",
                1
            )
        );
    }

    #[test]
    fn rejects_conflicts_and_dynamic_layouts() {
        for source in [
            format!("const tangi = 1;\n{VITE}"),
            format!("import tangi from 'other';\n{VITE}"),
            format!("import other from './tangi/vite.ts';\n{VITE}"),
            format!("import tangi from './tangi/vite';\n{VITE}"),
            format!(
                "import tangi from './tangi/vite.ts'; import tangi from './tangi/vite.ts';\n{VITE}"
            ),
            VITE.replace("[react()]", "[tangi(), react()]"),
            VITE.replace("[react()]", "[...extra, react()]"),
            VITE.replace("[react()]", "condition ? [react()] : []"),
            VITE.replace("[react()]", "[condition && react()]"),
            VITE.replace("defineConfig({", "defineConfig(() => ({")
                .replace("})\n", "}))\n"),
            VITE.replace("plugins: [react()]", "...other, plugins: [react()]"),
            VITE.replace(
                "plugins: [react()]",
                "plugins: [react()], plugins: [react()]",
            ),
            VITE.replace("plugins: [react()]", "[key]: 1, plugins: [react()]"),
            format!("function shadow(react) {{}}\n{VITE}"),
            format!(
                "import tangi from './tangi/vite.ts';\n{}",
                VITE.replace("[react()]", "[tangi(), tangi(), react()]")
            ),
        ] {
            assert!(integrate(&source, false).is_err(), "accepted: {source}");
        }
    }

    #[test]
    fn validates_actual_framework_plugins() {
        assert!(integrate(VITE, true).is_err());
        assert!(
            integrate(
                &START.replace("[tanstackStart(), viteReact()]", "[viteReact()]"),
                true
            )
            .is_err()
        );
        assert!(
            integrate(
                &START.replace(
                    "@tanstack/react-start/plugin/vite",
                    "@tanstack/react-router/plugin/vite"
                ),
                true
            )
            .is_err()
        );
        assert!(integrate(&VITE.replace("[react()]", "[other()]"), false).is_err());
    }
}
