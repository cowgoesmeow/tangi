//! Opt-in counters for a single CLI invocation, including its worker threads.
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::path::Path;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);
static PATHS: Mutex<BTreeMap<&'static str, BTreeSet<String>>> = Mutex::new(BTreeMap::new());
thread_local! {
    // A parent replaces its completed children's duration with its own.
    static COMPLETED: Cell<u64> = const { Cell::new(0) };
    static MEASUREMENT_THREAD: Cell<bool> = const { Cell::new(false) };
}

pub fn enable() {
    MEASUREMENT_THREAD.set(true);
    ENABLED.store(true, Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

pub fn record_path(work: &'static str, path: &Path) {
    if enabled() {
        PATHS
            .lock()
            .unwrap()
            .entry(work)
            .or_default()
            .insert(path.to_string_lossy().into_owned());
    }
}

pub fn record_read(path: &Path) {
    if !enabled() {
        return;
    }
    let source = matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("tg" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
    );
    record_path(if source { "read" } else { "context_read" }, path);
}

pub fn paths() -> BTreeMap<&'static str, BTreeSet<String>> {
    PATHS.lock().unwrap().clone()
}

pub struct Phase {
    pub name: &'static str,
    nanos: AtomicU64,
    exclusive: AtomicU64,
    main_thread: AtomicU64,
}

impl Phase {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            nanos: AtomicU64::new(0),
            exclusive: AtomicU64::new(0),
            main_thread: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn start(&self) -> Option<Span<'_>> {
        enabled().then(|| Span {
            phase: self,
            start: Instant::now(),
            completed: COMPLETED.get(),
            thread: PhantomData,
        })
    }

    pub fn milliseconds(&self) -> f64 {
        milliseconds(&self.nanos)
    }

    pub fn exclusive_milliseconds(&self) -> f64 {
        milliseconds(&self.exclusive)
    }

    pub fn main_thread_milliseconds(&self) -> f64 {
        milliseconds(&self.main_thread)
    }
}

fn milliseconds(nanos: &AtomicU64) -> f64 {
    std::time::Duration::from_nanos(nanos.load(Relaxed)).as_secs_f64() * 1000.0
}

pub struct Span<'a> {
    phase: &'a Phase,
    start: Instant,
    completed: u64,
    // Nesting is thread-local: a span cannot migrate to another worker.
    thread: PhantomData<Rc<()>>,
}

impl Drop for Span<'_> {
    fn drop(&mut self) {
        let nanos = u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let children = COMPLETED.get().saturating_sub(self.completed);
        let exclusive = nanos.saturating_sub(children);
        self.phase.nanos.fetch_add(nanos, Relaxed);
        self.phase.exclusive.fetch_add(exclusive, Relaxed);
        if MEASUREMENT_THREAD.get() {
            self.phase.main_thread.fetch_add(exclusive, Relaxed);
        }
        COMPLETED.set(self.completed.saturating_add(nanos));
    }
}

