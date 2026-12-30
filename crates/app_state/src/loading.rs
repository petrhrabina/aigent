//! The calls of the backend in the background.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use diagnostics::{BACKEND, Call, Failure, SLOW};
use domain::{Backend, BackendError, BackendEvent, ErrorKind, Result};
use gpui_kit::{AppContext, Context, Task};
use loadable::causes;

use crate::data::{Loadable, TabKind};
use crate::{AppState, NoticeLevel, update};

/// Calls the backend and writes down what was called, how long it took and how it ended. `is_quiet`
/// leaves the success out, for repeated reads that would flood the log.
///
/// # Errors
///
/// Whatever `call` has failed with.
pub fn observe<T>(
    backend: &dyn Backend,
    operation: &'static str,
    params: &str,
    is_quiet: bool,
    call: impl FnOnce(&dyn Backend) -> Result<T>,
) -> Result<T> {
    observe_within(SLOW, backend, operation, params, is_quiet, call)
}

/// A call that takes longer than `limit` is written down as a slow one.
pub(crate) fn observe_within<T>(
    limit: Duration,
    backend: &dyn Backend,
    operation: &'static str,
    params: &str,
    is_quiet: bool,
    call: impl FnOnce(&dyn Backend) -> Result<T>,
) -> Result<T> {
    let call_of = Call {
        is_quiet,
        limit,
        ..Call::new(backend.name(), operation, params)
    };
    call_of.observe(|| call(backend))
}

impl AppState {
    /// Loads again what the event says is another now. Only what somebody has in sight, the rest is
    /// loaded when it is shown.
    pub(crate) fn on_event(&mut self, event: BackendEvent, cx: &mut Context<Self>) {
        match event {
            // Of a folder that the tools do not work over. When they are switched to it,
            // everything is loaded anew.
            BackendEvent::Diagnostics(told) => self.on_diagnostics(told, cx),
            BackendEvent::ServerWork { cwd, id, work } => {
                self.on_server_work(cwd, id, work, cx);
            }
            BackendEvent::ServerFailed { name, why, .. } => {
                Self::on_server_failed(&name, &why, cx);
            }
            BackendEvent::DocumentOutOfStep { cwd, path } => {
                if let Some(document) = self.document(cwd, path) {
                    document.update(cx, document::Document::resend);
                }
            }
            BackendEvent::ServersChanged { cwd } => {
                for document in self.documents_in(&cwd) {
                    document.update(cx, document::Document::look_for_servers);
                }
            }
            BackendEvent::ServersKnowMore { cwd } => {
                for document in self.documents_in(&cwd) {
                    document.update(cx, document::Document::servers_know_more);
                }
            }
            BackendEvent::EditAsked { cwd, id, edit } => {
                self.on_edit_asked(cwd, id, edit, cx);
            }
            BackendEvent::DocumentFileChanged { cwd, path } => {
                if let Some(document) = self.document(cwd, path) {
                    document.update(cx, document::Document::read_disk);
                }
            }
        }
    }

    /// Loads the contents of the selected tab of a file or a diff.
    pub(crate) fn load_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            return;
        };
        match tab.kind {
            TabKind::File => {
                self.open_document(tab, cx);
                self.look_at_changes(cx);
            }
            TabKind::Diff | TabKind::Edit(_) => self.load_diff(&tab, cx),
            TabKind::Workflow(number) => {
                self.look_at_draft(number, cx);
            }
        }
    }

    /// Starts a call in the background and hands its result back to the main thread. What the
    /// backend does not offer is not asked for, `done` gets that error at once.
    pub(crate) fn loadable<T>(
        &mut self,
        operation: &str,
        result: Result<T>,
        cx: &mut Context<Self>,
    ) -> Loadable<T> {
        match result {
            Ok(value) => Loadable::Ready(value),
            Err(error) => {
                // That something is not offered is no news for the user.
                if error.kind != ErrorKind::NotOffered {
                    self.report(&format!("Cannot load: {operation}"), &error, cx);
                }
                Loadable::Failed(error)
            }
        }
    }

    /// One thing that is missing in a list.
    pub(crate) fn report_once(
        &mut self,
        operation: &str,
        problem: &dyn Failure,
        cx: &mut Context<Self>,
    ) {
        let message = problem.to_string();
        let key = format!("{operation}: {message}: {:?}", causes(problem));
        if self.known_problems.insert(key) {
            let cause = problem as &(dyn Error + 'static);
            tracing::warn!(target: BACKEND, error = cause, "{operation} are not complete");
            let title = format!("Not complete: {operation}");
            Self::show(NoticeLevel::Warning, &title, message, cx);
        }
    }

    /// Makes a change and returns its result, so that a form can show it too. Unlike a load,
    /// nothing cancels a change that is under way.
    pub(crate) fn change<T: Clone + Send + 'static>(
        &mut self,
        title: &'static str,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Backend) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T>> {
        self.change_within(SLOW, title, operation, params, call, done, cx)
    }

    /// A change that may take as long as `limit`, such as one with the hooks of a repository.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub(crate) fn change_within<T: Clone + Send + 'static>(
        &mut self,
        limit: Duration,
        title: &'static str,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Backend) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T>> {
        let backend: Arc<dyn Backend> = self.backend.clone();
        let (sender, receiver) = futures::channel::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let backend = backend.as_ref();
                    observe_within(limit, backend, operation, &params, false, call)
                })
                .await;
            update(&this, cx, |this, cx| {
                match result.clone() {
                    Ok(value) => done(this, value, cx),
                    Err(error) => this.report(title, &error, cx),
                }
                this.changed(cx);
            });
            // Who does not wait for the result has dropped the receiver. That is no error.
            if sender.send(result).is_err() {
                tracing::trace!("nobody waits for the result of {operation}");
            }
        })
        .detach();

        cx.background_spawn(async move {
            receiver.await.unwrap_or_else(|canceled| {
                Err(BackendError::failed("The change was interrupted", canceled))
            })
        })
    }
}
