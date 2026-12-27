// Executed inside a temporary consumer with the tarball extracted to package/.
import * as fs from 'node:fs';
import { createRequire, isBuiltin } from 'node:module';
import { execFileSync } from 'node:child_process';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const [, , root, output] = process.argv;
const producer = createRequire(join(root, 'package.json'));
const pkg = JSON.parse(fs.readFileSync('package/package.json', 'utf8'));

function destination(name) {
  if (typeof name !== 'string' || !/^(?:@[\w~-][\w.~-]*\/)?[\w~-][\w.~-]*$/.test(name)) {
    throw new Error(`Invalid package name: ${name}`);
  }
  const path = resolve('node_modules', name);
  fs.mkdirSync(dirname(path), { recursive: true });
  return path;
}

// Only expose dependencies a consumer can have. Linking the producer's entire
// node_modules would make dev-only imports and workspace leaks look legitimate.
function install() {
  const library = destination(pkg.name);
  fs.renameSync('package', library);
  installDependencies(pkg, root, library, new Set([fs.realpathSync(root)]));
  return library;
}

function installDependencies(manifest, sourceRoot, installedRoot, ancestors) {
  const resolver = createRequire(join(sourceRoot, 'package.json'));
  const deps = { ...manifest.dependencies, ...manifest.peerDependencies, ...manifest.optionalDependencies };
  for (const [name, version] of Object.entries(deps)) {
    // Validate names before using them as filesystem paths.
    destination(name);
    const source = resolver.resolve.paths(name)?.map(dir => join(dir, name))
      .find(dir => fs.existsSync(join(dir, 'package.json')));
    const local = /^(workspace:|file:|link:)/.test(version);
    if (!source) {
      if (local && !manifest.optionalDependencies?.[name]) {
        throw new Error(`Missing linked workspace dependency ${name}`);
      }
      continue;
    }
    const real = fs.realpathSync(source);
    const linked = local || !real.split(sep).includes('node_modules');
    if (linked && ancestors.has(real)) continue; // Node resolves the installed ancestor.
    const target = join(installedRoot, 'node_modules', name);
    fs.mkdirSync(dirname(target), { recursive: true });
    if (!linked) {
      // Registry dependencies retain their installed dependency graph; never
      // reinterpret a registry range as a same-named workspace package.
      fs.symlinkSync(real, target, 'junction');
      continue;
    }
    const staging = fs.mkdtempSync(resolve('dependency-pack-'));
    try {
      const archive = join(staging, 'dependency.tgz');
      execFileSync('bun', ['pm', 'pack', '--ignore-scripts', '--quiet', '--filename', archive],
        { cwd: real, stdio: 'pipe' });
      execFileSync('tar', ['-xzf', archive, '-C', staging], { stdio: 'pipe' });
      fs.renameSync(join(staging, 'package'), target);
      const packed = JSON.parse(fs.readFileSync(join(target, 'package.json'), 'utf8'));
      installDependencies(packed, real, target, new Set([...ancestors, real]));
    } finally {
      fs.rmSync(staging, { recursive: true, force: true });
    }
  }
}

