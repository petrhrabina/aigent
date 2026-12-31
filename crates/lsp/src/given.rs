use std::collections::HashSet;

use lsp_types::{
    ProgressParams, ProgressParamsValue, ProgressToken, PublishDiagnosticsParams,
    Url, WorkDoneProgress, WorkDoneProgressEnd,
};
use rpc::{core::CoreRpcHandler, plugin::PluginId};

/// What plugins and their servers have given that stays until they take it back, kept apart for
/// each, so that one that ends takes its own along.
pub(crate) struct Given {
    core_rpc: CoreRpcHandler,
    /// The files that each has diagnostics of.
    diagnostics: HashSet<(PluginId, Url)>,
    progress: HashSet<(PluginId, ProgressToken)>,
    ended: HashSet<PluginId>,
}

impl Given {
    pub(crate) fn new(core_rpc: CoreRpcHandler) -> Self {
        Self {
            core_rpc,
            diagnostics: HashSet::new(),
            progress: HashSet::new(),
            ended: HashSet::new(),
        }
    }

    /// Takes the place of what `plugin` has published for the file before.
    pub(crate) fn publish(
        &mut self,
        plugin: PluginId,
        diagnostics: PublishDiagnosticsParams,
    ) {
        if self.ended.contains(&plugin) {
            return;
        }
        let file = (plugin, diagnostics.uri.clone());
        if diagnostics.diagnostics.is_empty() {
            self.diagnostics.remove(&file)
        } else {
            self.diagnostics.insert(file)
        };
        self.core_rpc.publish_diagnostics(plugin, diagnostics);
    }

    pub(crate) fn progress(&mut self, plugin: PluginId, progress: ProgressParams) {
        if self.ended.contains(&plugin) {
            return;
        }
        let ProgressParamsValue::WorkDone(value) = &progress.value;
        let key = (plugin, progress.token.clone());
        match value {
            WorkDoneProgress::Begin(_) => self.progress.insert(key),
            WorkDoneProgress::Report(_) => false,
            WorkDoneProgress::End(_) => self.progress.remove(&key),
        };
        self.core_rpc.work_done_progress(plugin, progress);
    }

    /// Takes back all that `plugin` has given, and takes nothing more from it.
    pub(crate) fn take_back(&mut self, plugin: PluginId) {
        self.ended.insert(plugin);
        let of_plugin: Vec<_> =
            self.progress.extract_if(|(of, _)| *of == plugin).collect();
        for (_, token) in of_plugin {
            let end = WorkDoneProgress::End(WorkDoneProgressEnd { message: None });
            let value = ProgressParamsValue::WorkDone(end);
            let progress = ProgressParams { token, value };
            self.core_rpc.work_done_progress(plugin, progress);
        }
        let files = self.diagnostics.extract_if(|(of, _)| *of == plugin);
        for (_, uri) in files {
            let none = PublishDiagnosticsParams::new(uri, Vec::new(), None);
            self.core_rpc.publish_diagnostics(plugin, none);
        }
    }
}

#[cfg(test)]
mod tests {
    use lsp_types::{
        Diagnostic, ProgressParamsValue, ProgressToken, PublishDiagnosticsParams,
        Range, Url, WorkDoneProgress,
    };
    use rpc::{
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        plugin::PluginId,
    };
    use serde_json::json;

    use super::Given;

    const ONE: PluginId = PluginId(1);
    const TWO: PluginId = PluginId(2);

    fn publish(given: &mut Given, plugin: PluginId, file: &str, errors: &[&str]) {
        let errors = errors.iter().map(|error| {
            Diagnostic::new_simple(Range::default(), error.to_string())
        });
        let uri = Url::parse(&format!("file:///C:/{file}")).unwrap();
        given.publish(
            plugin,
            PublishDiagnosticsParams::new(uri, errors.collect(), None),
        );
    }

