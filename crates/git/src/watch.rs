//! When git can say something else of a folder.

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fs::{Depth, Event, Quiet, Report, Subscription, Watches, without_links};
use notify::EventKind;
use notify::event::ModifyKind;
use parking_lot::Mutex;

use crate::repository::WorkspaceRepository;

/// What the watch of a folder tells of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The files or the repository have changed so that git can say something else.
    Repository,
    /// That, and files that came, went or have another name, also those that git ignores.
    Files,
}

/// By which subscription a report has come.
#[derive(Clone, Copy)]
enum Source {
    Folder,
    /// A folder of git that is not in the folder.
    Git,
    /// A file of the repository that is not in the folder.
    File,
}

/// The watch of one folder and of what git keeps for it elsewhere. Changes that come together are told
/// once, on a thread of the watch: soon after the last one, and at least each half a second while they go
/// on. What comes until the call returns is told after it. It ends when this is dropped.
pub struct Watch {
    cwd: PathBuf,
    watches: Watches,
    news: Arc<News>,
    /// The folder of the repository, without links.
    root: Option<PathBuf>,
    /// The files of the repository outside of the folder that somebody looks at.
    files: Mutex<HashMap<PathBuf, Subscription>>,
    _folders: Vec<Subscription>,
}

impl Watch {
    /// Calls `changed` when something of the `scope` can be another. When the system has not told of some
    /// changes, anything can be.
    ///
    /// # Errors
    ///
    /// Fails when the folder is not there or the system does not watch it.
    pub fn start(
        watches: &Watches,
        cwd: &Path,
        scope: Scope,
        changed: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let repository = WorkspaceRepository::find(cwd).unwrap_or_else(|error| {
            // Who asks for the state gets the error.
            tracing::debug!("the repository of {cwd:?} is not known: {error}");
            None
        });
        let news = Arc::new(News {
            scope,
            git_folders: repository.as_ref().map_or_else(Vec::new, |it| {
                let (own, common) = it.git_folders();
                vec![own, common]
            }),
            joined: Quiet::new(move |()| changed()),
        });
        let folder =
            watches.subscribe(cwd, Depth::All, news.hears(Source::Folder))?;
        let mut folders = vec![folder];
        let outside = repository
            .iter()
            .flat_map(WorkspaceRepository::git_folders_outside);
        for (path, depth) in outside {
            let heard = news.hears(Source::Git);
            folders.extend(or_log(&path, watches.subscribe(&path, depth, heard)));
        }
        Ok(Self {
            cwd: cwd.to_path_buf(),
            watches: watches.clone(),
            news,
            root: repository.map(|it| without_links(&it.root)),
            files: Mutex::default(),
            _folders: folders,
        })
    }

    /// Hears of this file too, when it is in the repository and not in the folder. All such files would be
    /// too many to watch: the repository can be the home folder.
    pub(crate) fn follow(&self, path: &Path) {
        let is_known = path.starts_with(&self.cwd);
        let is_in = |root: &PathBuf| without_links(path).starts_with(root);
        if is_known || !self.root.as_ref().is_some_and(is_in) {
            return;
        }
        let mut files = self.files.lock();
        if !files.contains_key(path) {
            let heard = self.news.hears(Source::File);
            let watch = self.watches.subscribe(path, Depth::Files, heard);
            if let Some(watch) = or_log(path, watch) {
                files.insert(path.to_path_buf(), watch);
            }
        }
    }
}

/// `None` when it cannot be watched, so its changes are not seen.
fn or_log(path: &Path, watch: io::Result<Subscription>) -> Option<Subscription> {
    match watch {
        Ok(watch) => Some(watch),
        // A repository without worktrees has no folder for them.
        Err(error) if error.kind() == ErrorKind::NotFound => {
            tracing::debug!("{path:?} is not watched, it is not there: {error}");
            None
        }
        Err(error) => {
            tracing::warn!(
                "{path:?} could not be watched, its changes are not seen: {error:#}"
            );
            None
        }
    }
}

/// Finds in the reports what is to be told.
struct News {
    scope: Scope,
    /// The folders that git keeps for the workspace: its own, and the one with its branches.
    git_folders: Vec<PathBuf>,
    joined: Quiet<()>,
}

