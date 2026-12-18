'use strict';
// Embedded in the binary; resolve the compiler from the consumer, not Floe.
const { createRequire } = require('node:module');
const path = require('node:path');
const file = path.resolve(process.argv[1]);
let ts;
try { ts = createRequire(file)('typescript'); }
catch { throw Error('Migration requires Node.js and consumer-installed typescript (install typescript in this package).'); }
function compilerOptions() {
  const configPath = ts.findConfigFile(path.dirname(file), ts.sys.fileExists);
  let options = {};
  const report = diagnostics => {
    if (diagnostics.length) throw Error(ts.formatDiagnosticsWithColorAndContext(diagnostics, {
      getCurrentDirectory: ts.sys.getCurrentDirectory,
      getCanonicalFileName: name => name,
      getNewLine: () => '\n',
    }));
  };
  if (configPath) {
    const config = ts.readConfigFile(configPath, ts.sys.readFile);
    report(config.error ? [config.error] : []);
    const parsed = ts.parseJsonConfigFileContent(config.config, ts.sys, path.dirname(configPath));
    // Migration supplies explicit roots, independently of the project's include globs.
    report(parsed.errors.filter(diagnostic => diagnostic.code !== 18003));
    options = parsed.options;
  }
  return options;
}
const options = compilerOptions();
if (process.argv[2] === '--dependencies') {
  const siblings = new Set();
  const aliases = new Set();
  const program = ts.createProgram([file], options, ts.createCompilerHost(options, true));
  const source = program.getSourceFile(file);
  const dependencies = new Set();
  const add = literal => {
    if (!literal || !ts.isStringLiteralLike(literal)) return;
    const mode = ts.getModeForUsageLocation(source, literal, options);
    const resolved = ts.resolveModuleName(literal.text, file, options, ts.sys, undefined, undefined, mode).resolvedModule;
    if (resolved) dependencies.add(resolved.resolvedFileName);
    if (literal.text.startsWith('.')) {
      for (const candidate of siblingCandidates(literal.text)) siblings.add(candidate);
    } else {
      aliases.add(literal.text);
    }
  };
  const visit = n => {
    if (ts.isImportDeclaration(n) || ts.isExportDeclaration(n)) add(n.moduleSpecifier);
    if (ts.isImportEqualsDeclaration(n) && ts.isExternalModuleReference(n.moduleReference)) add(n.moduleReference.expression);
    if (ts.isImportTypeNode(n) && ts.isLiteralTypeNode(n.argument)) add(n.argument.literal);
    if (ts.isCallExpression(n) && n.arguments.length &&
        (n.expression.kind === ts.SyntaxKind.ImportKeyword || n.expression.getText(source) === 'require')) add(n.arguments[0]);
    ts.forEachChild(n, visit);
  };
  visit(source);
  require('node:fs').writeFileSync(1, JSON.stringify([[...dependencies], [...siblings], [...aliases]]));
  process.exit(0);
}
function runtimeImports(text, verbatimModuleSyntax = options.verbatimModuleSyntax) {
  const output = ts.transpileModule(text, { compilerOptions: { ...options, verbatimModuleSyntax, noEmit: false, module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.Latest } }).outputText;
  const emitted = ts.createSourceFile(file, output, ts.ScriptTarget.Latest, true);
  return emitted.statements.filter(ts.isImportDeclaration).map(n => ({
    module: n.moduleSpecifier.text,
    bindings: n.importClause?.namedBindings?.elements?.map(p => [p.propertyName?.text || p.name.text, p.name.text]) || [],
  }));
}
if (process.argv[2] === '--validate-imports') {
  const original = runtimeImports(ts.sys.readFile(file));
  const candidate = runtimeImports(require('node:fs').readFileSync(0, 'utf8'));
  if (JSON.stringify(original) !== JSON.stringify(candidate)) {
    console.error(`${file}: import runtime semantics would change (module evaluation or value/type bindings); use a reviewed adapter`);
    process.exit(1);
  }
  process.exit(0);
}
const program = ts.createProgram([file], { ...options, strict: true, noEmit: true, target: ts.ScriptTarget.Latest });
const checker = program.getTypeChecker();
const source = program.getSourceFile(file);
const verbatimImportsDiffer = options.verbatimModuleSyntax &&
  JSON.stringify(runtimeImports(source.text)) !== JSON.stringify(runtimeImports(source.text, false));
