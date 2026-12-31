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
        let event = match report {
            Report::Changed(event) => event,
            Report::Missed => return true,
        };
        match from {
            Source::File => true,
            Source::Git => self.is_news_of_git(event),
            Source::Folder => {
                let is_of_files = matches!(
                    event.kind,
                    EventKind::Create(_)
                        | EventKind::Remove(_)
                        | EventKind::Modify(ModifyKind::Name(_))
                );
                (self.scope == Scope::Files && is_of_files)
                    || self.is_news_of_git(event)
            }
        }
    }

    /// Whether git can say something else after `event`, in its folder or out of it.
    fn is_news_of_git(&self, event: &Event) -> bool {
        let is_written = matches!(event.kind, EventKind::Modify(ref kind)
            if !matches!(kind, ModifyKind::Name(_)));
        event.paths.is_empty()
            || event.paths.iter().any(|path| {
                let known = self
                    .git_folders
                    .iter()
                    .find_map(|folder| path.strip_prefix(folder).ok());
                let Some(inside) = known.or_else(|| {
                    let mut parts = path.components();
                    parts
                        .any(|part| part.as_os_str() == ".git")
                        .then_some(parts.as_path())
                }) else {
                    return true;
                };
                // A watcher can tell of a folder too when something in it is new, and that can be late.
                is_news_in_git_folder(inside) && !(is_written && path.is_dir())
            })
    }
}