impl News {
    fn hears(self: &Arc<Self>, from: Source) -> impl Fn(Report) + Send + use<> {
        let news = self.clone();
        move |report| {
            if news.is_news(from, &report) {
                news.joined.report(());
            }
        }
    }

    fn is_news(&self, from: Source, report: &Report) -> bool {
        use EventKind::{Create, Modify, Remove};
        let Report::Changed(event) = report else {
            // Anything can be another after what was missed.
            return true;
        };
        let has_moved = matches!(
            event.kind,
            Create(_) | Remove(_) | Modify(ModifyKind::Name(_))
        );
        match (from, self.scope) {
            (Source::File, _) => true,
            (Source::Folder, Scope::Files) if has_moved => true,
            (Source::Folder | Source::Git, _) => self.is_news_of_git(event),
        }
    }

    /// Whether git can say something else of the folder after the event.
    fn is_news_of_git(&self, event: &Event) -> bool {
        // The system can tell of a folder when only something in it is new, and that by far too late.
        let is_of_text = matches!(&event.kind, EventKind::Modify(kind)
            if !matches!(kind, ModifyKind::Name(_)));
        let is_news = |path: &PathBuf| match self.path_in_git_folder(path) {
            Some(inside) => is_told_by(inside) && !(is_of_text && path.is_dir()),
            None => true,
        };
        event.paths.is_empty() || event.paths.iter().any(is_news)
    }

    /// The path from the folder of git that it is in: one of this workspace, or any `.git`, such as that of a
    /// repository in this one.
    fn path_in_git_folder<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        let mut own = self.git_folders.iter();
        own.find_map(|folder| path.strip_prefix(folder).ok())
            .or_else(|| {
                let mut rest = path.iter();
                rest.find(|name| *name == ".git")?;
                Some(rest.as_path())
            })
    }
}

/// What a name in the folder of git means for what git says.
#[derive(Clone, Copy)]
enum Meaning {
    /// It changes with what git says, and so does all in it.
    News,
    /// Nothing in it changes what git says.
    Nothing,
    /// Below it are folders of git, each in a folder with a name that somebody has chosen.
    Repositories,
}

const MEANINGS: [(&str, Meaning); 19] = [
    // What is committed, and what is staged.
    ("HEAD", Meaning::News),
    ("index", Meaning::News),
    ("packed-refs", Meaning::News),
    ("refs", Meaning::News),
    // The settings, and what is ignored.
    ("config", Meaning::News),
    ("info", Meaning::News),
    // What waits for its end.
    ("BISECT_LOG", Meaning::News),
    ("CHERRY_PICK_HEAD", Meaning::News),
    ("MERGE_HEAD", Meaning::News),
    ("REVERT_HEAD", Meaning::News),
    ("rebase-apply", Meaning::News),
    ("rebase-merge", Meaning::News),
    ("sequencer", Meaning::News),
    // Of a worktree: where it is, and that it is not to be removed.
    ("gitdir", Meaning::News),
    ("locked", Meaning::News),
    ("logs", Meaning::Nothing),
    ("objects", Meaning::Nothing),
    ("modules", Meaning::Repositories),
    ("worktrees", Meaning::Repositories),
];

