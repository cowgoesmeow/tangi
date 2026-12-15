// Run from the experiment directory after cargo build --release --locked.
const results = {};
for (const mode of ["native", "process"]) {
  const runs = Array.from({ length: 5 }, () => {
    const run = Bun.spawnSync(["target/release/tsrs-interop", "bench-" + mode], { stderr: "inherit" });
    if (!run.success) throw new Error(mode + " benchmark failed");
    return JSON.parse(run.stdout.toString());
  });
  const cold = runs.map(run => run.samples[0]);
  const warm = runs.flatMap(run => run.samples.slice(1));
  function stats(values: number[]) {
    values.sort((a, b) => a - b);
    const at = (p: number) => values[Math.ceil(values.length * p) - 1];
    return { n: values.length, p50: at(0.5), p95: at(0.95) };
  }
  results[mode] = {
    cold_load_us: stats(cold.map(s => s.load_us)),
    first_query_us: stats(cold.map(s => s.query_us)),
    warm_update_us: stats(warm.map(s => s.load_us)),
    warm_query_us: stats(warm.map(s => s.query_us)),
    warm_total_us: stats(warm.map(s => s.load_us + s.query_us)),
    rss_kib: runs.map(({ samples, released_kib }) => ({
      first: samples[0].rss_kib, middle: samples[15].rss_kib,
      last: samples[30].rss_kib, peak: Math.max(...samples.map(s => s.rss_kib)), released: released_kib,
    })),
  };
}
console.log(JSON.stringify(results, null, 2));