function publicEntries(ts, library) {
  // Unlike Node, TypeScript can try a later `types` condition when the
  // selected runtime branch has no adjacent declarations.
  function* typeFallbacks(value) {
    if (!value || typeof value !== 'object') return;
    for (const [condition, child] of Object.entries(value)) {
      if (condition === 'types') {
        yield targetFor(child, new Set(['node', 'import', 'types']));
      } else if (Array.isArray(value) || ['default', 'node', 'import'].includes(condition)) {
        yield* typeFallbacks(child);
      }
    }
  }
  function targetFor(value, conditions) {
    if (typeof value === 'string' || value === null) return value;
    if (Array.isArray(value)) {
      for (const candidate of value) {
        const target = targetFor(candidate, conditions);
        if (target !== undefined && target !== null) return target;
      }
      return null;
    }
    if (!value || typeof value !== 'object') return undefined;
    // Export conditions are ordered. A selected branch shadows later defaults,
    // independently for Node's runtime and TypeScript's declaration resolver.
    for (const [condition, candidate] of Object.entries(value)) {
      if (condition !== 'default' && !conditions.has(condition)) continue;
      const target = targetFor(candidate, conditions);
      if (target !== undefined) return target;
    }
    return undefined;
  }
  const map = pkg.exports;
  const keys = map && typeof map === 'object' && Object.keys(map).some(k => k.startsWith('.'))
    ? Object.keys(map).filter(k => map[k] !== null) : ['.'];
  const entries = new Set();
  let files;
  for (const key of keys) {
    if (key === './package.json') continue;
    if (!key.includes('*')) {
      entries.add(pkg.name + key.slice(1));
      continue;
    }
    // Expand against the archive, not the workspace. Node resolves the final
    // condition and any more specific exclusions for each concrete specifier.
    files ??= fs.readdirSync(library, { recursive: true })
      .filter(f => !f.split(sep).includes('node_modules')
        && fs.statSync(join(library, f)).isFile())
      .map(f => './' + f.split(sep).join('/'));
    const candidates = new Set();
    const targets = [
      targetFor(map[key], new Set(['node', 'import'])),
      targetFor(map[key], new Set(['node', 'import', 'types'])),
    ].filter(target => typeof target === 'string');
    // Include adjacent declarations even when no explicit types branch exists.
    for (const target of [...targets]) {
      const declaration = target.replace(/\.([cm]?)js$/, '.d.$1ts');
      if (declaration !== target) targets.push(declaration);
    }
    for (const target of targets) {
      if (typeof target !== 'string' || target.split('*').length !== 2) {
        throw new Error(`Cannot enumerate export pattern ${key}; use a single * per target`);
      }
      const [prefix, suffix] = target.split('*');
      for (const file of files) {
        if (file.startsWith(prefix) && file.endsWith(suffix)) {
          candidates.add(file.slice(prefix.length, file.length - suffix.length));
        }
      }
    }
    for (const target of typeFallbacks(map[key])) {
      if (typeof target !== 'string' || target.split('*').length !== 2) continue;
      const [prefix, suffix] = target.split('*');
      for (const file of files) {
        if (!file.startsWith(prefix) || !file.endsWith(suffix)) continue;
        const part = file.slice(prefix.length, file.length - suffix.length);
        if (candidates.has(part)) continue;
        const name = pkg.name + key.slice(1).replace('*', () => part);
        const { resolvedModule } = ts.resolveModuleName(name, resolve('consumer.mts'),
          { moduleResolution: ts.ModuleResolutionKind.NodeNext }, ts.sys,
          undefined, undefined, ts.ModuleKind.ESNext);
        if (resolvedModule?.resolvedFileName === resolve(library, file)) candidates.add(part);
      }
    }
    let matched = false;
    for (const part of candidates) {
      const specifier = pkg.name + key.slice(1).replace('*', () => part);
      try {
        import.meta.resolve(specifier);
      } catch (error) {
        if (error.code === 'ERR_PACKAGE_PATH_NOT_EXPORTED') continue;
        throw error;
      }
      entries.add(specifier);
      matched = true;
    }
    if (!matched) throw new Error(`No packed files match ${key}`);
  }
  if (!entries.size) throw new Error('No public JavaScript entries in the packed package');
  return [...entries];
}

