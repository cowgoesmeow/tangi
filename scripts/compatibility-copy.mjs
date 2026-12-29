// Rename only disposable consumer copies; never follow dependency links.
import assert from 'node:assert/strict';
import { lstatSync, readFileSync, readdirSync, realpathSync, renameSync, writeFileSync } from 'node:fs';
import { join, relative, resolve, sep } from 'node:path';
import { tmpdir } from 'node:os';

const [directory, direction = 'tangi'] = process.argv.slice(2);
assert(directory && ['tangi', 'floe'].includes(direction), 'Pass a disposable directory and tangi or floe');
const root = realpathSync(directory);
const temporary = realpathSync(tmpdir());
const within = relative(temporary, root);
assert(within && within !== '..' && !within.startsWith('..' + sep) && !resolve(root).includes('node_modules'), 'Migration requires a copy below the temporary directory');
const convert = direction === 'tangi'
  ? text => text.replaceAll('@floeorg/', '@tangilang/').replace(/floe/g, 'tangi').replace(/Floe/g, 'Tangi').replace(/FLOE/g, 'TANGI').replace(/\.fl\b/g, '.tg')
  : text => text.replaceAll('@tangilang/', '@floeorg/').replace(/tangi/g, 'floe').replace(/Tangi/g, 'Floe').replace(/TANGI/g, 'FLOE').replace(/\.tg\b/g, '.fl');
function visit(directory) {
  for (const name of readdirSync(directory)) {
    if (['node_modules', '.git', '.jj', 'dist', 'output', '.floe', '.tangi', 'original.json', 'shared.json', 'candidate.json', 'upgrade.json'].includes(name)) continue;
    const path = join(directory, name);
    const stat = lstatSync(path);
    if (stat.isSymbolicLink()) continue;
    if (stat.isDirectory()) visit(path);
    else if (stat.isFile()) {
      const bytes = readFileSync(path);
      if (!bytes.includes(0)) {
        const text = bytes.toString('utf8');
        const converted = convert(text);
        if (converted !== text) writeFileSync(path, converted);
      }
    }
    const renamed = convert(name);
    if (renamed !== name) renameSync(path, join(directory, renamed));
  }
}
visit(root);
