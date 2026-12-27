use std::ops::Range;

use anyhow::{Result, bail, ensure};

// Only rewrite the requested field: reordering unrelated keys can change
// conditional exports and package import resolution.
pub(super) fn replace_field(
    source: &str,
    field: &str,
    value: &serde_json::Value,
) -> Result<String> {
    let root = Parser { source, at: 0 }.value(0)?;
    let fields = root.object("package.json")?;
    let mut result = source.to_owned();
    let text = serde_json::to_string_pretty(value)?.replace('\n', "\n  ");
    if let Some((_, node)) = fields.iter().find(|(key, _)| key == field) {
        result.replace_range(node.span.clone(), &text);
    } else {
        let comma = if fields.is_empty() { "" } else { "," };
        let at = fields
            .last()
            .map_or(root.span.start + 1, |(_, v)| v.span.end);
        result.insert_str(at, &format!("{comma}\n  \"{field}\": {text}\n"));
    }
    Ok(result)
}

/// Patch JSONC by source spans rather than serializing away comments and aliases.
pub(super) fn integrate(source: &str, output_dir: &str) -> Result<String> {
    let generated = format!(
        "./{}/src",
        output_dir.trim_start_matches("./").trim_end_matches('/')
    );
    let required = ["./src", generated.as_str()];
    let roots_json = format!("[\"./src\", {}]", serde_json::to_string(&generated)?);
    let mut parser = Parser { source, at: 0 };
    let root = parser.value(0)?;
    parser.space()?;
    ensure!(
        parser.at == source.len(),
        "unexpected text after tsconfig object"
    );
    let options = root.object("tsconfig")?;
    let mut edits = Vec::new();
    if let Some((_, options)) = options.iter().find(|(key, _)| key == "compilerOptions") {
        let fields = options.object("compilerOptions")?;
        let mut missing = Vec::new();
        for (key, expected) in [
            ("strict", "true"),
            ("jsx", "\"react-jsx\""),
            ("allowArbitraryExtensions", "true"),
        ] {
            if let Some((_, value)) = fields.iter().find(|(name, _)| name == key) {
                let actual: serde_json::Value = serde_json::from_str(&source[value.span.clone()])?;
                let wanted: serde_json::Value = serde_json::from_str(expected)?;
                ensure!(
                    actual == wanted,
                    "incompatible compilerOptions.{key}: expected {expected}"
                );
            } else {
                missing.push(format!("\"{key}\": {expected}"));
            }
        }
        if let Some((_, roots)) = fields.iter().find(|(key, _)| key == "rootDirs") {
            let Kind::Array(entries) = &roots.kind else {
                bail!("incompatible compilerOptions.rootDirs: expected an array of strings");
            };
            let mut paths = Vec::new();
            for entry in entries {
                let path: String =
                    serde_json::from_str(&source[entry.span.clone()]).map_err(|_| {
                        anyhow::anyhow!("incompatible compilerOptions.rootDirs: expected strings")
                    })?;
                paths.push(path);
            }
            let additions: Vec<_> = required
                .into_iter()
                .filter(|required| {
                    !paths.iter().any(|path| {
                        std::path::Path::new(path.trim_start_matches("./"))
                            == std::path::Path::new(required.trim_start_matches("./"))
                    })
                })
                .map(|path| serde_json::to_string(path))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            append(source, roots, entries.last(), &additions, &mut edits)?;
        } else {
            missing.push(format!("\"rootDirs\": {roots_json}"));
        }
        append(
            source,
            options,
            fields.last().map(|(_, value)| value),
            &missing,
            &mut edits,
        )?;
    } else {
        append(
            source,
            &root,
            options.last().map(|(_, value)| value),
            &[format!(
                "\"compilerOptions\": {{\"strict\": true, \"jsx\": \"react-jsx\", \"allowArbitraryExtensions\": true, \"rootDirs\": {roots_json}}}"
            )],
            &mut edits,
        )?;
    }
    edits.sort_by_key(|(at, _)| *at);
    let mut output = source.to_owned();
    for (at, text) in edits.into_iter().rev() {
        output.insert_str(at, &text);
    }
    Ok(output)
}

