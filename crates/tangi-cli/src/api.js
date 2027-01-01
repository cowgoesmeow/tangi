'use strict';
// Embedded in the standalone CLI. Only TypeScript itself is loaded, never package code.
const fs = require('node:fs');
const path = require('node:path');
const { createRequire } = require('node:module');
function run(q) {
  const normalize = p => p.replace(/^\\\\\?\\UNC\\/, '\\\\').replace(/^\\\\\?\\/, '').replace(/\\/g, '/');
  const root = normalize(path.resolve(q.root));
  const local = p => normalize(p).startsWith(root + '/');
  const dependency = p => normalize(p).includes('/node_modules/');
  const join = (...parts) => normalize(path.join(...parts));
  const relative = (from, to) => normalize(path.relative(from, to));
  const ts = createRequire(path.join(root, 'package.json'))('typescript');
  const strictOptions = { strict: true, exactOptionalPropertyTypes: true, target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.NodeNext, moduleResolution: ts.ModuleResolutionKind.NodeNext,
    declaration: true, emitDeclarationOnly: true, skipLibCheck: false, noEmitOnError: true };
  const fail = ds => { if (ds.length) throw Error(ts.formatDiagnosticsWithColorAndContext(ds, {
    getCurrentDirectory: () => root, getCanonicalFileName: x => x, getNewLine: () => '\n' })); };
  const config = ts.findConfigFile(root, ts.sys.fileExists);
  let configured = {};
  if (config) {
    const read = ts.readConfigFile(config, ts.sys.readFile); if (read.error) fail([read.error]);
    const parsed = ts.parseJsonConfigFileContent(read.config, ts.sys, path.dirname(config));
    // Explicit roots come from package exports, not tsconfig's physical inputs.
    fail(parsed.errors.filter(d => d.code !== 18003)); configured = parsed.options;
  }
  const options = { ...configured, ...strictOptions, configFilePath: config, rootDir: root, incremental: false, composite: false };
  function rejectAugmentation(sf) {
    if (!ts.isExternalModule(sf)) throw Error('Unsupported global declaration script in API snapshot: ' + sf.fileName);
    const visit = node => {
      if (ts.isModuleDeclaration(node) &&
          (node.flags & ts.NodeFlags.GlobalAugmentation || ts.isStringLiteral(node.name))) {
        throw Error('Unsupported global or module augmentation in API snapshot: ' + sf.fileName);
      }
      ts.forEachChild(node, visit);
    };
    visit(sf);
  }
  function entries() {
    if (q.entries) return q.entries;
    const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
    function target(v) {
      if (typeof v === 'string') return v;
      if (!v || Array.isArray(v)) throw Error('API exports must have one explicit target per path');
      for (const k of ['tangi', 'source', 'types', 'import', 'default', 'require']) if (v[k]) return target(v[k]);
      throw Error('No supported API export condition');
    }
    let exp = pkg.exports;
    if (!exp) return { '.': pkg.types || pkg.typings || pkg.main || './src/index.ts' };
    if (typeof exp === 'string' || !Object.keys(exp).some(k => k.startsWith('.'))) exp = { '.': exp };
    const result = {};
    for (const [k,v] of Object.entries(exp)) {
      if (v === null) continue;
      if (k.includes('*')) throw Error('API snapshots require explicit export paths; pass --entry path=file for wildcard exports');
      result[k] = target(v);
    }
    return result;
  }
  if (q.action === 'snapshot') {
    const overlays = Object.fromEntries(Object.entries(q.overlays || {}).map(([p,text]) => [normalize(p),text]));
    const es = entries();
    const names = Object.fromEntries(Object.entries(es).map(([k,v]) => {
      const p = normalize(path.resolve(root, v));
      if (!local(p)) throw Error('Export escapes package: ' + v);
      return [k, p.endsWith('.tg') ? (overlays[p + '.tsx'] === undefined ? p + '.ts' : p + '.tsx') : p];
    }));
    const outDir = join(root, '__tangi_api_emit__');
    const opts = { ...options, noEmit: false, declarationMap: false, outDir, declarationDir: outDir };
    const host = ts.createCompilerHost(opts);
    const originalRead = host.readFile.bind(host), originalExists = host.fileExists.bind(host);
    host.readFile = p => overlays[normalize(p)] === undefined ? originalRead(p) : overlays[normalize(p)];
    host.fileExists = p => overlays[normalize(p)] !== undefined || originalExists(p);
    host.resolveModuleNames = (names, containingFile) => names.map(name => {
      const request = name.endsWith('.tg') ? name + '.js' : name;
      return ts.resolveModuleName(request, containingFile, opts, host).resolvedModule;
    });
    // Freeze local aliases/re-exports as relative declaration references so a
    // later tsconfig edit cannot redirect the baseline to candidate source.
    const normalizeImports = context => sf => {
      const visit = node => {
        const parent = node.parent;
        const request = ts.isStringLiteral(node) && parent &&
          ((ts.isImportDeclaration(parent) || ts.isExportDeclaration(parent)) && parent.moduleSpecifier === node ||
           ts.isExternalModuleReference(parent) ||
           ts.isLiteralTypeNode(parent) && parent.parent && ts.isImportTypeNode(parent.parent));
        if (request) {
          const resolved = ts.resolveModuleName(node.text.endsWith('.tg') ? node.text + '.js' : node.text, sf.fileName, opts, host).resolvedModule;
          if (resolved && local(resolved.resolvedFileName) && !resolved.isExternalLibraryImport) {
            let relative = normalize(path.relative(path.dirname(sf.fileName), resolved.resolvedFileName));
            relative = relative.replace(/(?:\.d)?\.([cm]?)tsx?$/, (_, mode) => '.' + mode + 'js');
            if (!relative.startsWith('.')) relative = './' + relative;
            return context.factory.createStringLiteral(relative);
          }
        }
        return ts.visitEachChild(node, visit, context);
      };
      return ts.visitNode(sf, visit);
    };
    const files = {};
    host.writeFile = (p,text) => { if (/\.d\.[cm]?ts$/.test(p)) files[relative(opts.outDir,p)] = text; };
    const program = ts.createProgram(Object.values(names), opts, host);
    for (const sf of program.getSourceFiles()) if (local(sf.fileName) && !dependency(sf.fileName)) rejectAugmentation(sf);
    fail(ts.getPreEmitDiagnostics(program));
    fail(program.emit(undefined, undefined, undefined, true, { afterDeclarations: [normalizeImports] }).diagnostics);
    const result = {};
    for (const [k,p] of Object.entries(names)) {
      const rel = relative(root,p);
      const d = /\.d\.[cm]?ts$/.test(rel) ? rel : rel.replace(/\.[cm]?tsx?$/, m => m.startsWith('.m') ? '.d.mts' : m.startsWith('.c') ? '.d.cts' : '.d.ts');
      if (!files[d]) files[d] = host.readFile(p);
      if (files[d] === undefined) throw Error('Missing declaration for ' + k);
      result[k] = d;
    }
    // Include local declaration dependencies, not just emitted entry files.
    for (const sf of program.getSourceFiles()) if (sf.isDeclarationFile && local(sf.fileName) && !dependency(sf.fileName)) {
      const transformed = ts.transform(sf, [normalizeImports]);
      files[relative(root,sf.fileName)] = ts.createPrinter().printFile(transformed.transformed[0]);
      transformed.dispose();
    }
    return { version: 1, entries: result, files };
  }
  if (q.action !== 'check') throw Error('Unknown API action');
  const virtual = {}, roots = [], contracts = new Map(), helpers = new Set();
  const scopeName = node => {
    const names = [node.name?.text || 'default'];
    for (let p = node.parent; p; p = p.parent) if (ts.isModuleDeclaration(p)) names.unshift(p.name.text);
    return names.join('.');
  };
  const contractKey = node => normalize(node.getSourceFile().fileName) + ':' + scopeName(node);
  function withGenericContracts(sf, sourceChecker) {
    const filename = normalize(sf.fileName);
    let text = sf.text;
    rejectAugmentation(sf);
    const insertions = [];
    const printer = ts.createPrinter();
    let prefix = '__tangi_api_generic_';
    while (text.includes(prefix)) prefix += '_';
    const visit = node => {
      const declarationType = ts.isTypeAliasDeclaration(node) || ts.isInterfaceDeclaration(node) || ts.isClassDeclaration(node);
      const callableDeclaration = ts.isFunctionDeclaration(node) || ts.isVariableDeclaration(node);
      const symbol = callableDeclaration ? (node.name && ts.isIdentifier(node.name) ?
        sourceChecker.getSymbolAtLocation(node.name) : node.symbol) : undefined;
      const signatures = symbol ? sourceChecker.getSignaturesOfType(
        sourceChecker.getTypeOfSymbolAtLocation(symbol,node), ts.SignatureKind.Call) : [];
      const groups = declarationType && node.typeParameters?.length ? [{ parameters: node.typeParameters, shape: true }] : [];
      for (const signature of signatures) {
        if (!signature.getTypeParameters()?.length) continue;
        const declaration = sourceChecker.signatureToSignatureDeclaration(signature, ts.SyntaxKind.FunctionType, node,
          ts.NodeBuilderFlags.NoTruncation | ts.NodeBuilderFlags.UseFullyQualifiedType);
        groups.push({ parameters: declaration.typeParameters, shape: false });
      }
      for (const { parameters, shape } of groups) {
        const required = parameters.filter(p => !p.default).length;
        const name = prefix + helpers.size;
        helpers.add(name);
        const print = n => printer.printNode(ts.EmitHint.Unspecified,n,sf);
        const list = parameters.map(p => p.name.text + (p.constraint ? ' extends ' + print(p.constraint) : '') +
          (p.default ? ' = ' + print(p.default) : '')).join(', ');
        const args = parameters.map(p => p.name.text + (p.default ? '?' : '')).join(', ');
        const defaults = '{' + parameters.flatMap((p,i) => p.default ? [`${i}?: ${print(p.default)}`] : []).join('; ') + '}';
        const helper = `\ntype ${name} = <${list}>(args: [${args}], defaults: ${defaults}) => ${defaults};\n`;
        let insertion = node;
        while (insertion.parent && !ts.isSourceFile(insertion.parent) && !ts.isModuleBlock(insertion.parent)) insertion = insertion.parent;
        if (shape) {
          const shape = name + '_shape';
          helpers.add(shape);
          const target = node.name?.text || `import(${JSON.stringify('./' + path.basename(filename).replace(/\.d\.([cm]?)ts$/, '.$1js'))}).default`;
          const instance = target + '<' + parameters.map(p => p.name.text).join(', ') + '>';
          insertions.push({ pos: insertion.end, text: `\ntype ${shape} = <${list}>(value: ${instance}) => ${instance};\n` });
        }
        insertions.push({ pos: insertion.end, text: helper });
        const key = contractKey(node);
        const group = contracts.get(key) || [];
        group.push({ name, file: filename, shape: shape ? name + '_shape' : undefined, required, arity: parameters.length });
        contracts.set(key, group);
      }
      ts.forEachChild(node, visit);
    };
    visit(sf);
    for (const insertion of insertions.sort((a,b) => b.pos - a.pos)) text = text.slice(0,insertion.pos) + insertion.text + text.slice(insertion.pos);
    return text;
  }
  for (const [side,snapshot] of [['before',q.baseline],['after',q.candidate]]) {
    if (snapshot.version !== 1 || !snapshot.entries || !snapshot.files) throw Error('Invalid API snapshot');
    for (const [p,text] of Object.entries(snapshot.files)) {
      if (path.isAbsolute(p) || p.split(/[\\/]/).includes('..') || typeof text !== 'string') throw Error('Invalid snapshot declaration path');
      if (!/\.d\.[cm]?ts$/.test(p)) continue;
      const absolute = join(root, '__tangi_api_' + side, p);
      rejectAugmentation(ts.createSourceFile(absolute,text,ts.ScriptTarget.Latest,true));
      virtual[absolute] = text; roots.push(absolute);
    }
  }
  const host = ts.createCompilerHost(options);
  const read = host.readFile.bind(host), exists = host.fileExists.bind(host), dir = host.directoryExists.bind(host);
  host.readFile = p => virtual[normalize(p)] === undefined ? read(p) : virtual[normalize(p)];
  host.fileExists = p => virtual[normalize(p)] !== undefined || exists(p);
  host.directoryExists = p => Object.keys(virtual).some(f => f.startsWith(normalize(p) + '/')) || dir(p);
  host.resolveModuleNames = (names, containingFile) => names.map(name => {
    const resolved = ts.resolveModuleName(name.endsWith('.tg') ? name + '.js' : name, containingFile, options, host).resolvedModule;
    if (resolved && !resolved.isExternalLibraryImport && !dependency(resolved.resolvedFileName) &&
        virtual[normalize(resolved.resolvedFileName)] === undefined) {
      throw Error('Package-local API reference escapes declaration snapshot: ' + name);
    }
    return resolved;
  });
  const sourceProgram = ts.createProgram(roots, options, host); fail(ts.getPreEmitDiagnostics(sourceProgram));
  const sourceChecker = sourceProgram.getTypeChecker();
  for (const sf of sourceProgram.getSourceFiles()) if (virtual[normalize(sf.fileName)] !== undefined) {
    virtual[normalize(sf.fileName)] = withGenericContracts(sf,sourceChecker);
  }
  const program = ts.createProgram(roots, options, host); fail(ts.getPreEmitDiagnostics(program));
  const checker = program.getTypeChecker(), changes = [], helperTypes = new Map();
  for (const sf of program.getSourceFiles()) if (virtual[normalize(sf.fileName)] !== undefined) {
    const visit = node => {
      if (ts.isTypeAliasDeclaration(node) && helpers.has(node.name.text)) {
        helperTypes.set(normalize(sf.fileName) + ':' + node.name.text, checker.getTypeAtLocation(node));
      }
      ts.forEachChild(node, visit);
    };
    visit(sf);
  }
  function members(symbol, inheritedTypeOnly = false) {
    return new Map(checker.getExportsOfModule(symbol).filter(s => !helpers.has(s.name)).map(alias => {
      const typeOnly = inheritedTypeOnly || !!checker.getTypeOnlyAliasDeclaration(alias);
      const symbol = alias.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(alias) : alias;
      return [alias.name, { symbol, typeOnly }];
    }));
  }
  function exports(side, snapshot, key) {
    const sf = program.getSourceFile(join(root, '__tangi_api_' + side, snapshot.entries[key]));
    if (!sf || !sf.symbol) throw Error('API entry is not a module: ' + key);
    return members(sf.symbol);
  }
  const format = type => checker.typeToString(type,undefined,ts.TypeFormatFlags.NoTruncation | ts.TypeFormatFlags.InTypeAlias);
  const describe = symbol => (symbol.declarations || []).map(d => d.getText()).join('\n');
  function detail(type, seen = new Set()) {
    const name = format(type);
    if (seen.has(type)) return name;
    seen.add(type);
    const declarations = (type.aliasSymbol || type.symbol)?.declarations || [];
    const ownType = declarations.some(d => virtual[normalize(d.getSourceFile().fileName)] !== undefined);
    if (!ownType) return name;
    const signatures = checker.getSignaturesOfType(type,ts.SignatureKind.Call);
    if (signatures.length) return name + signatures.map(signature =>
      '\n    returns: ' + detail(checker.getReturnTypeOfSignature(signature),seen) +
      signature.parameters.map(parameter => '\n    input ' + parameter.name + ': ' +
        detail(checker.getTypeOfSymbolAtLocation(parameter,parameter.valueDeclaration || parameter.declarations[0]),seen)).join('')).join('');
    const properties = checker.getPropertiesOfType(type);
    return properties.length ? name + ' { ' + properties.map(property => property.name + ': ' +
      detail(checker.getTypeOfSymbolAtLocation(property,property.valueDeclaration || property.declarations?.[0] || declarations[0]),seen)).join('; ') + ' }' : name;
  }
  const symbolContracts = symbol => (symbol.declarations || []).flatMap(node => {
    if (!node.name && !ts.isFunctionDeclaration(node) && !ts.isClassDeclaration(node)) return [];
    return contracts.get(contractKey(node)) || [];
  });
  function genericCompatible(old, next) {
    const before = symbolContracts(old), after = symbolContracts(next);
    return before.every(a => after.some(b => {
      if (b.required > a.required || b.arity < a.arity) return false;
      return checker.isTypeAssignableTo(helperTypes.get(b.file + ':' + b.name), helperTypes.get(a.file + ':' + a.name));
    })) && (before.length > 0 || after.every(b => b.required === 0));
  }
  function genericShape(symbol) {
    const contract = symbolContracts(symbol).find(c => c.shape);
    if (!contract) return undefined;
    return helperTypes.get(contract.file + ':' + contract.shape);
  }
  const visited = new Map();
  function compare(key, before, after, prefix = '') {
    for (const [name,oldExport] of before) {
      const nextExport = after.get(name), old = oldExport.symbol, next = nextExport?.symbol;
      const label = prefix + name;
      const report = (reason, a, b) => changes.push({ path:key, export:label, before:a, after:b, reason });
      if (!next) report('export is not compatible',describe(old),'<removed>');
      if (next && !genericCompatible(old,next)) report('generic parameter contract is not compatible',describe(old),describe(next));
      for (const kind of ['value','type']) {
        const flag = kind === 'value' ? ts.SymbolFlags.Value : ts.SymbolFlags.Type;
        if (!(old.flags & flag)) continue;
        const get = s => kind === 'value' ? checker.getTypeOfSymbolAtLocation(s,s.valueDeclaration || s.declarations[0]) :
          genericShape(s) || checker.getDeclaredTypeOfSymbol(s);
        const a = get(old), b = next && next.flags & flag &&
          !(kind === 'value' && !oldExport.typeOnly && nextExport.typeOnly) ? get(next) : undefined;
        // The generic shape is already invariant: its body appears in both
        // parameter and return positions. Only its constraints are directional.
        const invariantProbe = kind === 'type' && genericShape(old) && next && genericShape(next);
        const compatible = b && checker.isTypeAssignableTo(b,a) &&
          (kind === 'value' || invariantProbe || checker.isTypeAssignableTo(a,b));
        if (!compatible) {
          let left = detail(a), right = b ? detail(b) : '<removed>';
          if (left === right) { left = describe(old); right = describe(next); }
          report(kind + ' is not compatible',left,right);
        }
      }
      if (old.flags & ts.SymbolFlags.Namespace) {
        if (!next || !(next.flags & ts.SymbolFlags.Namespace)) {
          report('namespace is not compatible',describe(old),next ? describe(next) : '<removed>');
        } else {
          let pairs = visited.get(old);
          if (!pairs) visited.set(old,pairs = new Set());
          if (!pairs.has(next)) {
            pairs.add(next);
            compare(key,members(old,oldExport.typeOnly),members(next,nextExport.typeOnly),label + '.');
          }
        }
      }
    }
  }
  function checkDirection(from, to, source, target, direction) {
    const start = changes.length;
    visited.clear();
    for (const key of Object.keys(source.entries).sort()) {
      if (!target.entries[key]) changes.push({ path:key, export:'*', before:'module', after:'<removed>', reason:'export path removed' });
      compare(key, exports(from,source,key), target.entries[key] ? exports(to,target,key) : new Map());
    }
    for (let i = start; i < changes.length; i++) changes[i].direction = direction;
  }
  checkDirection('before', 'after', q.baseline, q.candidate, 'upgrade');
  if (q.rollback) checkDirection('after', 'before', q.candidate, q.baseline, 'rollback');
  return { compatible: changes.length === 0, changes };
}
try { process.stdout.write(JSON.stringify(run(JSON.parse(fs.readFileSync(0,'utf8'))))); }
catch (error) { console.error(error.message); process.exitCode = 1; }
