//! An open document as the language servers of its folder are told of it.

use std::io::ErrorKind;
use std::path::PathBuf;

use floem_rope::{Rope, RopeDelta};

use crate::{NotServed, Question, ServedFolders, requests::ServersRpc};

/// Tells the servers of its folder of one open document until it is dropped. When they have ended, as
/// with [`ServedFolders::close`], the next change or question starts others, which get the whole text. Only in
/// a folder that the window works over: elsewhere the document does without them.
pub struct ToldDocument {
    folders: ServedFolders,
    cwd: PathBuf,
    path: PathBuf,
    id: u64,
    text: Rope,
    rev: u64,
    /// `None` for a folder where none can start.
    servers: Option<ServersRpc>,
}

impl ToldDocument {
    /// The file at the whole `path` is open with this text, after the change `rev`. Each opening has an
    /// `id` of its own. A folder that has no servers is no error, the document does without them.
    #[must_use]
    pub fn open(
        folders: ServedFolders,
        cwd: PathBuf,
        path: PathBuf,
        id: u64,
        text: Rope,
        rev: u64,
    ) -> Self {
        let mut document = Self {
            folders,
            cwd,
            path,
            id,
            text,
            rev,
            servers: None,
        };
        document.join();
        document
    }

    /// The text is another one after these edits, by the change `rev`.
    pub fn changed(&mut self, deltas: Vec<RopeDelta>, text: Rope, rev: u64) {
        let before = std::mem::replace(&mut self.text, text.clone());
        self.rev = rev;
        match self.running() {
            Some(servers) => servers.did_change_text_document(
                self.id, &self.path, rev, deltas, before, text,
            ),
            None => self.join(),
        }
    }

    /// The text is on the disk. Nothing starts for that.
    pub fn saved(&self) {
        if let Some(servers) = self.running() {
            servers.did_save_text_document(self.id, &self.path, self.text.clone());
        }
    }

    /// Asks about the text that they were told last.
    pub fn ask(&mut self, question: Question) {
        if self.running().is_none() {
            self.join();
        }
        question.ask(self.running(), &self.text);
    }

    fn running(&self) -> Option<&ServersRpc> {
        self.servers.as_ref().filter(|it| !it.has_ended())
    }

    /// Tells the servers that run now, or start now, of the whole text.
    fn join(&mut self) {
        self.servers = match self.folders.join(&self.cwd) {
            Ok(joined) => joined,
            Err(NotServed::Folder { source, .. })
                if source.kind() == ErrorKind::NotFound =>
            {
                tracing::debug!(cwd = %self.cwd.display(), "a folder that is gone has no servers");
                None
            }
            Err(error) => {
                let error: &dyn std::error::Error = &error;
                tracing::warn!(error, "a document is open without language servers");
                None
            }
        };
        if let Some(servers) = self.running() {
            servers.did_open_document(self.id, &self.path, &self.text, self.rev);
        }
    }
}