const nullableParameters = new Map();
const narrowed = new Set();
const builtinNames = new Set(['Array', 'String', 'Number', 'Boolean', 'Option', 'Result', 'Promise', 'Console', 'JSON', 'Math', 'Settable', 'Some', 'None', 'Ok', 'Err', 'Value', 'Clear', 'Unchanged']);
function fail(n, message) {
  const a = source.getLineAndCharacterOfPosition(n.getStart(source));
  const b = source.getLineAndCharacterOfPosition(n.end);
  throw Error(`${file}:${a.line + 1}:${a.character + 1}-${b.line + 1}:${b.character + 1}: ${message}`);
}
function id(n) {
  if (!n || !ts.isIdentifier(n) || ['undefined','None','Some','Ok','Err','await','match','typealias','use'].includes(n.text)) fail(n || source, 'Unsupported or reserved identifier');
  if (builtinNames.has(n.text) && checker.getSymbolAtLocation(n)?.declarations?.some(d => !d.getSourceFile().isDeclarationFile)) fail(n, 'Binding collides with a Floe builtin');
  return n.text;
}
function modifiers(n, allowed = []) {
  for (const m of n.modifiers || []) if (!allowed.includes(m.kind)) fail(m, 'Unsupported modifier');
  return (n.modifiers || []).some(m => m.kind === ts.SyntaxKind.ExportKeyword) ? 'export ' : '';
}
function string(n) {
  if (!n.text.isWellFormed()) fail(n, 'Unpaired UTF-16 surrogates require manual migration');
  // Use only escapes understood by Floe; dollar stays literal in every string context.
  return '"' + Array.from(n.text, c => {
    if (c === '\\') return '\\\\';
    if (c === '"') return '\\"';
    if (c === '$' || c.charCodeAt(0) < 32) return '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0');
    return c;
  }).join('') + '"';
}
function absenceKinds(n) {
  const type = checker.getTypeFromTypeNode(n);
  const types = type.isUnion() ? type.types : [type];
  const nullish = new Set();
  for (const type of types) {
    if (type.flags & ts.TypeFlags.Null) nullish.add('null');
    if (type.flags & (ts.TypeFlags.Undefined | ts.TypeFlags.Void)) nullish.add('undefined');
  }
  if (nullish.size > 1) fail(n, 'Nullable conversion would erase distinct null/undefined states, including through aliases or parentheses');
  return nullish;
}
function containsAwait(n) {
  return ts.isAwaitExpression(n) || !!ts.forEachChild(n, containsAwait);
}
function typ(n, nullableInput = false) {
  if (!n) fail(source, 'Explicit parameter and return types are required');
  absenceKinds(n);
  switch (n.kind) {
    case ts.SyntaxKind.NumberKeyword: return 'number';
    case ts.SyntaxKind.StringKeyword: return 'string';
    case ts.SyntaxKind.BooleanKeyword: return 'boolean';
    case ts.SyntaxKind.VoidKeyword: return '()';
  }
  if (ts.isParenthesizedTypeNode(n)) return typ(n.type);
  if (ts.isLiteralTypeNode(n) && ts.isStringLiteral(n.literal)) return string(n.literal);
  if (ts.isArrayTypeNode(n)) return `Array<${typ(n.elementType)}>`;
  if (ts.isTypeReferenceNode(n) && ts.isIdentifier(n.typeName)) return id(n.typeName) + (n.typeArguments ? `<${n.typeArguments.map(typ).join(', ')}>` : '');
  if (ts.isTypeLiteralNode(n)) return `{ ${n.members.map(member).join(', ')} }`;
  if (ts.isUnionTypeNode(n)) {
    const nullish = n.types.filter(t => t.kind === ts.SyntaxKind.UndefinedKeyword || (ts.isLiteralTypeNode(t) && t.literal.kind === ts.SyntaxKind.NullKeyword));
    if (nullish.length) {
      // Option erases both states and canonicalizes None to undefined.
      if (nullish.length !== 1 || (nullableInput !== true && nullish[0].kind !== ts.SyntaxKind.UndefinedKeyword)) fail(n, 'Nullable conversion would erase or change null/undefined states; use an explicit reviewed adapter');
      const rest = n.types.filter(t => !nullish.includes(t));
      if (rest.length !== 1) fail(n, 'Unsupported nullable union');
      return `Option<${typ(rest[0])}>`;
    }
    if (n.types.every(t => ts.isLiteralTypeNode(t) && ts.isStringLiteral(t.literal))) return n.types.map(t => typ(t)).join(' | ');
    // Resolve named variants too, but require a unique literal tag on every arm.
    const variants = n.types.map(t => checker.getTypeFromTypeNode(t));
    const tags = variants.map(t => checker.getPropertiesOfType(t).filter(p => {
      const value = checker.getTypeOfSymbolAtLocation(p, n);
      return !(p.flags & ts.SymbolFlags.Optional) && !!(value.flags & ts.TypeFlags.StringLiteral);
    }).map(p => p.name));
    const discriminant = tags[0].find(k => tags.every(t => t.includes(k)) &&
      new Set(variants.map(t => checker.getTypeOfSymbolAtLocation(t.getProperty(k), n).value)).size === variants.length);
    if (!discriminant) fail(n, 'Union requires a common unique string-literal discriminant');
    return `OneOf<${n.types.map(t => typ(t)).join(', ')}>`;
  }
  fail(n, 'Unsupported TypeScript type; conversion refused');
}
function member(n) {
  if (!ts.isPropertySignature(n) || n.questionToken || n.initializer) fail(n, 'Only required data properties are supported');
  modifiers(n);
  return `${id(n.name)}: ${typ(n.type)}`;
}
function expr(n) {
  if (ts.isIdentifier(n)) {
    const symbol = checker.getSymbolAtLocation(n);
    if (nullableParameters.has(symbol) && !narrowed.has(symbol)) fail(n, 'Nullable inputs may only be read inside a supported null-check branch');
    if (n.text === 'undefined') {
      const symbol = checker.getSymbolAtLocation(n);
      if (symbol?.declarations?.some(d => !d.getSourceFile().isDeclarationFile)) fail(n, 'Shadowed undefined requires manual migration');
      return 'None';
    }
    if (symbol?.declarations?.some(d => d.getSourceFile().isDeclarationFile)) fail(n, 'Global runtime APIs require a reviewed interop adapter');
    return id(n);
  }
  if (ts.isStringLiteral(n)) return string(n);
  if (ts.isNumericLiteral(n)) return String(Number(n.text));
  if (n.kind === ts.SyntaxKind.TrueKeyword) return 'true';
  if (n.kind === ts.SyntaxKind.FalseKeyword) return 'false';
  if (n.kind === ts.SyntaxKind.NullKeyword) fail(n, 'null cannot be preserved by canonical None; use an explicit adapter');
  if (ts.isParenthesizedExpression(n)) return `(${expr(n.expression)})`;
  if (ts.isArrayLiteralExpression(n)) return `[${n.elements.map(expr).join(', ')}]`;
  if (ts.isObjectLiteralExpression(n)) return `{ ${n.properties.map(p => {
    if (ts.isPropertyAssignment(p)) return `${id(p.name)}: ${expr(p.initializer)}`;
    if (ts.isShorthandPropertyAssignment(p) && !p.objectAssignmentInitializer) {
      if (p.name.text === '__proto__') fail(p, 'Shorthand __proto__ would change an own data property into a prototype setter');
      return id(p.name);
    }
    fail(p, 'Only data object properties are supported');
  }).join(', ')} }`;
  if (ts.isPropertyAccessExpression(n) && !n.questionDotToken) return `${expr(n.expression)}.${id(n.name)}`;
  if (ts.isCallExpression(n) && !n.questionDotToken) return `${expr(n.expression)}${n.typeArguments ? `<${n.typeArguments.map(t => typ(t)).join(', ')}>` : ''}(${n.arguments.map(expr).join(', ')})`;
  if (ts.isAwaitExpression(n)) return `(${expr(n.expression)} |> await)`;
  if (ts.isConditionalExpression(n)) return choose(n.condition, () => expr(n.whenTrue), () => expr(n.whenFalse), [n.whenTrue, n.whenFalse]);
  if (ts.isPrefixUnaryExpression(n) && [ts.SyntaxKind.MinusToken, ts.SyntaxKind.PlusToken, ts.SyntaxKind.ExclamationToken].includes(n.operator)) return `${ts.tokenToString(n.operator)}(${expr(n.operand)})`;
  if (ts.isBinaryExpression(n)) {
    const op = n.operatorToken.kind;
    const allowed = [ts.SyntaxKind.PlusToken, ts.SyntaxKind.MinusToken, ts.SyntaxKind.AsteriskToken, ts.SyntaxKind.SlashToken, ts.SyntaxKind.PercentToken, ts.SyntaxKind.LessThanToken, ts.SyntaxKind.LessThanEqualsToken, ts.SyntaxKind.GreaterThanToken, ts.SyntaxKind.GreaterThanEqualsToken, ts.SyntaxKind.AmpersandAmpersandToken, ts.SyntaxKind.BarBarToken];
    // Floe equality is structural; TS equality is identity for objects. Do not silently rewrite it.
    const equality = [ts.SyntaxKind.EqualsEqualsEqualsToken, ts.SyntaxKind.ExclamationEqualsEqualsToken].includes(op);
    if (equality) {
      const primitive = t => (t.flags & (ts.TypeFlags.StringLike | ts.TypeFlags.NumberLike | ts.TypeFlags.BooleanLike)) !== 0;
      if (!primitive(checker.getTypeAtLocation(n.left)) || !primitive(checker.getTypeAtLocation(n.right))) fail(n, 'Equality on nullable or object values requires manual migration');
      return `(${expr(n.left)} ${op === ts.SyntaxKind.EqualsEqualsEqualsToken ? '==' : '!='} ${expr(n.right)})`;
    }
    if (!allowed.includes(op)) fail(n, 'Unsupported operator; conversion refused');
    return `(${expr(n.left)} ${ts.tokenToString(op)} ${expr(n.right)})`;
  }
  fail(n, 'Unsupported expression; conversion refused');
}
function variables(n) {
  const prefix = modifiers(n, [ts.SyntaxKind.ExportKeyword]);
  if (!(n.declarationList.flags & ts.NodeFlags.Const)) fail(n, 'Mutable bindings are not supported');
  return n.declarationList.declarations.map(d => {
    if (!d.initializer || d.exclamationToken) fail(d, 'Constant requires an initializer');
    return `${prefix}let ${id(d.name)}${d.type ? ': ' + typ(d.type) : ''} = ${expr(d.initializer)}`;
  }).join('\n');
}
function branch(n) {
  if (ts.isBlock(n)) return block(n);
  if (ts.isReturnStatement(n) && n.expression) return expr(n.expression);
  if (ts.isIfStatement(n) && n.elseStatement) return conditional(n);
  fail(n, 'Each conditional branch must return a value');
}
function choose(condition, yes, no, branches) {
  if (ts.isBinaryExpression(condition) && [ts.SyntaxKind.EqualsEqualsEqualsToken, ts.SyntaxKind.ExclamationEqualsEqualsToken].includes(condition.operatorToken.kind)) {
    let value = condition.left, absence = condition.right;
    if (!ts.isIdentifier(value)) [value, absence] = [absence, value];
    const symbol = ts.isIdentifier(value) ? checker.getSymbolAtLocation(value) : undefined;
    const kind = nullableParameters.get(symbol);
    const matches = kind === 'null' ? absence.kind === ts.SyntaxKind.NullKeyword : kind === 'undefined' && ts.isIdentifier(absence) && absence.text === 'undefined';
    if (kind && matches) {
      if (branches.some(containsAwait)) fail(condition, 'Nullable matches with awaiting branches require manual migration to preserve suspension timing');
      const equal = condition.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken;
      const absent = (equal ? yes : no)();
      narrowed.add(symbol);
      let present;
      try { present = (equal ? no : yes)(); } finally { narrowed.delete(symbol); }
      return `match ${value.text} { None -> ${absent}, Some(${value.text}) -> ${present} }`;
    }
  }
  return `if ${expr(condition)} { ${yes()} } else { ${no()} }`;
}
function conditional(n) { return choose(n.expression, () => branch(n.thenStatement), () => branch(n.elseStatement), [n.thenStatement, n.elseStatement]); }
function block(n) {
  if (!n.statements.length) fail(n, 'Empty function body is unsupported');
  return n.statements.map((s, i) => {
    if (ts.isVariableStatement(s) && i < n.statements.length - 1) return variables(s);
    if (ts.isExpressionStatement(s) && ts.isAwaitExpression(s.expression) && i < n.statements.length - 1) return expr(s.expression);
    if (i === n.statements.length - 1 && ts.isReturnStatement(s)) return s.expression ? expr(s.expression) : '()';
    if (i === n.statements.length - 1 && ts.isIfStatement(s) && s.elseStatement) return conditional(s);
    fail(s, 'Only local constants followed by a final return or exhaustive conditional are supported');
  }).join('\n');
}
function generics(n) {
  if (!n.typeParameters) return '';
  return `<${n.typeParameters.map(p => {
    if (p.constraint || p.default || p.modifiers?.length) fail(p, 'Generic constraints, defaults and variance require manual migration');
    return id(p.name);
  }).join(', ')}>`;
}
function imports(n) {
  const clause = n.importClause;
  if (n.attributes || !clause || clause.name || !clause.namedBindings || !ts.isNamedImports(clause.namedBindings) || !clause.namedBindings.elements.length) fail(n, 'Only named imports are supported; side-effect, default and namespace imports require manual migration');
  if (!ts.isStringLiteral(n.moduleSpecifier)) fail(n, 'Import requires a literal module name');
  if (verbatimImportsDiffer) fail(n, 'import runtime semantics would change under verbatimModuleSyntax; use a reviewed adapter');
  if (siblingCandidates(n.moduleSpecifier.text).some(ts.sys.fileExists)) fail(n, 'Ambiguous import could select a Floe sibling instead of the original TypeScript module; use an explicit TypeScript extension or separate the source trees');
  return `import { ${clause.namedBindings.elements.map(p => {
    const local = id(p.name);
    if (p.propertyName && !ts.isIdentifier(p.propertyName)) fail(p, 'String-named imports require manual migration');
    return p.propertyName ? `${p.propertyName.text} as ${local}` : local;
  }).join(', ')} } from ${string(n.moduleSpecifier)}`;
}
function siblingCandidates(specifier) {
  if (!specifier.startsWith('.') || ['.ts', '.tsx', '.mjs', '.cjs'].includes(path.extname(specifier))) return [];
  // JS deployment looks for source implementations before copying plain JS.
  const stem = specifier.endsWith('.js') ? specifier.slice(0, -3) : specifier;
  const base = path.resolve(path.dirname(file), stem);
  return [base + '.fl', path.join(base, 'index.fl')];
}
function statement(n) {
  if (ts.isImportDeclaration(n)) return imports(n);
  if (ts.isVariableStatement(n)) return variables(n);
  const prefix = modifiers(n, [ts.SyntaxKind.ExportKeyword, ts.SyntaxKind.AsyncKeyword]);
  if (ts.isTypeAliasDeclaration(n)) {
    return `${prefix}typealias ${id(n.name)}${generics(n)} = ${typ(n.type)}`;
  }
  if (ts.isInterfaceDeclaration(n)) {
    if (n.heritageClauses) fail(n, 'Interface inheritance requires manual migration');
    return `${prefix}typealias ${id(n.name)}${generics(n)} = { ${n.members.map(member).join(', ')} }`;
  }
  if (ts.isFunctionDeclaration(n) && n.body && !n.asteriskToken) {
    const params = n.parameters.map(p => {
      if (p.questionToken || p.dotDotDotToken || p.initializer || p.modifiers) fail(p, 'Optional, rest and default parameters require manual migration');
      if (p.type) {
        const nullish = absenceKinds(p.type);
        if (nullish.size === 1) nullableParameters.set(checker.getSymbolAtLocation(p.name), nullish.values().next().value);
      }
      return `${id(p.name)}: ${typ(p.type, true)}`;
    });
    const async = (n.modifiers || []).some(m => m.kind === ts.SyntaxKind.AsyncKeyword);
    if (async && (!n.type || !ts.isTypeReferenceNode(n.type) || n.type.typeName.getText(source) !== 'Promise' || n.type.typeArguments?.length !== 1)) fail(n, 'Async functions require an explicit Promise<T> return');
    return `${prefix}${async ? 'async ' : ''}let ${id(n.name)}${generics(n)}(${params.join(', ')}) -> ${typ(async ? n.type.typeArguments[0] : n.type)} = {\n${block(n.body)}\n}`;
  }
  fail(n, 'Unsupported declaration; conversion refused');
}
try {
  if (source.parseDiagnostics.length) {
    const d = source.parseDiagnostics[0];
    fail({ getStart: () => d.start, end: d.start + d.length }, ts.flattenDiagnosticMessageText(d.messageText, '\n'));
  }
  for (const statement of source.statements) {
    if (!ts.isVariableStatement(statement)) continue;
    const visit = n => {
      if (ts.isCallExpression(n) || ts.isAwaitExpression(n)) fail(n, 'Module initializers invoking functions require manual migration to preserve hoisting');
      if (ts.isIdentifier(n)) {
        const declarations = checker.getSymbolAtLocation(n)?.declarations || [];
        if (declarations.some(d => ts.isFunctionDeclaration(d) && d.pos > statement.pos)) fail(n, 'Forward function reference would lose TypeScript hoisting');
      }
      ts.forEachChild(n, visit);
    };
    for (const declaration of statement.declarationList.declarations) if (declaration.initializer) visit(declaration.initializer);
  }
  process.stdout.write(source.statements.map(statement).join('\n\n') + '\n');
} catch (e) { console.error(e.message); process.exitCode = 1; }
