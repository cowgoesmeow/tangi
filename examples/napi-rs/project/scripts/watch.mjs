import { watch } from 'node:fs';
import { spawn } from 'node:child_process';
let dirty = true;
let running = false;
let timer;
async function rebuild() {
  if (running) return;
  running = true;
  while (dirty) {
    dirty = false;
    console.log('watch: native -> declarations -> Tangi -> adapter');
    const status = await new Promise(resolve => {
      const child = spawn('bun', ['run', 'build'], { stdio: 'inherit' });
      child.on('exit', resolve);
      child.on('error', error => { console.error(error); resolve(1); });
    });
    console.log(`watch: build ${status === 0 ? 'ready' : 'failed'}`);
  }
  running = false;
}
for (const directory of ['rust/src', 'rust/Cargo.toml', 'rust/build.rs', 'src']) watch(directory, () => {
  dirty = true;
  clearTimeout(timer);
  timer = setTimeout(rebuild, 80);
});
// No watcher on generated declarations/dist: a Rust edit cannot race a Tangi build.
rebuild();