    /// The files told of since the last time, each with its server and the errors of that.
    fn told(core_rpc: &CoreRpcHandler) -> Vec<(PluginId, String, Vec<String>)> {
        let mut told: Vec<_> = core_rpc
            .rx()
            .try_iter()
            .filter_map(|rpc| match rpc {
                CoreRpc::Notification(notification) => match *notification {
                    CoreNotification::PublishDiagnostics {
                        server,
                        diagnostics,
                    } => {
                        let file = diagnostics.uri.path_segments()?.next_back()?;
                        let errors = diagnostics.diagnostics.iter();
                        Some((
                            server,
                            file.to_string(),
                            errors.map(|error| error.message.clone()).collect(),
                        ))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        told.sort_by_key(|(server, file, _)| (server.0, file.clone()));
        told
    }

    fn file(
        server: PluginId,
        name: &str,
        errors: &[&str],
    ) -> (PluginId, String, Vec<String>) {
        let errors = errors.iter().map(std::string::ToString::to_string);
        (server, name.to_string(), errors.collect())
    }

    /// Each list speaks of the text at a version of its own, so they cannot be put together here.
    #[test]
    fn the_list_of_each_server_is_told_as_its_own() {
        let core_rpc = CoreRpcHandler::new();
        let mut given = Given::new(core_rpc.clone());
        publish(&mut given, ONE, "a.rs", &["type", "borrow"]);
        publish(&mut given, TWO, "a.rs", &["spelling"]);
        assert_eq!(
            told(&core_rpc),
            [
                file(ONE, "a.rs", &["type", "borrow"]),
                file(TWO, "a.rs", &["spelling"]),
            ]
        );
        publish(&mut given, ONE, "a.rs", &[]);
        assert_eq!(told(&core_rpc), [file(ONE, "a.rs", &[])]);
    }

    #[test]
    fn one_that_ends_takes_its_own_along_and_gives_no_more() {
        let core_rpc = CoreRpcHandler::new();
        let mut given = Given::new(core_rpc.clone());
        publish(&mut given, ONE, "a.rs", &["type"]);
        publish(&mut given, TWO, "a.rs", &["spelling"]);
        publish(&mut given, ONE, "b.rs", &["type"]);
        publish(&mut given, TWO, "c.rs", &["spelling"]);
        told(&core_rpc);
        given.take_back(ONE);
        assert_eq!(
            told(&core_rpc),
            [file(ONE, "a.rs", &[]), file(ONE, "b.rs", &[])],
            "what the other one knows stays"
        );
        // What was on its way when it ended.
        publish(&mut given, ONE, "a.rs", &["type"]);
        assert_eq!(told(&core_rpc), []);
        given.take_back(ONE);
        assert_eq!(told(&core_rpc), [], "once");
    }

    #[test]
    fn what_one_that_ends_was_at_is_done() {
        let core_rpc = CoreRpcHandler::new();
        let mut given = Given::new(core_rpc.clone());
        let begin = |given: &mut Given, plugin, token: &str| {
            let value = json!({ "kind": "begin", "title": "Indexing" });
            let progress = json!({ "token": token, "value": value });
            given.progress(plugin, serde_json::from_value(progress).unwrap());
        };
        // Each token, and whether it has begun.
        let told = || -> Vec<(ProgressToken, bool)> {
            let of = |rpc| match rpc {
                CoreRpc::Notification(notification) => match *notification {
                    CoreNotification::WorkDoneProgress { progress, .. } => {
                        let ProgressParamsValue::WorkDone(value) = progress.value;
                        let begins = matches!(value, WorkDoneProgress::Begin(_));
                        Some((progress.token, begins))
                    }
                    _ => None,
                },
                _ => None,
            };
            core_rpc.rx().try_iter().filter_map(of).collect()
        };
        let token = |token: &str| ProgressToken::String(token.to_string());
        begin(&mut given, ONE, "one");
        begin(&mut given, TWO, "two");
        assert_eq!(told(), [(token("one"), true), (token("two"), true)]);
        given.take_back(ONE);
        assert_eq!(told(), [(token("one"), false)]);
        // What was on its way when it ended.
        begin(&mut given, ONE, "late");
        assert_eq!(told(), []);
    }
}
