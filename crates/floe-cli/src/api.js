'use strict';
// Embedded in the standalone CLI. Only TypeScript itself is loaded, never package code.
const fs = require('node:fs');
const path = require('node:path');
const { createRequire } = require('node:module');
function run(q) {
  const root = path.resolve(q.root);
  const ts = createRequire(path.join(root, 'package.json'))('typescript');
  const options = { strict: true, exactOptionalPropertyTypes: true, target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.NodeNext, moduleResolution: ts.ModuleResolutionKind.NodeNext,
    declaration: true, emitDeclarationOnly: true, skipLibCheck: false, noEmitOnError: true };
  const fail = ds => { if (ds.length) throw Error(ts.formatDiagnosticsWithColorAndContext(ds, {
    getCurrentDirectory: () => root, getCanonicalFileName: x => x, getNewLine: () => '\n' })); };
  function entries() {
    if (q.entries) return q.entries;
    const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
    function target(v) {
      if (typeof v === 'string') return v;
      if (!v || Array.isArray(v)) throw Error('API exports must have one explicit target per path');
      for (const k of ['floe', 'types', 'import', 'default', 'require']) if (v[k]) return target(v[k]);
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
    const overlays = q.overlays || {};
    const es = entries();
    const names = Object.fromEntries(Object.entries(es).map(([k,v]) => {
      const p = path.resolve(root, v);
      if (!p.startsWith(root + path.sep)) throw Error('Export escapes package: ' + v);
      return [k, p.endsWith('.fl') ? p + '.ts' : p];
    }));
    const config = ts.findConfigFile(root, ts.sys.fileExists);
    let configured = {};
    if (config) {
      const read = ts.readConfigFile(config, ts.sys.readFile); if (read.error) fail([read.error]);
      const parsed = ts.parseJsonConfigFileContent(read.config, ts.sys, path.dirname(config));
      fail(parsed.errors); configured = parsed.options;
    }
    const opts = { ...configured, ...options, noEmit: false, incremental: false, composite: false, rootDir: root, outDir: path.join(root, '__floe_api_emit__') };
    const host = ts.createCompilerHost(opts);
    const originalRead = host.readFile.bind(host), originalExists = host.fileExists.bind(host);
    host.readFile = p => overlays[p] === undefined ? originalRead(p) : overlays[p];
    host.fileExists = p => overlays[p] !== undefined || originalExists(p);
    host.resolveModuleNames = (names, containingFile) => names.map(name => {
      const request = name.endsWith('.fl') ? name + '.js' : name;
      return ts.resolveModuleName(request, containingFile, opts, host).resolvedModule;
    });
    // Freeze local aliases/re-exports as relative declaration references so a
    // later tsconfig edit cannot redirect the baseline to candidate source.
    const normalizeImports = context => sf => {
      const visit = node => {
        const parent = node.parent;
        const request = ts.isStringLiteral(node) && parent &&
          ((ts.isImportDeclaration(parent) || ts.isExportDeclaration(parent)) && parent.moduleSpecifier === node ||
           ts.isLiteralTypeNode(parent) && parent.parent && ts.isImportTypeNode(parent.parent));
        if (request) {
          const resolved = ts.resolveModuleName(node.text.endsWith('.fl') ? node.text + '.js' : node.text, sf.fileName, opts, host).resolvedModule;
          if (resolved && resolved.resolvedFileName.startsWith(root + path.sep) && !resolved.isExternalLibraryImport) {
            let relative = path.relative(path.dirname(sf.fileName), resolved.resolvedFileName).split(path.sep).join('/');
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
    host.writeFile = (p,text) => { files[path.relative(opts.outDir,p).split(path.sep).join('/')] = text; };
    const program = ts.createProgram(Object.values(names), opts, host);
    fail(ts.getPreEmitDiagnostics(program));
    fail(program.emit(undefined, undefined, undefined, true, { afterDeclarations: [normalizeImports] }).diagnostics);
    const result = {};
    for (const [k,p] of Object.entries(names)) {
      const rel = path.relative(root,p).split(path.sep).join('/');
      const d = /\.d\.[cm]?ts$/.test(rel) ? rel : rel.replace(/\.[cm]?tsx?$/, m => m.startsWith('.m') ? '.d.mts' : m.startsWith('.c') ? '.d.cts' : '.d.ts');
      if (!files[d]) files[d] = host.readFile(p);
      if (files[d] === undefined) throw Error('Missing declaration for ' + k);
      result[k] = d;
    }
    // Include local declaration dependencies, not just emitted entry files.
    for (const sf of program.getSourceFiles()) if (sf.isDeclarationFile && sf.fileName.startsWith(root + path.sep) && !sf.fileName.includes(`${path.sep}node_modules${path.sep}`)) {
      const transformed = ts.transform(sf, [normalizeImports]);
      files[path.relative(root,sf.fileName).split(path.sep).join('/')] = ts.createPrinter().printFile(transformed.transformed[0]);
      transformed.dispose();
    }
    return { version: 1, entries: result, files };
  }
  if (q.action !== 'check') throw Error('Unknown API action');
  const virtual = {}, roots = [];
  for (const [side,snapshot] of [['before',q.baseline],['after',q.candidate]]) {
    if (snapshot.version !== 1 || !snapshot.entries || !snapshot.files) throw Error('Invalid API snapshot');
    for (const [p,text] of Object.entries(snapshot.files)) {
      if (path.isAbsolute(p) || p.split(/[\\/]/).includes('..') || typeof text !== 'string') throw Error('Invalid snapshot declaration path');
      const absolute = path.join(root, '__floe_api_' + side, p); virtual[absolute] = text; roots.push(absolute);
    }
  }
  const host = ts.createCompilerHost(options);
  const read = host.readFile.bind(host), exists = host.fileExists.bind(host), dir = host.directoryExists.bind(host);
  host.readFile = p => virtual[p] === undefined ? read(p) : virtual[p];
  host.fileExists = p => virtual[p] !== undefined || exists(p);
  host.directoryExists = p => Object.keys(virtual).some(f => f.startsWith(p + path.sep)) || dir(p);
  host.resolveModuleNames = (names, containingFile) => names.map(name =>
    ts.resolveModuleName(name.endsWith('.fl') ? name + '.js' : name, containingFile, options, host).resolvedModule);
  const program = ts.createProgram(roots, options, host); fail(ts.getPreEmitDiagnostics(program));
  const checker = program.getTypeChecker(), changes = [];
  function exports(side, snapshot, key) {
    const sf = program.getSourceFile(path.join(root, '__floe_api_' + side, snapshot.entries[key]));
    if (!sf || !sf.symbol) throw Error('API entry is not a module: ' + key);
    return new Map(checker.getExportsOfModule(sf.symbol).map(s => [s.name, s.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(s) : s]));
  }
  for (const key of Object.keys(q.baseline.entries).sort()) {
    if (!q.candidate.entries[key]) changes.push({ path:key, export:'*', before:'module', after:'<removed>', reason:'export path removed' });
    const before = exports('before',q.baseline,key);
    const after = q.candidate.entries[key] ? exports('after',q.candidate,key) : new Map();
    for (const [name,old] of before) {
      const next = after.get(name);
      for (const kind of ['value','type']) {
        const flag = kind === 'value' ? ts.SymbolFlags.Value : ts.SymbolFlags.Type;
        if (!(old.flags & flag)) continue;
        const get = s => kind === 'value' ? checker.getTypeOfSymbolAtLocation(s,s.valueDeclaration || s.declarations[0]) : checker.getDeclaredTypeOfSymbol(s);
        const a = get(old), b = next && next.flags & flag ? get(next) : undefined;
        // Values are replacements (candidate -> baseline); public input types must also accept old callers.
        const compatible = b && checker.isTypeAssignableTo(b,a) && (kind === 'value' || checker.isTypeAssignableTo(a,b));
        if (!compatible) changes.push({ path:key, export:name, before:checker.typeToString(a,undefined,ts.TypeFormatFlags.NoTruncation), after:b ? checker.typeToString(b,undefined,ts.TypeFormatFlags.NoTruncation) : '<removed>', reason:kind + ' is not compatible' });
      }
    }
  }
  return { compatible: changes.length === 0, changes };
}
try { process.stdout.write(JSON.stringify(run(JSON.parse(fs.readFileSync(0,'utf8'))))); }
catch (error) { console.error(error.message); process.exitCode = 1; }
