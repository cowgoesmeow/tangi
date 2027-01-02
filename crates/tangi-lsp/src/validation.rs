//! Publish source diagnostics immediately. Check generated output independently
//! after typing pauses, without competing for the foreground compiler lock.
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::time::{Instant, sleep_until};
use tower_lsp::lsp_types::{DiagnosticSeverity, Url};

use super::{AnalysisRequests, Input, Inputs, TangiLsp, code_actions};

#[derive(Default)]
pub(super) struct Queue {
    pending: HashMap<Url, Job>,
    running: bool,
}

const QUIET: Duration = Duration::from_millis(180);

struct Job {
    owner: Weak<AnalysisRequests>,
    request: u64,
    due: Instant,
    publications: usize,
    deadline: Instant,
}

impl Job {
    fn current<'a>(&self, state: &'a Inputs, uri: &Url) -> Option<&'a Input> {
        let input = state.open.get(uri)?;
        // A watched dependency can change without advancing the document
        // version. Also reject the gap before its cascade gets a request ID.
        (self.owner.as_ptr() == Arc::as_ptr(&input.requests)
            && self.request == input.requests.requested.load(Relaxed)
            && !state.pending.contains_key(uri))
        .then_some(input)
    }
}

impl TangiLsp {
    pub(super) fn schedule_validation(
        &self,
        state: &mut Inputs,
        uri: &Url,
        input: &Input,
        request: u64,
    ) {
        let queue = &mut state.validation;
        let now = Instant::now();
        let due = now + QUIET;
        let job = Job {
            owner: Arc::downgrade(&input.requests),
            request,
            due,
            publications: input.project.publications.load(Relaxed),
            deadline: now + Duration::from_secs(5),
        };
        if let Some(previous) = queue.pending.get_mut(uri) {
            *previous = job;
            return;
        }
        queue.pending.insert(uri.clone(), job);
        if queue.running {
            return;
        }
        queue.running = true;
        let inputs = self.inputs.clone();
        let documents = self.documents.clone();
        let client = self.client.clone();
        let shutdown = self.shutdown.clone();
        tokio::spawn(async move {
            let mut next = due;
            loop {
                sleep_until(next).await;
                let batch = {
                    let mut state = inputs.lock().await;
                    let queue = &mut state.validation;
                    if queue.pending.is_empty() || shutdown.get().is_some() {
                        queue.running = false;
                        return;
                    }
                    std::mem::take(&mut queue.pending)
                };
                for (uri, mut job) in batch {
                    let (source, version, cancelled, requests, overlays) = {
                        let mut state = inputs.lock().await;
                        let Some(input) = job.current(&state, &uri) else {
                            continue;
                        };
                        // Opening a project or applying a workspace edit can
                        // publish many different files in one burst. Don't
                        // launch a second checker while that project is busy.
                        // Bound the delay for a stable file in an active root.
                        let publications = input.project.publications.load(Relaxed);
                        if publications != job.publications {
                            job.publications = publications;
                            job.due = (Instant::now() + QUIET).min(job.deadline);
                        }
                        if job.due > Instant::now() {
                            state.validation.pending.entry(uri).or_insert(job);
                            continue;
                        }
                        // Don't keep the project's export index or foreground
                        // compiler alive after the last buffer closes.
                        (
                            input.source.clone(),
                            input.version,
                            input.cancelled.subscribe(),
                            input.requests.clone(),
                            state.overlays.clone(),
                        )
                    };
                    let path = uri.clone();
                    let request = job.request;
                    let result = tokio::task::spawn_blocking(move || {
                        Self::analyse_document(
                            &mut None,
                            &overlays,
                            &path,
                            &source,
                            version,
                            || *cancelled.borrow() || requests.requested.load(Relaxed) != request,
                        )
                        .map(|(_, diagnostics)| diagnostics)
                    })
                    .await;
                    let Ok(Some(diagnostics)) = result else {
                        continue;
                    };
                    if !diagnostics
                        .iter()
                        .any(|d| d.severity == Some(DiagnosticSeverity::ERROR))
                    {
                        continue;
                    }
                    let state = inputs.lock().await;
                    let Some(current) = job.current(&state, &uri) else {
                        continue;
                    };
                    if let Some(document) = documents.write().await.get_mut(&uri) {
                        document.action_diagnostics = code_actions::diagnostic_keys(&diagnostics);
                    }
                    client
                        .publish_diagnostics(uri, diagnostics, Some(current.version))
                        .await;
                }
                let mut state = inputs.lock().await;
                let queue = &mut state.validation;
                let Some(due) = queue.pending.values().map(|job| job.due).min() else {
                    queue.running = false;
                    return;
                };
                next = due;
            }
        });
    }
}