function checkRuntime(ts, library, entries) {
  const seen = new Set();
  function visit(specifier, parent, commonjs = false) {
    if (isBuiltin(specifier)) return;
    const url = commonjs ? pathToFileURL(createRequire(parent).resolve(specifier)).href
      : import.meta.resolve(specifier, parent);
    const file = fileURLToPath(url);
    if (!fs.statSync(file, { throwIfNoEntry: false })?.isFile()) {
      throw new Error(`Missing packed file for ${specifier}: ${file}`);
    }
    if (!file.startsWith(library + sep) || seen.has(url)) return;
    seen.add(url);
    if (file.endsWith('.json')) return;
    if (!/\.[cm]?js$/.test(file)) throw new Error(`Expected JavaScript for ${specifier}, got ${file}`);
    const source = ts.createSourceFile(file, fs.readFileSync(file, 'utf8'), ts.ScriptTarget.Latest);
    function walk(node) {
      if (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) {
        if (node.moduleSpecifier) visit(node.moduleSpecifier.text, url);
      } else if (ts.isCallExpression(node) && node.arguments.length
          && ts.isStringLiteralLike(node.arguments[0])) {
        if (node.expression.kind === ts.SyntaxKind.ImportKeyword) visit(node.arguments[0].text, url);
        if (ts.isIdentifier(node.expression) && node.expression.text === 'require') {
          visit(node.arguments[0].text, url, true);
        }
      }
      ts.forEachChild(node, walk);
    }
    walk(source);
  }
  for (const entry of entries) visit(entry, import.meta.url);
}

function checkTypes(ts, entries) {
  const file = resolve('consumer.mts');
  fs.writeFileSync(file, entries.map((entry, i) => `import * as entry${i} from ${JSON.stringify(entry)};`).join('\n'));
  const options = { strict: true, noEmit: true, module: ts.ModuleKind.NodeNext,
    moduleResolution: ts.ModuleResolutionKind.NodeNext, target: ts.ScriptTarget.ES2022, types: [] };
  const program = ts.createProgram([file], options);
  const errors = ts.getPreEmitDiagnostics(program);
  if (errors.length) throw new Error(ts.formatDiagnostics(errors, {
    getCanonicalFileName: path => path, getCurrentDirectory: process.cwd, getNewLine: () => '\n',
  }));
}

