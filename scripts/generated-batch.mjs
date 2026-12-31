// Load once per implementation for isolated measurements. Reusing the same
// module across all implementations reproduces mixed-call-site dispatch.
export function batchFor(name, calls) {
  const xs = Array.from({ length: 64 }, (_, i) => i);
  const row = { value: 1, label: 'kept' };
  let current = 0;
  const source = () => current;
  const matchSource = () => current % 3;
  const resultSource = () => Promise.resolve(current % 2 === 0
    ? { ok: true, value: current } : { ok: false, error: 'stop' });
  const invoke = (api, i) => {
    current = i;
    switch (name) {
      case 'matching': return api.matching(matchSource);
      case 'nested': return api.nested(i % 20 - 10);
      case 'pipes': return api.pipes(source);
      case 'partials': return api.partials(i);
      case 'collections': return api.collections(xs).length;
      case 'records': return api.records(row, source).value;
      case 'strings': return api.strings(i % 2 ? '/users/alice/posts/42' : '/missing').length;
      case 'propagation': return api.propagation(resultSource);
      default: throw new Error(name);
    }
  };
  return name === 'propagation' ? async api => {
    let sum = 0;
    for (let i = 0; i < calls; i++) {
      const result = await invoke(api, i);
      sum += result.ok ? result.value : -1;
    }
    return sum;
  } : api => {
    let sum = 0;
    for (let i = 0; i < calls; i++) sum += invoke(api, i);
    return sum;
  };
}