fn append(
    source: &str,
    container: &Node,
    last: Option<&Node>,
    additions: &[String],
    edits: &mut Vec<(usize, String)>,
) -> Result<()> {
    if additions.is_empty() {
        return Ok(());
    }
    if let Some(last) = last {
        let mut parser = Parser {
            source,
            at: last.span.end,
        };
        parser.space()?;
        if source.as_bytes()[parser.at] != b',' {
            edits.push((last.span.end, ",".into()));
        }
    }
    let close = container.span.end - 1;
    let line = source[..close].rfind('\n').map_or(0, |at| at + 1);
    let indent: String = source[line..close]
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect();
    let child_indent = format!("{indent}  ");
    let separator = if source[line..close].trim().is_empty() && line > 0 {
        "  ".to_owned()
    } else {
        format!("\n{child_indent}")
    };
    edits.push((
        close,
        format!(
            "{separator}{}\n{indent}",
            additions.join(&format!(",\n{child_indent}"))
        ),
    ));
    Ok(())
}

struct Node {
    span: Range<usize>,
    kind: Kind,
}
enum Kind {
    Object(Vec<(String, Node)>),
    Array(Vec<Node>),
    Scalar,
}
impl Node {
    fn object(&self, name: &str) -> Result<&Vec<(String, Node)>> {
        match &self.kind {
            Kind::Object(fields) => Ok(fields),
            _ => bail!("{name} must be a JSON object"),
        }
    }
}

