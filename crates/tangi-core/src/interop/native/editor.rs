//! Owned editor metadata selected from the current checker, never a parallel resolver.
use std::collections::HashMap;
use std::path::PathBuf;

use tsrs_ast::{Kind, Node, SymbolFlags};
use tsrs_core::P;

use super::{Project, exports::View};
use crate::interop::TsType;

#[derive(Clone, Debug)]
pub struct EditorSymbol {
    pub path: PathBuf,
    pub start: usize,
    pub end: usize,
    pub start_pos: (u32, u32),
    pub end_pos: (u32, u32),
    pub signature: String,
    pub documentation: String,
    pub parameters: Vec<String>,
    pub literal_type: Option<&'static str>,
    pub ts_type: TsType,
}

impl super::TypeReference {
    pub(crate) fn editor_symbol(&self) -> Result<Option<EditorSymbol>, String> {
        let revision = &self.revision;
        let snapshot = super::Snapshot {
            session: &revision.session,
            id: revision.id,
            project: revision.project,
            file: &revision.file,
            source: "",
            revision: Some(std::sync::Arc::clone(revision)),
        };
        let ty = super::ForeignType {
            snapshot: &snapshot,
            id: self.id,
            flags: self.flags,
            tuple: self.tuple,
        };
        // Native containers already have Tangi-owned completion surfaces.
        // Do not register their synthetic generic method symbols a second time.
        if !matches!(self.flags, 1_048_576 | 268_435_456 | 134_217_728)
            || self.tuple
            || snapshot.query("isArrayType", serde_json::json!({"type":self.id}))? == true
        {
            return Ok(None);
        }
        let callable = snapshot
            .query(
                "getSignaturesOfType",
                serde_json::json!({"type":self.id,"kind":0}),
            )?
            .as_array()
            .is_some_and(|signatures| !signatures.is_empty());
        if !callable && ty.project_declaration()?.is_some() {
            return Ok(None);
        }
        let signature =
            snapshot.query("typeToString", serde_json::json!({"type":ty.id,"flags":0}))?;
        let mut properties =
            snapshot.query("getPropertiesOfType", serde_json::json!({"type":ty.id}))?;
        let properties = properties
            .as_array_mut()
            .ok_or("TSRS: missing completion properties")?;
        // Callable augmentation is intentionally absent from getPropertiesOfType.
        // Ask TSRS for its inherited Function members rather than maintaining
        // another call/apply/bind contract in the editor.
        if callable {
            for name in ["call", "apply", "bind"] {
                if properties.iter().any(|property| property["name"] == name) {
                    continue;
                }
                let property = snapshot.query(
                    "getPropertyOfType",
                    serde_json::json!({"type":ty.id,"name":name}),
                )?;
                if !property.is_null() {
                    properties.push(property);
                }
            }
        }
        let mut fields = Vec::new();
        for property in properties {
            let name = property["name"]
                .as_str()
                .ok_or("TSRS: missing completion property name")?;
            let name = if name.starts_with("___") {
                &name[1..]
            } else {
                name
            };
            let value = snapshot
                .symbol_type(&property["reference"])
                .map_err(|error| format!("completion property `{name}`: {error}"))?;
            let display = snapshot.query(
                "typeToString",
                serde_json::json!({"type":value.id,"flags":0}),
            )?;
            fields.push(crate::interop::ObjectField {
                name: name.to_owned(),
                ty: TsType::Named(
                    display
                        .as_str()
                        .ok_or("TSRS: missing completion property type")?
                        .to_owned(),
                ),
                optional: super::number(property, "flags")? & (1 << 24) != 0,
            });
        }
        Ok(Some(EditorSymbol {
            path: revision.file.clone(),
            start: 0,
            end: 0,
            start_pos: (0, 0),
            end_pos: (0, 0),
            signature: signature
                .as_str()
                .ok_or("TSRS: missing completion receiver type")?
                .to_owned(),
            documentation: String::new(),
            parameters: Vec::new(),
            literal_type: None,
            ts_type: TsType::Object(fields),
        }))
    }
}

