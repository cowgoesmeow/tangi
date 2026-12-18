//! Opt-in counters for a single CLI invocation, including its worker threads.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn enable() {
    ENABLED.store(true, Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

pub struct Phase {
    pub name: &'static str,
    nanos: AtomicU64,
}

impl Phase {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            nanos: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn start(&self) -> Option<Span<'_>> {
        enabled().then(|| Span(self, Instant::now()))
    }

    pub fn milliseconds(&self) -> f64 {
        std::time::Duration::from_nanos(self.nanos.load(Relaxed)).as_secs_f64() * 1000.0
    }
}

pub struct Span<'a>(&'a Phase, Instant);

impl Drop for Span<'_> {
    fn drop(&mut self) {
        let nanos = u64::try_from(self.1.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.0.nanos.fetch_add(nanos, Relaxed);
    }
}

pub static PARSE: Phase = Phase::new("parse");
pub static RESOLVE: Phase = Phase::new("resolve");
pub static CHECK: Phase = Phase::new("check");
pub static CODEGEN: Phase = Phase::new("codegen");
pub static EMIT: Phase = Phase::new("emit");
pub static HOST: Phase = Phase::new("host");
pub const PHASES: [&Phase; 6] = [&PARSE, &RESOLVE, &CHECK, &CODEGEN, &EMIT, &HOST];