impl Drop for ToldDocument {
    fn drop(&mut self) {
        if let Some(servers) = self.running() {
            servers.did_close_document(self.id, &self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crossbeam_channel::{Receiver, Sender, unbounded};
    use process::Environment;

    use super::*;
    use crate::{
        IDLE, LanguageServers, LocalQuestions, PluginSource, Plugins, Running,
        VoltID,
    };

    /// Tells of each text that the servers of a folder are given as a whole.
    #[derive(Clone)]
    struct Heard(Sender<String>);

    impl PluginSource for Heard {
        fn of_folder(&self, _: Option<PathBuf>, _: ServersRpc) -> Box<dyn Plugins> {
            Box::new(self.clone())
        }
    }

    impl Plugins for Heard {
        fn file_opened(&mut self, _: &str, running: &mut Running) {
            let open = running.open_files.iter().map(|(path, open)| {
                let name = path.file_name().unwrap().display();
                format!("{name} {} {}", open.version, open.text)
            });
            let mut open: Vec<_> = open.collect();
            open.sort();
            self.0.send(open.join(", ")).unwrap();
        }
        fn look_for_idle(&mut self, _: &Running) {}
        fn next_end(&self) -> Option<Instant> {
            None
        }
        fn end_idle(&mut self, _: &mut Running) {}
        fn restart(&mut self, _: &mut Running) {}
        fn is_wanted(&self, _: &VoltID) -> bool {
            true
        }
        fn name_of(&self, _: &VoltID) -> Option<String> {
            None
        }
        fn hear(&mut self, _: &mut Running) {}
        fn server_started(&mut self, _: &VoltID) {}
        fn failed(&mut self, _: &VoltID, _: &str) -> bool {
            true
        }
    }

    struct World {
        root: tempfile::TempDir,
        folders: ServedFolders,
        heard: Receiver<String>,
    }

    impl World {
        fn new() -> Self {
            let (sender, heard) = unbounded();
            let plugins = Arc::new(Heard(sender));
            Self {
                root: tempfile::tempdir().unwrap(),
                folders: ServedFolders::new(IDLE, Environment::inherited(), plugins),
                heard,
            }
        }

        fn cwd(&self) -> PathBuf {
            self.root.path().join("a")
        }

        fn open(&self, name: &str) -> ToldDocument {
            let (cwd, path) = (self.cwd(), self.cwd().join(name));
            let text = Rope::from("alpha");
            ToldDocument::open(self.folders.clone(), cwd, path, 1, text, 1)
        }

        fn heard(&self) -> String {
            self.heard.recv_timeout(Duration::from_secs(20)).unwrap()
        }
    }

    /// The text is the user's and is written and saved without servers too.
    #[test]
    fn a_document_in_a_folder_that_is_gone_has_no_servers_until_it_is_back() {
        let world = World::new();
        let mut document = world.open("a.rs");
        document.saved();
        assert!(!world.folders.is_running(&world.cwd()));

        fs::create_dir(world.cwd()).unwrap();
        document.changed(Vec::new(), "beta".into(), 2);
        assert_eq!(world.heard(), "a.rs 2 beta");
    }

    #[test]
    fn servers_that_start_after_others_have_ended_get_the_whole_texts() {
        let world = World::new();
        fs::create_dir(world.cwd()).unwrap();
        let (mut a, mut b) = (world.open("a.rs"), world.open("b.rs"));
        assert_eq!(world.heard(), "a.rs 1 alpha");
        assert_eq!(world.heard(), "a.rs 1 alpha, b.rs 1 alpha");

        world.folders.close(&world.cwd());
        // Nothing is started for what they need not know.
        a.saved();
        assert!(!world.folders.is_running(&world.cwd()));
        a.changed(Vec::new(), "beta".into(), 2);
        assert_eq!(world.heard(), "a.rs 2 beta");

        // The other one is not edited, only asked about.
        let (question, asked) = unbounded();
        let path = world.cwd().join("b.rs");
        let questions = LocalQuestions::new(world.cwd(), path, move |it| {
            question.send(it).unwrap();
            Ok(())
        });
        let _answer = questions.hints().unwrap();
        b.ask(asked.recv().unwrap());
        assert_eq!(world.heard(), "a.rs 2 beta, b.rs 1 alpha");
    }

    /// As when Claude changes the files of a workspace where the user is not.
    #[test]
    fn a_document_out_of_sight_starts_no_servers_and_gets_them_in_sight() {
        let world = World::new();
        fs::create_dir(world.cwd()).unwrap();
        world.folders.show(&[world.cwd()]);
        let mut document = world.open("a.rs");
        assert_eq!(world.heard(), "a.rs 1 alpha");
        world.folders.show(&[]);
        world.folders.close(&world.cwd());
        document.changed(Vec::new(), "beta".into(), 2);

        let (question, asked) = unbounded();
        let path = world.cwd().join("a.rs");
        let questions = LocalQuestions::new(world.cwd(), path, move |it| {
            question.send(it).unwrap();
            Ok(())
        });
        let _answer = questions.abilities().unwrap();
        document.ask(asked.recv().unwrap());
        assert!(!world.folders.is_running(&world.cwd()));

        world.folders.show(&[world.cwd()]);
        let _answer = questions.abilities().unwrap();
        document.ask(asked.recv().unwrap());
        assert_eq!(world.heard(), "a.rs 2 beta");
    }
}