pub static PARSE: Phase = Phase::new("parse");
pub static RESOLVE: Phase = Phase::new("resolve");
pub static CHECK: Phase = Phase::new("check");
pub static CODEGEN: Phase = Phase::new("codegen");
pub static EMIT: Phase = Phase::new("emit");
pub static HOST: Phase = Phase::new("host");
pub static DISCOVERY: Phase = Phase::new("discovery");
pub static INPUTS: Phase = Phase::new("inputs");
pub static GRAPH: Phase = Phase::new("emit_graph");
pub static SELECTION: Phase = Phase::new("reverse_edge_selection");
pub static MAPS: Phase = Phase::new("maps");
pub static CACHE: Phase = Phase::new("cache");
pub static INVENTORY: Phase = Phase::new("cache_inventory");
pub static OWNERSHIP: Phase = Phase::new("ownership");
pub static PUBLICATION: Phase = Phase::new("publication");
pub static WRITES: Phase = Phase::new("writes");
pub static NATIVE_SETUP: Phase = Phase::new("native_setup");
pub static NATIVE_DIAGNOSTICS: Phase = Phase::new("native_diagnostics");
pub static NATIVE_DECLARATIONS: Phase = Phase::new("native_declarations");
pub static NATIVE_JAVASCRIPT: Phase = Phase::new("native_javascript");
pub static NATIVE_FULL: Phase = Phase::new("native_full_emit");
pub static COMPILER_ID: Phase = Phase::new("compiler_identity");
pub static NATIVE_PROBES: Phase = Phase::new("native_probes");
pub const PHASES: [&Phase; 23] = [
    &PARSE,
    &RESOLVE,
    &CHECK,
    &CODEGEN,
    &EMIT,
    &HOST,
    &DISCOVERY,
    &INPUTS,
    &GRAPH,
    &SELECTION,
    &MAPS,
    &CACHE,
    &INVENTORY,
    &OWNERSHIP,
    &PUBLICATION,
    &WRITES,
    &NATIVE_SETUP,
    &NATIVE_DIAGNOSTICS,
    &NATIVE_DECLARATIONS,
    &NATIVE_JAVASCRIPT,
    &NATIVE_FULL,
    &COMPILER_ID,
    &NATIVE_PROBES,
];

pub struct Counter {
    pub name: &'static str,
    value: AtomicU64,
}

impl Counter {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            value: AtomicU64::new(0),
        }
    }

    pub fn add(&self, value: usize) {
        if enabled() {
            self.value.fetch_add(value as u64, Relaxed);
        }
    }

    pub fn add_with(&self, value: impl FnOnce() -> usize) {
        if enabled() {
            self.value.fetch_add(value() as u64, Relaxed);
        }
    }

    pub fn value(&self) -> u64 {
        self.value.load(Relaxed)
    }
}

pub static SOURCE_BYTES: Counter = Counter::new("source_bytes_hashed");
pub static ARTIFACT_BYTES: Counter = Counter::new("artifact_bytes_hashed");
pub static PUBLICATION_BYTES: Counter = Counter::new("publication_bytes_hashed");
pub static COMPILER_BYTES: Counter = Counter::new("compiler_bytes_hashed");
pub static CONTEXT_BYTES: Counter = Counter::new("context_bytes_hashed");
pub static CACHE_PAYLOAD_BYTES: Counter = Counter::new("cache_payload_bytes_hashed");
pub static INVENTORY_ENTRIES: Counter = Counter::new("cache_inventory_entries");
pub static CACHE_ATTEMPTS: Counter = Counter::new("standalone_attempts");
pub static CACHE_ELIGIBLE: Counter = Counter::new("standalone_eligible");
pub static CACHE_HITS: Counter = Counter::new("standalone_hits");
pub static CACHE_CONTEXT_REJECTED: Counter = Counter::new("standalone_context_rejected");
pub static CACHE_SIGNATURE_REJECTED: Counter = Counter::new("standalone_signature_rejected");
pub static CACHE_ARTIFACT_REJECTED: Counter = Counter::new("standalone_artifact_rejected");
pub static CACHE_PARTIAL_REJECTED: Counter = Counter::new("standalone_partial_rejected");
pub static WRITTEN_FILES: Counter = Counter::new("written_files");
pub static WRITTEN_BYTES: Counter = Counter::new("written_bytes");
pub const COUNTERS: [&Counter; 16] = [
    &SOURCE_BYTES,
    &ARTIFACT_BYTES,
    &PUBLICATION_BYTES,
    &COMPILER_BYTES,
    &CONTEXT_BYTES,
    &CACHE_PAYLOAD_BYTES,
    &INVENTORY_ENTRIES,
    &CACHE_ATTEMPTS,
    &CACHE_ELIGIBLE,
    &CACHE_HITS,
    &CACHE_CONTEXT_REJECTED,
    &CACHE_SIGNATURE_REJECTED,
    &CACHE_ARTIFACT_REJECTED,
    &CACHE_PARTIAL_REJECTED,
    &WRITTEN_FILES,
    &WRITTEN_BYTES,
];
