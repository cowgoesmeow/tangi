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
// Local, unaliased type export lists can be folded into declarations without
// introducing runtime bindings or changing module evaluation.
const listedTypeExports = new Set();
for (const declaration of source.statements) {
  if (!ts.isExportDeclaration(declaration) || declaration.moduleSpecifier ||
      !declaration.exportClause || !ts.isNamedExports(declaration.exportClause)) continue;
  for (const entry of declaration.exportClause.elements) {
    if (!(declaration.isTypeOnly || entry.isTypeOnly) || entry.propertyName) continue;
    const symbol = checker.getExportSpecifierLocalTargetSymbol(entry);
    if (symbol?.declarations?.every(node =>
        node.getSourceFile() === source &&
        (ts.isTypeAliasDeclaration(node) || ts.isInterfaceDeclaration(node)))) {
      listedTypeExports.add(symbol);
    }
  }
}
const builtinNames = new Set(['Array', 'String', 'Number', 'Boolean', 'Option', 'Result', 'Promise', 'Console', 'JSON', 'Math', 'Settable', 'Some', 'None', 'Ok', 'Err', 'Value', 'Clear', 'Unchanged']);
function fail(n, message, parseDiagnostic) {
  const start = parseDiagnostic ? parseDiagnostic.start : n.getStart(source);
  const end = parseDiagnostic ? start + parseDiagnostic.length : n.end;
  const a = source.getLineAndCharacterOfPosition(start);
  const b = source.getLineAndCharacterOfPosition(end);
  let code = 'unsupported-typescript';
  let help = 'Keep this construct in TypeScript behind an explicitly typed adapter, then rerun migration.';
  let surface = n;
  for (let node = n; node && node !== source; node = node.parent) {
    let advice;
    if (ts.isClassDeclaration(node) || ts.isClassExpression(node)) advice = ['class', 'Keep construction, inheritance and instance behavior in TypeScript; expose structural data and functions to Floe.'];
    else if (ts.isEnumDeclaration(node)) advice = ['enum', 'Keep the enum runtime object in TypeScript; expose reviewed string tags or constants without changing numeric values or reverse mappings.'];
    else if (ts.isModuleDeclaration(node)) advice = ['namespace', 'Keep namespace merging and augmentations in TypeScript; expose an explicit module adapter.'];
    else if (ts.isConditionalTypeNode(node)) advice = ['conditional-type', 'Keep conditional type computation in TypeScript and import the named type through a reviewed boundary.'];
    else if (ts.isMappedTypeNode(node)) advice = ['mapped-type', 'Keep mapped type computation in TypeScript and import the named type through a reviewed boundary.'];
    else if (ts.isFunctionDeclaration(node) && !node.body) advice = ['overload-or-ambient-function', 'Keep overloads or ambient declarations in TypeScript; expose a single explicitly typed wrapper with an implementation.'];
    if (advice) { [code, help] = advice; surface = node; break; }
  }
  // Evidence is the containing declaration, while the range identifies the
  // unsupported node precisely (for example a mapped type inside an alias).
  while (surface.parent && surface.parent !== source) surface = surface.parent;
  if (parseDiagnostic) {
    code = 'parse-error';
    help = 'Fix the TypeScript syntax error before rerunning migration.';
  }
  const diagnostic = {
    code: `migration/${code}`, file,
    range: { start: { line: a.line + 1, column: a.character + 1 }, end: { line: b.line + 1, column: b.character + 1 } },
    syntax: ts.SyntaxKind[n.kind],
    evidence: parseDiagnostic ? source.text.slice(start, end) : surface.getText(source),
    message, help,
  };
  const error = Error(message);
  error.diagnostic = diagnostic;
  throw error;
}
function id(n) {
  if (!n || !ts.isIdentifier(n) || ['undefined','None','Some','Ok','Err','await','match','typealias','use'].includes(n.text)) fail(n || source, 'Unsupported or reserved identifier');
  if (builtinNames.has(n.text) && checker.getSymbolAtLocation(n)?.declarations?.some(d => !d.getSourceFile().isDeclarationFile)) fail(n, 'Binding collides with a Floe builtin');
  return n.text;
}
function modifiers(n, allowed = []) {
  for (const m of n.modifiers || []) if (!allowed.includes(m.kind)) fail(m, 'Unsupported modifier');
  return (n.modifiers || []).some(m => m.kind === ts.SyntaxKind.ExportKeyword) ||
    (n.name && listedTypeExports.has(checker.getSymbolAtLocation(n.name))) ? 'export ' : '';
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
  if (nullish.size && types.some(t => t.flags & ts.TypeFlags.TypeParameter)) {
    fail(n, 'A generic payload can also be null or undefined; pass an explicit tagged value to preserve the strict absence check');
  }
  if (nullish.size > 1) fail(n, 'Nullable conversion would erase distinct null/undefined states, including through aliases or parentheses; keep the TypeScript boundary and pass an explicit tagged value to Floe when absence states differ');
  return nullish;
}
function containsAwait(n) {
  return ts.isAwaitExpression(n) || !!ts.forEachChild(n, containsAwait);
}
function typ(n, nullableInput = false, owner = n) {
  if (!n) fail(owner, 'Explicit parameter and return types are required');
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
  if (ts.isTypeLiteralNode(n)) return members(n.members);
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
const generatedTypes = [];
let generatedTypeIndex = 0;
const sourceNames = new Set();
function collectNames(n) {
  if (ts.isIdentifier(n)) sourceNames.add(n.text);
  ts.forEachChild(n, collectNames);
}
collectNames(source);
function recordAlias(fields) {
  let name;
  do { name = `MigrationFields${generatedTypeIndex++}`; } while (sourceNames.has(name));
  const parameters = [];
  for (let parent = fields[0]?.parent; parent; parent = parent.parent) {
    for (const parameter of parent.typeParameters || []) parameters.push(id(parameter.name));
  }
  const args = parameters.length ? `<${parameters.join(', ')}>` : '';
  generatedTypes.push(`typealias ${name}${args} = { ${fields.map(member).join(', ')} }`);
  return name + args;
}
function members(properties) {
  const required = properties.filter(p => !p.questionToken);
  const optional = properties.filter(p => p.questionToken);
  const record = fields => `{ ${fields.map(member).join(', ')} }`;
  // Partial retains the distinction between an omitted key and a required
  // Option-valued key, including under exactOptionalPropertyTypes.
  if (!optional.length) return record(required);
  const partial = `Partial<${recordAlias(optional)}>`;
  return required.length ? `${recordAlias(required)} & ${partial}` : partial;
}
function member(n) {
  if (!ts.isPropertySignature(n) || n.initializer) fail(n, 'Only data property signatures are supported');
  modifiers(n);
  if (n.questionToken && n.type && absenceKinds(n.type).size) fail(n, 'Optional data properties with explicit null or undefined require manual migration to preserve exact optionality');
  return `${id(n.name)}: ${typ(n.type, false, n)}`;
}
function mathAccess(n) {
  if (!ts.isPropertyAccessExpression(n) || !ts.isIdentifier(n.expression) || n.expression.text !== 'Math') return false;
  const declarations = checker.getSymbolAtLocation(n.expression)?.declarations;
  return !!declarations?.length && declarations.every(d => program.isSourceFileDefaultLibrary(d.getSourceFile()));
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
  if (ts.isObjectLiteralExpression(n) && !n.properties.length) fail(n, 'Empty object literals require a reviewed named record construction');
  if (ts.isObjectLiteralExpression(n)) return `{ ${n.properties.map(p => {
    if (ts.isPropertyAssignment(p)) return `${id(p.name)}: ${expr(p.initializer)}`;
    if (ts.isShorthandPropertyAssignment(p) && !p.objectAssignmentInitializer) {
      if (p.name.text === '__proto__') fail(p, 'Shorthand __proto__ would change an own data property into a prototype setter');
      return id(p.name);
    }
    fail(p, 'Only data object properties are supported');
  }).join(', ')} }`;
  if (ts.isPropertyAccessExpression(n) && !n.questionDotToken) {
    // Floe's Math module emits the same JS Math member access. Do not admit
    // ambient overrides or a local binding merely because it has this spelling.
    if (mathAccess(n)) return `Math.${id(n.name)}`;
    return `${expr(n.expression)}.${id(n.name)}`;
  }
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
    if (!allowed.includes(op)) fail(n.operatorToken, `Unsupported operator ${n.operatorToken.getText(source)}; keep this operation in a TypeScript helper and import it by name`);
    return `(${expr(n.left)} ${ts.tokenToString(op)} ${expr(n.right)})`;
  }
  fail(n, `Unsupported expression (${ts.SyntaxKind[n.kind]}); extract it into a typed TypeScript helper and import it by name`);
}
function variables(n, declarations = n.declarationList.declarations) {
  const prefix = modifiers(n, [ts.SyntaxKind.ExportKeyword]);
  if (!(n.declarationList.flags & ts.NodeFlags.Const)) fail(n, 'Mutable bindings are not supported; use const for single assignments or keep mutation in TypeScript');
  return declarations.map(d => {
    if (!d.initializer || d.exclamationToken) fail(d, 'Constant requires an initializer');
    return `${prefix}let ${id(d.name)}${d.type ? ': ' + typ(d.type) : ''} = ${expr(d.initializer)}`;
  }).join('\n');
}
function branch(n) {
  if (ts.isBlock(n)) {
    // A multi-statement branch lowers to an IIFE. Awaiting that wrapper
    // would add a microtask before the original function settles.
    if (n.statements.length > 1 && containsAwait(n)) fail(n, 'Keep multi-statement branches with await in TypeScript to preserve suspension timing');
    return block(n);
  }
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
  const last = n.statements.at(-1);
  const guard = n.statements.at(-2);
  // An early return and its fallback are exhaustive. Keep each side lazy,
  // including nullable narrowing and the existing suspension checks.
  const paired = guard && ts.isIfStatement(guard) && !guard.elseStatement && ts.isReturnStatement(last) && last.expression;
  const body = paired ? n.statements.slice(0, -1) : n.statements;
  return body.map((s, i) => {
    if (paired && s === guard) return choose(s.expression, () => branch(s.thenStatement), () => expr(last.expression), [s.thenStatement, last.expression]);
    if (ts.isVariableStatement(s) && i < n.statements.length - 1) return variables(s);
    if (ts.isExpressionStatement(s) && ts.isAwaitExpression(s.expression) && i < n.statements.length - 1) return expr(s.expression);
    if (i === n.statements.length - 1 && ts.isReturnStatement(s)) return s.expression ? expr(s.expression) : '()';
    if (i === n.statements.length - 1 && ts.isIfStatement(s) && s.elseStatement) return conditional(s);
    fail(s, 'Expected a final return or exhaustive conditional; put a fallback return immediately after a returning if, or keep side effects in a TypeScript helper');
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
  if (ts.isExportDeclaration(n) && !n.moduleSpecifier && n.exportClause &&
      ts.isNamedExports(n.exportClause) && n.exportClause.elements.length &&
      n.exportClause.elements.every(entry =>
        (n.isTypeOnly || entry.isTypeOnly) && !entry.propertyName &&
        listedTypeExports.has(checker.getExportSpecifierLocalTargetSymbol(entry)))) return '';
  if (ts.isVariableStatement(n)) return variables(n);
  const prefix = modifiers(n, [ts.SyntaxKind.ExportKeyword, ts.SyntaxKind.AsyncKeyword]);
  if (ts.isTypeAliasDeclaration(n)) {
    return `${prefix}typealias ${id(n.name)}${generics(n)} = ${typ(n.type)}`;
  }
  if (ts.isInterfaceDeclaration(n)) {
    if (n.heritageClauses) fail(n, 'Interface inheritance requires manual migration');
    return `${prefix}typealias ${id(n.name)}${generics(n)} = ${members(n.members)}`;
  }
  if (ts.isFunctionDeclaration(n) && n.body && !n.asteriskToken) {
    const params = n.parameters.map(p => {
      if (p.questionToken || p.dotDotDotToken || p.initializer || p.modifiers) fail(p, 'Optional, rest and default parameters require manual migration');
      if (p.type) {
        const nullish = absenceKinds(p.type);
        if (nullish.size === 1) nullableParameters.set(checker.getSymbolAtLocation(p.name), nullish.values().next().value);
      }
      return `${id(p.name)}: ${typ(p.type, true, p)}`;
    });
    const async = (n.modifiers || []).some(m => m.kind === ts.SyntaxKind.AsyncKeyword);
    if (async && (!n.type || !ts.isTypeReferenceNode(n.type) || n.type.typeName.getText(source) !== 'Promise' || n.type.typeArguments?.length !== 1)) fail(n, 'Async functions require an explicit Promise<T> return');
    return `${prefix}${async ? 'async ' : ''}let ${id(n.name)}${generics(n)}(${params.join(', ')}) -> ${typ(async ? n.type.typeArguments[0] : n.type, false, n)} = {\n${block(n.body)}\n}`;
  }
  fail(n, 'Unsupported declaration; conversion refused');
}
try {
  if (source.parseDiagnostics.length) {
    const d = source.parseDiagnostics[0];
    fail(source, ts.flattenDiagnosticMessageText(d.messageText, '\n'), d);
  }
  // Diagnose signature-only declarations before dependency scheduling inspects
  // the implementation (which may contain unrelated unsupported expressions).
  for (const declaration of source.statements) {
    if (ts.isFunctionDeclaration(declaration) && !declaration.body) {
      fail(declaration, 'Overload and ambient function declarations require a reviewed TypeScript boundary');
    }
  }
  // Named Floe functions emit hoisted JS function declarations. Schedule them
  // for Floe's lexical checker without moving any runtime initializer; their
  // definitions and type aliases are effect-free.
  const owners = new Map();
  for (const n of source.statements) {
    if (ts.isFunctionDeclaration(n) && n.name) owners.set(checker.getSymbolAtLocation(n.name), n);
    if (ts.isTypeAliasDeclaration(n) || ts.isInterfaceDeclaration(n)) owners.set(checker.getSymbolAtLocation(n.name), n);
    if (ts.isVariableStatement(n)) for (const d of n.declarationList.declarations) {
      if (ts.isIdentifier(d.name)) owners.set(checker.getSymbolAtLocation(d.name), d);
    }
  }
  const emitted = new Set();
  const visiting = new Set();
  const output = [];
  function dependencies(node, owner) {
    const visit = n => {
      if (ts.isIdentifier(n)) {
        const dependency = owners.get(checker.getSymbolAtLocation(n));
        if (dependency === owner && ts.isVariableDeclaration(owner)) fail(n, 'Self-referential constant initializer requires manual migration');
        if (dependency && dependency !== owner && !emitted.has(dependency)) {
          if (ts.isFunctionDeclaration(dependency)) emitFunction(dependency);
          else if (ts.isTypeAliasDeclaration(dependency) || ts.isInterfaceDeclaration(dependency)) emitType(dependency);
          else fail(n, 'Forward constant dependency cannot preserve module initialization and hoisting safely');
        }
      }
      ts.forEachChild(n, visit);
    };
    visit(node);
  }
  function emitFunction(n) {
    if (emitted.has(n)) return;
    if (visiting.has(n)) fail(n, 'Mutually recursive functions require manual migration to preserve hoisting');
    visiting.add(n);
    dependencies(n, n);
    visiting.delete(n);
    output.push(render(n));
    emitted.add(n);
  }
  function emitType(n) {
    if (emitted.has(n)) return;
    if (visiting.has(n)) fail(n, 'Recursive type dependencies require manual migration');
    visiting.add(n);
    dependencies(n, n);
    visiting.delete(n);
    output.push(render(n));
    emitted.add(n);
  }
  function render(n, declaration) {
    const text = declaration ? variables(n, [declaration]) : statement(n);
    return [...generatedTypes.splice(0), text].join('\n\n');
  }
  function validateInitializer(node, seen = new Set(), topLevel = true) {
    if (topLevel && ts.isAwaitExpression(node)) fail(node, 'Top-level await initializers require manual migration to preserve suspension timing');
    if (ts.isCallExpression(node) && !mathAccess(node.expression)) {
      const callee = owners.get(checker.getSymbolAtLocation(node.expression));
      if (!callee || !ts.isFunctionDeclaration(callee) || !callee.body) {
        fail(node, 'Module initializer calls through foreign or indirect functions require manual migration to preserve thrown exceptions and module evaluation; keep initialization in TypeScript and pass its result to a Floe function');
      }
      if (!seen.has(callee)) {
        seen.add(callee);
        validateInitializer(callee.body, seen, false);
      }
    }
    ts.forEachChild(node, child => validateInitializer(child, seen, topLevel));
  }
  for (const n of source.statements) {
    if (ts.isFunctionDeclaration(n)) continue;
    if (ts.isTypeAliasDeclaration(n) || ts.isInterfaceDeclaration(n)) {
      emitType(n);
      continue;
    }
    if (ts.isVariableStatement(n)) {
      for (const d of n.declarationList.declarations) {
        if (d.type) dependencies(d.type, d);
        if (d.initializer) {
          validateInitializer(d.initializer);
          dependencies(d.initializer, d);
        }
        output.push(render(n, d));
        emitted.add(d);
      }
      continue;
    }
    output.push(render(n));
    emitted.add(n);
  }
  for (const n of source.statements) if (ts.isFunctionDeclaration(n)) emitFunction(n);
  process.stdout.write(output.join('\n\n') + '\n');
} catch (e) { console.error(e.diagnostic ? JSON.stringify(e.diagnostic) : e.message); process.exitCode = 1; }
