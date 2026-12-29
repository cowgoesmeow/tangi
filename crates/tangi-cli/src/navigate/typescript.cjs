'use strict';
// Only the TypeScript compiler API is loaded. Consumer modules are never executed.
const fs = require('node:fs');
const path = require('node:path');
const { createRequire } = require('node:module');
const input = JSON.parse(fs.readFileSync(0, 'utf8'));
let ts;
try { ts = createRequire(path.join(input.root, 'package.json'))('typescript'); }
catch (_) { throw new Error('Navigation requires Node.js and the project-local typescript package'); }
const canonical = p => path.resolve(p);
const files = new Map(input.files.map(f => [canonical(f.path), f.code]));
const virtual = new Set(input.files.filter(f => f.tangi).map(f => canonical(f.path)));
const generated = new Set(input.generatedFiles.map(canonical));
const generatedTargets = new Map(Object.entries(input.generatedTargets));
const inputs = new Map();
function observe(file, kind, value) {
  const resolved = canonical(file), key = resolved + '\0' + kind;
  const previous = inputs.get(key);
  if (previous && previous.value !== value) throw new Error('Project changed during navigation; retry');
  if (!previous) inputs.set(key, {path: resolved, kind, value});
  return value;
}
const sys = {
  ...ts.sys,
  fileExists: file => observe(file, 'file', ts.sys.fileExists(file)),
  directoryExists: dir => observe(dir, 'directory', ts.sys.directoryExists(dir)),
  readFile: file => {
    const text = ts.sys.readFile(file);
    if (file.endsWith('.json')) observe(file, 'read', text ?? null);
    return text;
  },
};
const respond = result => process.stdout.write(JSON.stringify({result, inputs: [...inputs.values()]}));
const defaults = { allowJs: true, jsx: ts.JsxEmit.Preserve, target: ts.ScriptTarget.Latest, module: ts.ModuleKind.NodeNext, moduleResolution: ts.ModuleResolutionKind.NodeNext, noEmit: true };
const configurations = new Map();
function optionsFor(file) {
  const config = ts.findConfigFile(path.dirname(file), sys.fileExists);
  if (!config) return defaults;
  if (!configurations.has(config)) {
    const read = ts.readConfigFile(config, sys.readFile);
    if (read.error) throw new Error('Cannot read tsconfig for navigation');
    const parsed = ts.parseJsonConfigFileContent(read.config, sys, path.dirname(config));
    // Resolution options are useful even when disk globs cannot see virtual Tangi inputs.
    if (parsed.errors.some(error => error.code !== 18003)) throw new Error('Invalid tsconfig for navigation');
    configurations.set(config, { ...defaults, ...parsed.options, noEmit: true });
  }
  return configurations.get(config);
}
const options = optionsFor(input.source);
const host = ts.createCompilerHost(options);
host.readFile = p => files.get(canonical(p)) ?? sys.readFile(p);
// Only verified generated targets may enter resolution, and they immediately
// become virtual sources so package imports and rootDirs share symbol identity.
host.fileExists = p => {
  const exists = sys.fileExists(p);
  return (!generated.has(canonical(p)) || generatedTargets.has(canonical(p))) && (files.has(canonical(p)) || exists);
};
host.directoryExists = sys.directoryExists;
function nativeResolution(name, file) {
  const target = ts.resolveModuleName(name, file, optionsFor(file), host).resolvedModule;
  const mapped = target && generatedTargets.get(canonical(target.resolvedFileName));
  return mapped ? { ...target, resolvedFileName: mapped, extension: mapped.endsWith('.tsx') ? ts.Extension.Tsx : ts.Extension.Ts } : target;
}
if (input.kind === 'requests') {
  const requests = [];
  for (const [file, code] of files) {
    const ast = ts.createSourceFile(file, code, ts.ScriptTarget.Latest, true);
    if (ast.parseDiagnostics.length) throw new Error('Cannot navigate invalid TypeScript: ' + file);
    function walk(node) {
      if ((ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) && node.moduleSpecifier && ts.isStringLiteral(node.moduleSpecifier)) {
        const name = node.moduleSpecifier.text;
        const target = nativeResolution(name, file);
        const virtualTarget = target && virtual.has(canonical(target.resolvedFileName));
        requests.push({file, name, native: !!target && !virtualTarget, target: virtualTarget ? target.resolvedFileName : undefined});
      }
      ts.forEachChild(node, walk);
    }
    walk(ast);
  }
  respond(requests);
} else {
  const resolved = new Map(input.resolutions.map(r => [r.file + '\0' + r.name, r.target]));
  host.resolveModuleNames = (names, containing) => names.map(name => {
    const target = resolved.get(canonical(containing) + '\0' + name);
    if (target) return { resolvedFileName: target, extension: target.endsWith('.tsx') ? ts.Extension.Tsx : ts.Extension.Ts, isExternalLibraryImport: false };
    return nativeResolution(name, containing);
  });
  const program = ts.createProgram([...files.keys()], options, host);
  const checker = program.getTypeChecker();
  function symbol(node) {
    let value = checker.getSymbolAtLocation(node);
    const seen = new Set();
    while (value && value.flags & ts.SymbolFlags.Alias) {
      if (seen.has(value)) throw new Error('Cyclic navigation alias');
      seen.add(value); value = checker.getAliasedSymbol(value);
    }
    return value;
  }
  function location(node) {
    const sf = node.getSourceFile(), pos = node.getStart(sf);
    const lc = sf.getLineAndCharacterOfPosition(pos);
    const line = sf.text.split('\n')[lc.line];
    return {path: canonical(sf.fileName), row: lc.line + 1, column: Buffer.byteLength(line.slice(0, lc.character)), text: line, name: node.text};
  }
  function declarationName(node) { return node.name && ts.isIdentifier(node.name) ? node.name : undefined; }
  let selected;
  if (input.kind === 'definition') {
    const sf = program.getSourceFile(input.source);
    if (!sf) throw new Error('Source is outside the navigation project');
    const lines = sf.text.split('\n');
    if (!lines[input.row - 1] || input.column > Buffer.byteLength(lines[input.row - 1])) throw new Error('Invalid navigation position');
    const prefix = Buffer.from(lines[input.row - 1]).subarray(0, input.column).toString('utf8');
    const pos = sf.getPositionOfLineAndCharacter(input.row - 1, prefix.length);
    function walk(node) {
      if (node.getStart(sf) <= pos && pos < node.end) {
        if (ts.isIdentifier(node)) selected = symbol(node);
        ts.forEachChild(node, walk);
      }
    }
    walk(sf);
  } else {
    const sf = program.getSourceFile(input.virtual);
    if (!sf) throw new Error('Missing compiled Tangi source');
    const module = checker.getSymbolAtLocation(sf);
    const exports = module ? checker.getExportsOfModule(module) : [];
    const matches = [...new Set(exports.map(s => s.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(s) : s))]
      .filter(s => (s.declarations || []).some(d => declarationName(d)?.text === input.name));
    if (matches.length !== 1) throw new Error('Missing or ambiguous Tangi export');
    selected = matches[0];
    if (selected.flags & ts.SymbolFlags.Alias) selected = checker.getAliasedSymbol(selected);
  }
  if (!selected) throw new Error('No imported Tangi symbol at cursor');
  const declarations = selected.declarations || [];
  const targets = declarations.filter(d => virtual.has(canonical(d.getSourceFile().fileName)));
  const origins = new Set(targets.map(d => canonical(d.getSourceFile().fileName) + '\\0' + declarationName(d)?.text));
  if (!targets.length || origins.size !== 1) throw new Error('Target is not an unambiguous Tangi declaration');
  let result;
  if (input.kind === 'definition') {
    const name = declarationName(targets[0]);
    if (!name) throw new Error('Unsupported Tangi declaration');
    result = [location(name)];
  } else if (input.kind === 'generated') {
    const sf = ts.createSourceFile(input.generated, fs.readFileSync(input.generated, 'utf8'), ts.ScriptTarget.Latest, true);
    result = [];
    const implementations = [];
    function walk(node) {
      const name = declarationName(node);
      if (name && name.text === input.name) {
        if (ts.isVariableDeclaration(node) || ts.isFunctionDeclaration(node)) implementations.push(location(name));
        else if (ts.isTypeAliasDeclaration(node) || ts.isInterfaceDeclaration(node)) result.push(location(name));
      }
      // Do not mistake a nested shadow for the exported declaration.
      if (!ts.isFunctionLike(node)) ts.forEachChild(node, walk);
    }
    walk(sf);
    if (implementations.length) result = implementations;
    if (result.length !== 1) throw new Error('Generated declaration is missing or ambiguous');
  } else {
    result = [];
    for (const sf of program.getSourceFiles()) {
      if (!files.has(canonical(sf.fileName)) || virtual.has(canonical(sf.fileName))) continue;
      function walk(node) {
        if (ts.isIdentifier(node) && symbol(node) === selected) result.push(location(node));
        ts.forEachChild(node, walk);
      }
      walk(sf);
    }
  }
  respond(result);
}