// Inspect module symbols rather than importing application code. TypeScript's
// checker follows aliases and star exports, including renamed/default exports.
function checkValues(ts, entries) {
  const options = { allowJs: true, noEmit: true, module: ts.ModuleKind.NodeNext,
    moduleResolution: ts.ModuleResolutionKind.NodeNext, target: ts.ScriptTarget.ES2022,
    types: [] };
  const runtimeFiles = entries.map(entry => fileURLToPath(import.meta.resolve(entry)));
  const host = ts.createCompilerHost(options);
  host.resolveModuleNames = (names, containingFile) => names.map(name => {
    if (isBuiltin(name)) return undefined;
    try {
      const file = fileURLToPath(import.meta.resolve(name, pathToFileURL(containingFile).href));
      const extension = file.endsWith('.mjs') ? ts.Extension.Mjs
        : file.endsWith('.cjs') ? ts.Extension.Cjs : ts.Extension.Js;
      return { resolvedFileName: file, extension };
    } catch {
      return undefined; // checkRuntime reports missing modules before this check.
    }
  });
  const runtime = ts.createProgram(runtimeFiles, options, host);
  const declarations = ts.createProgram([resolve('consumer.mts')], options);
  const runtimeChecker = runtime.getTypeChecker();
  const typeChecker = declarations.getTypeChecker();
  const consumer = declarations.getSourceFile(resolve('consumer.mts'));
  function isEsm(file) {
    if (file.endsWith('.mjs')) return true;
    if (file.endsWith('.cjs')) return false;
    for (let dir = dirname(file); ; dir = dirname(dir)) {
      const manifest = join(dir, 'package.json');
      if (fs.existsSync(manifest)) return JSON.parse(fs.readFileSync(manifest, 'utf8')).type === 'module';
      if (dirname(dir) === dir) return false;
    }
  }
  function values(checker, module, visiting = new Set()) {
    if (visiting.has(module)) return [];
    visiting = new Set([...visiting, module]);
    const sources = new Set(module.declarations?.filter(ts.isSourceFile));
    const explicit = new Set();
    const stars = new Set();
    const builtins = new Set();
    for (const source of sources) {
      for (const statement of source.statements) {
        if (!ts.isExportDeclaration(statement) || statement.isTypeOnly) continue;
        const specifier = statement.moduleSpecifier?.text;
        if (checker === runtimeChecker && specifier && isBuiltin(specifier)) {
          // The JS program has no declarations for Node internals. Read only
          // the builtin's own export names, never import an application module.
          const names = new Set(Object.keys(producer(specifier)));
          if (!statement.exportClause) {
            for (const name of names) builtins.add(name);
          } else if (ts.isNamedExports(statement.exportClause)) {
            for (const element of statement.exportClause.elements) {
              const name = (element.propertyName ?? element.name).text;
              if (name === 'default' || names.has(name)) builtins.add(element.name.text);
            }
          } else {
            builtins.add(statement.exportClause.name.text);
          }
          continue;
        }
        if (statement.exportClause) {
          if (ts.isNamedExports(statement.exportClause)) {
            for (const element of statement.exportClause.elements) {
              if (!element.isTypeOnly) explicit.add(element.name.text);
            }
          } else {
            explicit.add(statement.exportClause.name.text);
          }
        } else if (statement.moduleSpecifier) {
          const target = checker.getSymbolAtLocation(statement.moduleSpecifier);
          if (target) {
            for (const name of values(checker, target, visiting)) {
              if (name !== 'default') stars.add(name);
            }
          }
        }
      }
    }
    const exports = checker.getExportsOfModule(module).filter(symbol => {
      const name = symbol.name;
      if (symbol.declarations?.some(declaration => declaration.isTypeOnly
          || declaration.parent?.isTypeOnly || declaration.parent?.parent?.isTypeOnly)) return false;
      const local = symbol.declarations?.some(declaration => sources.has(declaration.getSourceFile()));
      if (!local && !explicit.has(name) && !stars.has(name)) return false;
      if (symbol.flags & ts.SymbolFlags.Alias) symbol = checker.getAliasedSymbol(symbol);
      // An unresolved re-export alias retains its public name, but has no
      // value declaration. Counting that name would accept a broken ESM module.
      return !!(symbol.flags & ts.SymbolFlags.Value) && !!symbol.declarations?.length;
    }).map(symbol => symbol.name);
    return exports.concat([...builtins]);
  }
  for (let i = 0; i < entries.length; i++) {
    // CJS named exports depend on Node's heuristic lexer and dynamic assignments;
    // absence of an inferred symbol is not evidence that a CJS value is missing.
    if (!isEsm(runtimeFiles[i])) continue;
    const source = runtime.getSourceFile(runtimeFiles[i]);
    const actualSymbol = source && runtimeChecker.getSymbolAtLocation(source);
    const declaredSymbol = typeChecker.getSymbolAtLocation(consumer.statements[i].moduleSpecifier);
    if (!declaredSymbol) continue; // Resolution errors are reported by checkTypes.
    const actual = new Set(actualSymbol ? values(runtimeChecker, actualSymbol) : []);
    for (const name of values(typeChecker, declaredSymbol)) {
      if (!actual.has(name)) throw new Error(`Missing runtime export ${name} in ${entries[i]}`);
    }
  }
}

try {
  const ts = producer('typescript');
  const library = install();
  const helpers = pkg.exports?.['./helpers'];
  if (pkg.floe?.emitHelpers) {
    const stem = './' + relative(root, join(output, 'floe-helpers')).split(sep).join('/');
    if (helpers?.import !== `${stem}.js` || helpers?.types !== `${stem}.d.ts`) {
      throw new Error(`Expected ./helpers exports for ${stem}.js and ${stem}.d.ts`);
    }
  } else if (helpers && import.meta.resolve(`${pkg.name}/helpers`).endsWith('/floe-helpers.js')) {
    throw new Error('Stale ./helpers export: floe.emitHelpers is disabled');
  }
  const entries = publicEntries(ts, library);
  checkRuntime(ts, library, entries);
  checkTypes(ts, entries);
  checkValues(ts, entries);
  console.log(`Doctor: Node and strict TypeScript resolved ${entries.join(', ')}`);
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