impl Project {
    /// Enumerate names for completion, but only project declarations referenced
    /// in this buffer. Imported modules must not augment this scope.
    pub(crate) fn editor_globals(
        &self,
        source: &str,
        callable_members: bool,
        symbols: &mut HashMap<String, EditorSymbol>,
    ) -> Result<std::sync::Arc<[String]>, String> {
        let Some(revision) = self.ambient.as_ref().or(self.current.as_ref()) else {
            return Ok(Default::default());
        };
        let data = self
            .session
            .snapshot_data(revision.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(revision.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(revision.file.to_str().ok_or("non-UTF8 virtual path")?)
            .ok_or("TSRS: missing globals module")?;
        let mut checker = program.get_type_checker(&Default::default());
        let mut used: std::collections::HashSet<_> = source
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .collect();
        let meaning =
            SymbolFlags::Value | SymbolFlags::Type | SymbolFlags::Namespace | SymbolFlags::Alias;
        // The global scope belongs to the revision, not the current edit.
        // A probe file also has locals (imports and generated bindings), which
        // must never appear in other documents' runtime completions.
        let names = revision.editor_globals.get_or_init(|| {
            let mut names: Vec<_> = checker
                .get_symbols_in_scope_exported(file.as_node(), meaning)
                .into_iter()
                .filter(|s| {
                    !s.declarations().is_empty()
                        && !s.name().starts_with('"')
                        && s.name() != "exports"
                })
                .filter(|s| {
                    checker
                        .get_global_symbol_exported(s.name(), meaning, None)
                        .is_some()
                })
                .map(|s| s.name().to_owned())
                .collect();
            names.sort_unstable();
            names.dedup();
            names.into()
        });
        if callable_members {
            used.insert("CallableFunction");
        }
        for name in used {
            if name.is_empty() || symbols.contains_key(name) {
                continue;
            }
            let Some(symbol) = checker.get_global_symbol_exported(name, meaning, None) else {
                continue;
            };
            if symbol.declarations().is_empty() {
                continue;
            }
            let target = checker.skip_alias(symbol);
            if checker.is_unknown_symbol(target) || target.flags().intersects(SymbolFlags::Alias) {
                continue;
            }
            let Some(mut info) = target
                .value_declaration()
                .or_else(|| target.declarations().first().copied())
                .and_then(declaration_info)
            else {
                continue;
            };
            let ty = if target.flags().intersects(SymbolFlags::Value) {
                checker.get_type_of_symbol_exported(target)
            } else {
                checker.get_declared_type_of_symbol_exported(target)
            };
            info.ts_type = if name == "CallableFunction" {
                // Native Tangi callables have no foreign expression reference.
                // Keep TSRS's ambient callable contracts available for them too.
                let fields = checker
                    .get_properties_of_type_exported(ty)
                    .into_iter()
                    .filter(|property| matches!(property.name(), "call" | "apply" | "bind"))
                    .filter_map(|property| {
                        let declaration = property
                            .value_declaration()
                            .or_else(|| property.declarations().first().copied())?;
                        let member = declaration_info(declaration)?;
                        Some(crate::interop::ObjectField {
                            name: property.name().to_owned(),
                            ty: TsType::Named(member.signature),
                            optional: false,
                        })
                    })
                    .collect();
                TsType::Object(fields)
            } else {
                View::global(&mut checker).project(ty, 0)
            };
            symbols.insert(name.to_owned(), info);
        }
        Ok(names.clone())
    }

    /// Resolve (exported, local) names only once per module in this revision.
    pub(crate) fn editor_symbols(
        &self,
        mut requests: HashMap<&str, Vec<(&str, &str)>>,
        members: &std::collections::HashSet<&str>,
    ) -> Result<HashMap<String, EditorSymbol>, String> {
        let mut result = HashMap::new();
        let current = self
            .current
            .as_ref()
            .ok_or("TSRS: missing editor revision")?;
        let data = self
            .session
            .snapshot_data(current.id)
            .map_err(|e| e.to_string())?;
        let program = data
            .get_program(tsrs_project::Handle(current.project))
            .map_err(|e| e.to_string())?;
        let file = program
            .get_source_file(current.file.to_str().ok_or("non-UTF8 virtual path")?)
            .ok_or("TSRS: missing virtual module")?;
        let mut checker = program.get_type_checker(&Default::default());
        for &specifier in file.imports() {
            let module_name = specifier.text();
            let Some(bindings) = requests.remove(module_name) else {
                continue;
            };
            let Some(module) = checker.get_symbol_at_location_exported(specifier) else {
                continue;
            };
            if checker.is_unknown_symbol(module) {
                continue;
            }
            for (name, local) in bindings {
                let Some(export) = checker.try_get_member_in_module_exports(name, module) else {
                    continue;
                };
                let symbol = checker.skip_alias(export);
                if checker.is_unknown_symbol(symbol)
                    || symbol.flags().intersects(SymbolFlags::Alias)
                {
                    continue;
                }
                let Some(declaration) = symbol
                    .value_declaration()
                    .or_else(|| symbol.declarations().first().copied())
                else {
                    continue;
                };
                let Some(mut info) = declaration_info(declaration) else {
                    continue;
                };
                let ty = if symbol.flags().intersects(SymbolFlags::Value) {
                    checker.get_type_of_symbol_exported(symbol)
                } else {
                    checker.get_declared_type_of_symbol_exported(symbol)
                };
                info.ts_type = View::global(&mut checker).project(ty, 0);
                result.insert(local.to_owned(), info);
                if members.contains(local)
                    && symbol.flags().intersects(
                        SymbolFlags::Class | SymbolFlags::Interface | SymbolFlags::TypeAlias,
                    )
                {
                    let instance = checker.get_declared_type_of_symbol_exported(symbol);
                    for property in checker.get_properties_of_type_exported(instance) {
                        if let Some(declaration) = property
                            .value_declaration()
                            .or_else(|| property.declarations().first().copied())
                            && let Some(info) = declaration_info(declaration)
                        {
                            result.insert(format!("{local}.{}", property.name()), info);
                        }
                    }
                }
            }
        }
        Ok(result)
    }
}

fn offset(node: P<Node>, end: bool) -> Option<usize> {
    if end { node.end() } else { node.pos() }
        .source_offset()
        .map(|n| n as usize)
}

// Positions are TSRS UTF-8 byte offsets. Its cached line map avoids a file scan per symbol.
fn position(source: &str, lines: &[u32], byte: usize) -> (u32, u32) {
    let line = lines
        .partition_point(|&start| start as usize <= byte)
        .saturating_sub(1);
    (
        line as u32,
        source[lines[line] as usize..byte].encode_utf16().count() as u32,
    )
}

fn declaration_info(declaration: P<Node>) -> Option<EditorSymbol> {
    let file = tsrs_ast::get_source_file_of_node(declaration)?;
    let source = file.text();
    let name = tsrs_ast::get_name_of_declaration(declaration)?;
    if name.kind() != Kind::Identifier {
        return None;
    }
    let end = offset(name, true)?;
    let start = end.checked_sub(name.text().len())?;
    let mut header_start = offset(declaration, false)?;
    let mut header_end = offset(declaration, true)?;
    let mut documentation = String::new();
    let mut documented = declaration;
    // Variable JSDoc belongs to the enclosing variable statement, not its binding.
    if declaration.kind() == Kind::VariableDeclaration {
        documented = declaration.parent()?.parent()?;
    }
    for &doc in documented.jsdoc(Some(file.get())) {
        let text = source.get(offset(doc, false)?..offset(doc, true)?)?;
        let body = text.trim().strip_prefix("/**")?.strip_suffix("*/")?;
        if !documentation.is_empty() {
            documentation.push('\n');
        }
        documentation.push_str(
            body.lines()
                .map(|line| line.trim().trim_start_matches('*').trim_start())
                .collect::<Vec<_>>()
                .join("\n")
                .trim(),
        );
        header_start = header_start.max(offset(doc, true)?);
    }
    let mut function = declaration;
    let mut literal_type = None;
    if declaration.kind() == Kind::VariableDeclaration
        && let Some(initializer) = declaration.initializer()
    {
        if matches!(
            initializer.kind(),
            Kind::ArrowFunction | Kind::FunctionExpression
        ) {
            function = initializer;
        } else if declaration.type_node().is_none() {
            literal_type = match initializer.kind() {
                Kind::NumericLiteral => Some("number"),
                Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral => Some("string"),
                Kind::TrueKeyword | Kind::FalseKeyword => Some("boolean"),
                _ => None,
            };
        }
    }
    let mut parameters = Vec::new();
    if tsrs_ast::is_function_like(function) {
        for &parameter in function.parameters() {
            parameters.push(
                source
                    .get(offset(parameter, false)?..offset(parameter, true)?)?
                    .trim()
                    .to_owned(),
            );
        }
        if let Some(body) = function.body() {
            header_end = offset(body, false)?;
        }
    } else if let Some(body) = declaration.body() {
        header_end = offset(body, false)?;
    }
    Some(EditorSymbol {
        path: PathBuf::from(file.file_name()),
        start,
        end,
        start_pos: position(source, file.ecma_line_map(), start),
        end_pos: position(source, file.ecma_line_map(), end),
        signature: source
            .get(header_start..header_end)?
            .trim()
            .trim_end_matches(';')
            .trim_end()
            .to_owned(),
        documentation,
        parameters,
        literal_type,
        ts_type: TsType::Unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requested_exports_follow_aliases_without_local_shadowing() {
        let dir = tempfile::tempdir().unwrap();
        let source = "/** Choose a value.\n * @param value Input.\n */\nexport default function original<T>(value: T): T { return value; }\nexport const count = 42;\n";
        std::fs::write(dir.path().join("implementation.ts"), source).unwrap();
        std::fs::write(
            dir.path().join("barrel.ts"),
            "export { default as identity, count as total } from './implementation';",
        )
        .unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        project.snapshot(&file, "import { identity as local, total } from './barrel'; const identity = false; export { local };").unwrap();
        let selected = project
            .editor_symbols(
                HashMap::from([(
                    "./barrel",
                    vec![
                        ("identity", "local"),
                        ("total", "total"),
                        ("local", "bad"),
                        ("missing", "missing"),
                    ],
                )]),
                &std::collections::HashSet::new(),
            )
            .unwrap();
        assert_eq!(selected.len(), 2);
        let identity = &selected["local"];
        assert_eq!(&source[identity.start..identity.end], "original");
        assert_eq!(identity.start_pos, (3, 24));
        assert_eq!(identity.end_pos, (3, 32));
        assert!(identity.signature.contains("original<T>(value: T): T"));
        assert!(!identity.signature.contains("return"));
        assert_eq!(identity.parameters, ["value: T"]);
        assert_eq!(
            identity.documentation,
            "Choose a value.\n@param value Input."
        );
        assert_eq!(selected["total"].literal_type, Some("number"));
        assert_eq!(selected["total"].signature, "count = 42");
    }

    #[test]
    fn exact_identifiers_and_utf16_positions_come_from_declarations() {
        let dir = tempfile::tempdir().unwrap();
        let source = "// identity in a comment 😀\nexport function identityExtra() {}\n/** Generic declaration. */\nexport declare function\n  identity<T>(value: T): T;\n";
        std::fs::write(dir.path().join("foreign.d.ts"), source).unwrap();
        let mut project = Project::open(dir.path()).unwrap();
        let file = dir.path().join("query.ts");
        project
            .snapshot(
                &file,
                "import { identity as identityExtra } from './foreign';",
            )
            .unwrap();
        let symbols = project
            .editor_symbols(
                HashMap::from([("./foreign", vec![("identity", "identityExtra")])]),
                &std::collections::HashSet::new(),
            )
            .unwrap();
        let info = &symbols["identityExtra"];
        assert_eq!(info.start_pos, (4, 2));
        assert_eq!(info.end_pos, (4, 10));
        assert_eq!(&source[info.start..info.end], "identity");
        assert_eq!(info.documentation, "Generic declaration.");
    }
}