/// Whether git can say something else once `path` in its folder is another: not for its objects,
/// logs and lock files.
fn is_news_in_git_folder(path: &Path) -> bool {
    if path
        .extension()
        .is_some_and(|extension| extension == "lock")
    {
        return false;
    }
    let mut above = None;
    for part in path.iter().filter_map(|part| part.to_str()) {
        // The folders in these two have names from outside git.
        let is_gits = !matches!(above, Some("modules" | "worktrees"));
        match part {
            "refs" | "info" | "rebase-merge" | "rebase-apply" if is_gits => {
                return true;
            }
            "objects" | "logs" if is_gits => return false,
            _ => above = Some(part),
        }
    }
    above.is_none_or(|name| {
        // The last two are of a worktree.
        name.ends_with("HEAD")
            || matches!(
                name,
                "index" | "packed-refs" | "config" | "locked" | "gitdir"
            )
    })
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

    fn news(folder: &Path, scope: Scope) -> News {
        let repository = WorkspaceRepository::find(folder).unwrap().unwrap();
        let (own, common) = repository.git_folders();
        News {
            scope,
            git_folders: vec![own, common],
            joined: Quiet::new(|()| {}),
        }
    }

    /// A watch of the folder and what it tells.
    fn watch(folder: &Path) -> (Watch, mpsc::Receiver<()>) {
        let (sender, told) = mpsc::channel();
        let watches = Watches::new().unwrap();
        let changed = move || {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the watch goes on for a moment after the test has ended"
            )]
            let _ = sender.send(());
        };
        let watch = Watch::start(&watches, folder, Scope::Repository, changed);
        (watch.unwrap(), told)
    }

    #[test]
    fn the_folders_of_git_are_watched_where_the_workspaces_watch_ends() {
        for (what, folder, root, _held) in opened() {
            let real = |path: PathBuf| path.canonicalize().unwrap();
            let repo = git2::Repository::open(&root).unwrap();
            let watched = WorkspaceRepository::find(&folder).unwrap().unwrap();
            let watched = watched.git_folders_outside();
            let is_inside = what == "the root";
            for (path, depth) in [
                (repo.path().to_path_buf(), Depth::Files),
                (repo.commondir().to_path_buf(), Depth::Files),
                (repo.commondir().join("refs"), Depth::All),
                (repo.commondir().join("info"), Depth::Files),
            ] {
                let is_watched = watched.contains(&(real(path), depth));
                assert_eq!(is_watched, !is_inside, "{what}: {watched:?}");
            }
            let root = real(root);
            assert!(watched.iter().all(|(path, _)| *path != root), "{what}");
        }
    }

    #[test]
    fn only_what_says_something_new_of_git_is_news() {
        let data = EventKind::Modify(ModifyKind::Any);
        let made = EventKind::Create(CreateKind::Any);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::To));
        for (what, folder, root, _held) in opened() {
            let repo = git2::Repository::open(&root).unwrap();
            let is_inside = what == "the root";
            let from = if is_inside {
                Source::Folder
            } else {
                Source::Git
            };
            let news = news(&folder, Scope::Repository);
            let is_told = |path: &Path, kind| {
                let event = Event::new(kind).add_path(path.to_path_buf());
                news.is_news(from, &Report::Changed(event))
            };
            // The events of the workspace's own watch name the path it was opened by.
            let named = |path: &Path| {
                let path = path.canonicalize().unwrap();
                match path.strip_prefix(root.canonicalize().unwrap()) {
                    Ok(rest) if is_inside => root.join(rest),
                    _ => path,
                }
            };
            let (own, common) = (named(repo.path()), named(repo.commondir()));
            for (git, name) in [
                (&own, "HEAD"),
                (&own, "index"),
                (&own, "MERGE_HEAD"),
                (&own, "rebase-merge/done"),
                (&common, "packed-refs"),
                (&common, "config"),
                (&common, "info/exclude"),
                (&common, "refs/heads/objects/new"),
                (&common, "modules/logs/HEAD"),
                (&common, "worktrees/other/HEAD"),
                (&common, "worktrees/other/locked"),
            ] {
                assert!(is_told(&git.join(name), data), "{what}: {name}");
            }
            assert!(is_told(&common.join("refs/heads"), renamed), "{what}");
            for (git, name) in [
                (&common, "objects"),
                (&common, "objects/ab"),
                (&common, "objects/pack/index"),
                (&common, "refs"),
                (&common, "refs/heads"),
                (&common, "logs/refs/heads/main"),
                (&common, "refs/heads/main.lock"),
                (&own, ""),
                (&own, "logs/HEAD"),
                (&own, "index.lock"),
                (&own, "COMMIT_EDITMSG"),
            ] {
                assert!(!is_told(&git.join(name), data), "{what}: {name}");
                if !name.starts_with("refs/heads") && !name.is_empty() {
                    let is_told = is_told(&git.join(name), made);
                    assert_eq!(is_told, name == "refs", "{what}: {name}");
                }
            }
        }
    }

    #[test]
    fn a_new_file_of_git_is_news_for_who_wants_all_files() {
        let (folder, _repo) = repository(&["a.txt"]);
        let path = folder.path().join(".git/objects/ab");
        let made = Event::new(EventKind::Create(CreateKind::Any)).add_path(path);
        let made = Report::Changed(made);
        for (scope, is_told) in [(Scope::Repository, false), (Scope::Files, true)] {
            let news = news(folder.path(), scope);
            assert_eq!(news.is_news(Source::Folder, &made), is_told, "{scope:?}");
        }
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

    #[test]
    fn a_look_at_git_brings_no_other() {
        for (what, folder, _, _held) in opened() {
            let (_watch, told) = watch(&folder);
            let repo = git2::Repository::discover(&folder).unwrap();
            thread::sleep(Duration::from_millis(300));
            fs::write(repo.path().join("HEAD"), "ref: refs/heads/other\n").unwrap();
            assert!(told.recv_timeout(LIMIT).is_ok(), "{what}: HEAD changed");
            let end = Instant::now() + LIMIT;
            let is_at_rest = std::iter::from_fn(|| {
                state(&folder).unwrap();
                (Instant::now() < end).then(|| told.recv_timeout(LIMIT / 10))
            })
            .any(|it| it.is_err());
            assert!(is_at_rest, "{what}: it looks again and again");
        }
    }

    #[test]
    fn a_look_at_git_writes_nothing_in_its_folder() {
        let (folder, repo) = repository(&["a.txt", "b.txt"]);
        // The index holds a time for b.txt that no longer fits, which `git status` writes anew.
        fs::write(folder.path().join("b.txt"), "b.txt").unwrap();
        fs::write(folder.path().join("a.txt"), "changed").unwrap();
        thread::sleep(Duration::from_millis(300));
        let (sender, heard) = mpsc::channel();
        let watches = Watches::new().unwrap();
        let _watched = watches
            .subscribe(repo.path(), Depth::All, move |report| {
                if let Report::Changed(event) = report {
                    #[expect(
                        clippy::let_underscore_must_use,
                        reason = "the watch goes on for a moment after the test has ended"
                    )]
                    let _ = sender.send(event);
                }
            })
            .unwrap();
        // What was written before can be told of late, so not the first look has to be silent.
        let mut told = Vec::new();
        let is_silent = (0..5).any(|look| {
            state(folder.path()).unwrap();
            let before = told.len();
            while let Ok(event) = heard.recv_timeout(Duration::from_secs(1)) {
                told.push((look, event));
            }
            told.len() == before
        });
        assert!(is_silent, "each look is told of: {told:#?}");
        fs::write(repo.path().join("written"), "").unwrap();
        assert!(heard.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    #[test]
    fn a_file_outside_of_the_folder_is_followed_only_in_its_repository() {
        let elsewhere = tempfile::tempdir().unwrap();
        let other = elsewhere.path().join("log");
        fs::write(&other, "").unwrap();
        for (what, folder, root, _held) in opened() {
            let (watch, _told) = watch(&folder);
            watch.follow(&other);
            watch.follow(&folder.join("a.txt"));
            assert_eq!(watch.files.lock().len(), 0, "{what}");
            if what == "the root" {
                continue;
            }
            watch.follow(&root.join("gone.txt"));
            assert_eq!(watch.files.lock().len(), 0, "{what}");
            let (watch, told) = self::watch(&folder);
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