// JSONC is deliberately narrower than JavaScript: expressions, spreads and
// computed properties must never be accepted as configuration data.
struct Parser<'a> {
    source: &'a str,
    at: usize,
}
impl Parser<'_> {
    fn space(&mut self) -> Result<()> {
        loop {
            while self
                .source
                .as_bytes()
                .get(self.at)
                .is_some_and(u8::is_ascii_whitespace)
            {
                self.at += 1;
            }
            if self.source[self.at..].starts_with("//") {
                self.at = self.source[self.at..]
                    .find('\n')
                    .map_or(self.source.len(), |n| self.at + n);
            } else if self.source[self.at..].starts_with("/*") {
                let Some(end) = self.source[self.at + 2..].find("*/") else {
                    bail!("unterminated tsconfig comment");
                };
                self.at += end + 4;
            } else {
                return Ok(());
            }
        }
    }

    fn string(&mut self) -> Result<String> {
        ensure!(
            self.source.as_bytes().get(self.at) == Some(&b'"'),
            "expected quoted JSON property or string"
        );
        let start = self.at;
        self.at += 1;
        while let Some(&byte) = self.source.as_bytes().get(self.at) {
            self.at += 1;
            match byte {
                b'\\' => {
                    ensure!(self.at < self.source.len(), "unterminated JSON string");
                    self.at += 1;
                }
                b'"' => return Ok(serde_json::from_str(&self.source[start..self.at])?),
                _ => {}
            }
        }
        bail!("unterminated JSON string")
    }

    fn value(&mut self, depth: usize) -> Result<Node> {
        ensure!(depth < 128, "tsconfig nesting is too deep");
        self.space()?;
        let start = self.at;
        let byte = *self
            .source
            .as_bytes()
            .get(self.at)
            .ok_or_else(|| anyhow::anyhow!("expected JSON value"))?;
        let kind = match byte {
            b'{' | b'[' => {
                self.at += 1;
                let close = if byte == b'{' { b'}' } else { b']' };
                let mut fields = Vec::new();
                let mut entries = Vec::new();
                loop {
                    self.space()?;
                    if self.source.as_bytes().get(self.at) == Some(&close) {
                        self.at += 1;
                        break;
                    }
                    if byte == b'{' {
                        let key = self.string()?;
                        ensure!(
                            !fields.iter().any(|(name, _)| name == &key),
                            "duplicate tsconfig property: {key}"
                        );
                        self.space()?;
                        ensure!(
                            self.source.as_bytes().get(self.at) == Some(&b':'),
                            "expected ':' in tsconfig"
                        );
                        self.at += 1;
                        fields.push((key, self.value(depth + 1)?));
                    } else {
                        entries.push(self.value(depth + 1)?);
                    }
                    self.space()?;
                    match self.source.as_bytes().get(self.at) {
                        Some(b',') => self.at += 1,
                        Some(end) if *end == close => {
                            self.at += 1;
                            break;
                        }
                        _ => bail!("expected comma or closing delimiter in tsconfig"),
                    }
                }
                if byte == b'{' {
                    Kind::Object(fields)
                } else {
                    Kind::Array(entries)
                }
            }
            b'"' => {
                self.string()?;
                Kind::Scalar
            }
            _ => {
                while self
                    .source
                    .as_bytes()
                    .get(self.at)
                    .is_some_and(|byte| !byte.is_ascii_whitespace() && !b",]}/".contains(byte))
                {
                    self.at += 1;
                }
                let value: serde_json::Value = serde_json::from_str(&self.source[start..self.at])?;
                ensure!(
                    !value.is_array() && !value.is_object(),
                    "expected JSON scalar"
                );
                Kind::Scalar
            }
        };
        Ok(Node {
            span: start..self.at,
            kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(source: &str) -> String {
        let output = integrate(source, ".floe").unwrap();
        assert_eq!(integrate(&output, ".floe").unwrap(), output);
        output
    }

    #[test]
    fn vite_jsonc_preserves_comments_and_entries() {
        let source = r#"{
  "compilerOptions": {
    "target": "ES2023",
    /* Bundler mode */
    "jsx": "react-jsx",
    "allowArbitraryExtensions": true,
    // Linting
    "noUnusedLocals": true,
  },
  "include": ["src"],
}"#;
        let output = check(source);
        assert!(output.contains("/* Bundler mode */"));
        assert!(output.contains("// Linting\n    \"noUnusedLocals\": true,"));
        assert!(output.contains("\"include\": [\"src\"]"));
        assert!(output.contains("\"strict\": true"));
        assert!(output.contains("\"rootDirs\": [\"./src\", \"./.floe/src\"]"));
    }

    #[test]
    fn tanstack_preserves_aliases() {
        let source = r##"{"include":["**/*.ts","**/*.tsx"],"compilerOptions":{
"jsx":"react-jsx","strict":true,"paths":{"#/*":["./src/*"],"@/*":["./src/*"]},
/* Linting */ "noUncheckedSideEffectImports":true
}}"##;
        let output = check(source);
        assert!(output.contains(r##""paths":{"#/*":["./src/*"],"@/*":["./src/*"]}"##));
        assert!(output.contains("\"allowArbitraryExtensions\": true"));
    }

    #[test]
    fn extends_roots_without_replacing_custom_paths() {
        let output =
            check(r#"{"compilerOptions":{"rootDirs":["./src", /* custom */ "./generated",]}}"#);
        assert!(output.contains("/* custom */ \"./generated\","));
        assert_eq!(output.matches("\"./src\"").count(), 1);
        assert_eq!(output.matches("\"./.floe/src\"").count(), 1);
    }

    #[test]
    fn compliant_configuration_is_unchanged() {
        let source = r#"{"compilerOptions":{"strict":true,"jsx":"react-jsx","allowArbitraryExtensions":true,"rootDirs":["./src","./.floe/src"]}}"#;
        assert_eq!(integrate(source, ".floe").unwrap(), source);
    }

    #[test]
    fn missing_options_and_empty_containers() {
        check("{/* keep */}");
        check(r#"{"compilerOptions":{}}"#);
        check(r#"{"compilerOptions":{"rootDirs":[]}}"#);
    }

    #[test]
    fn rejects_conflicts_and_ambiguous_or_non_json_data() {
        for source in [
            r#"{"compilerOptions":{"strict":false}}"#,
            r#"{"compilerOptions":{"jsx":"preserve"}}"#,
            r#"{"compilerOptions":{"allowArbitraryExtensions":false}}"#,
            r#"{"compilerOptions":{"rootDirs":"src"}}"#,
            r#"{"compilerOptions":{"rootDirs":[1]}}"#,
            r#"{"compilerOptions":null}"#,
            r#"{"compilerOptions":{},"compilerOptions":{}}"#,
            r#"{"compilerOptions":{"strict":true,"strict":false}}"#,
            r#"{compilerOptions:{}}"#,
            r#"{"compilerOptions":foo()}"#,
            "{ /* unterminated",
            "{} trailing",
            "[]",
        ] {
            assert!(integrate(source, ".floe").is_err(), "accepted {source}");
        }
    }
}