/// Whether a change of `path`, which is from the folder of git, can have git say something else.
fn is_told_by(path: &Path) -> bool {
    // git writes a file under this name first, and then renames it.
    if path.extension().is_some_and(|it| it == "lock") {
        return false;
    }
    let mut names = path.iter();
    let mut is_of_folder = true;
    while let Some(name) = names.next() {
        is_of_folder = false;
        let meaning = MEANINGS.iter().find(|(known, _)| name == *known);
        match meaning.map(|(_, meaning)| meaning) {
            Some(Meaning::News) => return true,
            Some(Meaning::Nothing) => return false,
            Some(Meaning::Repositories) => is_of_folder = names.next().is_some(),
            // Such as a folder in the name of a submodule.
            None => {}
        }
    }
    // The folder of git itself has come or gone.
    is_of_folder
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use notify::event::{CreateKind, RenameMode};

    use super::*;
    use crate::read::state;
    use crate::support::repository;
    use crate::tests::opened;

    /// Far more than it takes on a busy computer.
    const LIMIT: Duration = Duration::from_secs(20);

    /// What would find the news in the reports of a watch of `folder`.
    fn news(folder: &Path, scope: Scope) -> News {
        let (own, shared) = WorkspaceRepository::of(folder).unwrap().git_folders();
        News {
            scope,
            git_folders: vec![own, shared],
            joined: Quiet::new(|()| {}),
        }
    }

    /// A watch of `folder` with what it tells.
    fn watch(folder: &Path) -> (Watch, mpsc::Receiver<()>) {
        let (sender, told) = mpsc::sync_channel(1);
        let changed = move || {
            // One that waits is enough, and after the test nobody listens.
            if sender.try_send(()).is_err() {
                tracing::trace!("nobody waits for it");
            }
        };
        let watches = Watches::new().unwrap();
        let scope = Scope::Repository;
        (
            Watch::start(&watches, folder, scope, changed).unwrap(),
            told,
        )
    }

    #[test]
    fn what_git_keeps_out_of_the_folder_is_watched_too() {
        for it in opened() {
            let found = WorkspaceRepository::find(&it.folder).unwrap().unwrap();
            let (own, shared) = found.git_folders();
            let outside = found.git_folders_outside();
            let what = it.what;
            if it.folder == it.root {
                assert_eq!(outside, [], "{what}: its own watch has all");
                continue;
            }
            for place in [
                (own, Depth::Files),
                (shared.clone(), Depth::Files),
                (shared.join("info"), Depth::Files),
                (shared.join("refs"), Depth::All),
            ] {
                assert!(outside.contains(&place), "{what}: {place:?} {outside:?}");
            }
            // The whole repository can be the home folder.
            let top = without_links(&it.root);
            assert!(outside.iter().all(|(path, _)| *path != top), "{what}");
        }
    }

    #[test]
    fn git_says_something_else_only_after_some_of_its_files() {
        for name in [
            "",
            "HEAD",
            "index",
            "config",
            "packed-refs",
            "info/exclude",
            "refs/heads/main",
            "refs/heads/objects/one",
            "MERGE_HEAD",
            "BISECT_LOG",
            "sequencer/todo",
            "rebase-merge/done",
            "worktrees/one",
            "worktrees/one/HEAD",
            "worktrees/logs/gitdir",
            "worktrees/one/locked",
            "modules/objects/index",
            "modules/libs/one/HEAD",
        ] {
            assert!(is_told_by(Path::new(name)), "{name}");
        }
        for name in [
            "COMMIT_EDITMSG",
            "description",
            "hooks/pre-commit",
            "index.lock",
            "logs/HEAD",
            "logs/refs/heads/main",
            "objects/ab/cdef",
            "objects/pack/index",
            "refs/heads/main.lock",
            "worktrees",
            "worktrees/one/logs/HEAD",
            "modules/one/objects/ab",
        ] {
            assert!(!is_told_by(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_report_is_news_by_where_it_is_and_what_has_happened() {
        let written = EventKind::Modify(ModifyKind::Any);
        let made = EventKind::Create(CreateKind::Any);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
        for it in opened() {
            let news = news(&it.folder, Scope::Repository);
            let (own, shared) = (&news.git_folders[0], &news.git_folders[1]);
            let refs = shared.join("refs/heads");
            for (path, kind, is_news) in [
                (own.join("HEAD"), written, true),
                (own.join("index.lock"), made, false),
                (shared.join("refs/heads/one"), made, true),
                (shared.join("objects/ab"), made, false),
                // That a folder is written says only that something in it is, which has its own report.
                (refs.clone(), written, false),
                (refs, renamed, true),
                (it.root.join("a.txt"), written, true),
                (it.root.join("lib/.git/HEAD"), written, true),
                (it.root.join("lib/.git/objects/ab"), made, false),
            ] {
                let report = Event::new(kind).add_path(path.clone());
                let report = Report::Changed(report);
                let told = news.is_news(Source::Git, &report);
                assert_eq!(told, is_news, "{}: {path:?} {kind:?}", it.what);
            }
        }
    }

    #[test]
    fn who_wants_all_files_hears_also_of_what_git_does_not_mind() {
        let (folder, _repo) = repository(&["a.txt"]);
        let object = folder.path().join(".git/objects/ab");
        let report =
            |kind| Report::Changed(Event::new(kind).add_path(object.clone()));
        let made = report(EventKind::Create(CreateKind::File));
        let written = report(EventKind::Modify(ModifyKind::Any));
        let all = news(folder.path(), Scope::Files);
        assert!(all.is_news(Source::Folder, &made));
        assert!(!all.is_news(Source::Folder, &written));
        let of_git = news(folder.path(), Scope::Repository);
        assert!(!of_git.is_news(Source::Folder, &made));
    }

    /// Anything can be another after them.
    #[test]
    fn changes_that_the_system_has_missed_are_news() {
        let (folder, _repo) = repository(&["a.txt"]);
        let news = news(folder.path(), Scope::Repository);
        for from in [Source::Folder, Source::Git, Source::File] {
            assert!(news.is_news(from, &Report::Missed));
        }
    }

    /// Otherwise each look would bring the next one.
    #[test]
    fn a_look_at_the_state_is_no_change() {
        for it in opened() {
            let (_watch, told) = watch(&it.folder);
            let git = git2::Repository::open(&it.root).unwrap();
            fs::write(git.path().join("HEAD"), "ref: refs/heads/another").unwrap();
            told.recv_timeout(LIMIT).expect(it.what);
            // The system can tell late of what was before, so there may be a few more.
            let is_over = (0..10).any(|_| {
                state(&it.folder).unwrap();
                told.recv_timeout(Duration::from_secs(1)).is_err()
            });
            assert!(is_over, "{}: it goes on and on", it.what);
        }
    }

    /// `git status` writes the index when a file has another time and the same text.
    #[test]
    fn a_look_at_the_state_writes_nothing() {
        let (folder, repo) = repository(&["edited", "touched"]);
        fs::write(folder.path().join("touched"), "touched").unwrap();
        fs::write(folder.path().join("edited"), "another").unwrap();
        // Each file of git with its time and its size.
        let files = || {
            let mut found = Vec::new();
            let mut folders = vec![repo.path().to_path_buf()];
            while let Some(next) = folders.pop() {
                for entry in fs::read_dir(next).unwrap() {
                    let path = entry.unwrap().path();
                    let known = fs::metadata(&path).unwrap();
                    if known.is_dir() {
                        folders.push(path.clone());
                    }
                    found.push((path, known.modified().unwrap(), known.len()));
                }
            }
            found.sort();
            found
        };
        let before = files();
        assert_eq!(state(folder.path()).unwrap().files.len(), 1);
        assert_eq!(files(), before);
    }

    #[test]
    fn a_file_outside_of_the_folder_is_followed_only_in_its_repository() {
        let elsewhere = tempfile::tempdir().unwrap();
        let other = elsewhere.path().join("log");
        fs::write(&other, "").unwrap();
        for it in opened() {
            let (what, folder, root) = (it.what, &it.folder, &it.root);
            let (watch, _told) = watch(folder);
            watch.follow(&other);
            watch.follow(&folder.join("a.txt"));
            assert_eq!(watch.files.lock().len(), 0, "{what}");
            if folder == root {
                continue;
            }
            watch.follow(&root.join("gone.txt"));
            assert_eq!(watch.files.lock().len(), 0, "{what}");
            let (watch, told) = self::watch(folder);
            watch.follow(&root.join("a.txt"));
            // The system can tell late of how the repository was made.
            while told.recv_timeout(Duration::from_secs(1)).is_ok() {}
            fs::write(root.join("a.txt"), "changed").unwrap();
            assert!(told.recv_timeout(LIMIT).is_ok(), "{what}");
        }
    }

    #[test]
    fn a_change_is_told_soon_and_a_flood_a_few_times() {
        let (folder, _repo) = repository(&["a.txt"]);
        let (_watch, told) = watch(folder.path());
        while told.recv_timeout(Duration::from_secs(1)).is_ok() {}
        let write = |name: String| fs::write(folder.path().join(name), "").unwrap();
        write("one".into());
        told.recv_timeout(LIMIT).unwrap();
        while told.recv_timeout(Duration::from_secs(1)).is_ok() {}

        let started = Instant::now();
        for number in 0..200 {
            write(format!("{number}.txt"));
            thread::sleep(Duration::from_millis(5));
        }
        // On a busy computer the writes can have pauses longer than the quiet.
        let halves = started.elapsed().as_millis() / 500;
        let mut count = 0;
        while told.recv_timeout(Duration::from_secs(1)).is_ok() {
            count += 1;
        }
        let most = usize::try_from(halves).unwrap() * 3 + 3;
        assert!((1..=most).contains(&count), "it was told {count} times");
    }
}
