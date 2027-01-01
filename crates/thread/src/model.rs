//! A thread, and the rule that says where each is shown.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use project::ProjectId;
use transcript::Item;
use workspace::{Workspace, WorkspaceId};
use worktree::{Worktree, WorktreeId};

use crate::{Chat, Error};

db::id! {
    /// Of a thread, the same as of its conversation in Claude Code.
    ThreadId
}

db::id! {
    /// Of a profile.
    ProfileId
}

/// A profile of Claude Code: an account, settings and threads of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// Its id.
    pub id: ProfileId,
    /// The folder of its settings, as short as it can be told.
    pub name: String,
}

/// A conversation with Claude Code, as the list knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    /// Its id.
    pub id: ThreadId,
    /// The account it is of.
    pub profile: ProfileId,
    /// Mostly the first message in it.
    pub title: String,
    /// The folder the thread runs in.
    pub cwd: PathBuf,
    /// The link the application keeps, for threads of a project outside of its worktrees.
    pub project: Option<ProjectId>,
    /// What its Claude does.
    pub status: ThreadStatus,
    /// When it was made. The tabs are in this order, the last message does not change it.
    pub created: SystemTime,
    /// When something was last said in it.
    pub modified: SystemTime,
    /// It is put away.
    pub archived: bool,
    /// It finished or failed while the user was not looking at it.
    pub unread: bool,
}

/// What the Claude of a thread does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadStatus {
    /// Nothing, it waits for a message.
    Idle,
    /// It answers.
    Working,
    /// Waits for an answer of the user.
    Waiting,
    /// The last answer has ended with an error.
    Failed,
}

/// What the user should know of some threads, the more serious the greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Attention {
    /// One has finished while the user was not looking at it.
    Done,
    /// Claude works in one.
    Working,
    /// One waits for an answer of the user.
    Waiting,
    /// The last answer in one has ended with an error.
    Failed,
}

/// A thread with its conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadDetail {
    /// As the list knows it.
    pub thread: Thread,
    /// What was said and done, the oldest first.
    pub items: Vec<Arc<Item>>,
    /// `None` when the thread can only be read.
    pub chat: Option<Chat>,
    /// The message that was being written and was not sent.
    pub draft: String,
}

/// Where a thread is shown, always in exactly one place.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Belongs to no project.
    Workspace,
    /// Belongs to a project, but runs outside of its worktrees.
    Project(ProjectId),
    /// The worktree need not belong to a project.
    Worktree(Option<ProjectId>, WorktreeId),
}

impl Place {
    /// That of the thread, by whichever way.
    #[must_use]
    pub fn project(&self) -> Option<&ProjectId> {
        match self {
            Self::Workspace => None,
            Self::Project(project) => Some(project),
            Self::Worktree(project, _) => project.as_ref(),
        }
    }
}

/// A title from the user without the spaces around it.
///
/// # Errors
///
/// [`Error::NoName`] when nothing is left of it.
pub fn checked_title(title: &str) -> Result<&str, Error> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Error::NoName);
    }
    Ok(title)
}

/// The closest of the folders that `cwd` is in, or that it is itself.
pub fn closest<'a, T>(
    cwd: &Path,
    folders: impl IntoIterator<Item = &'a T>,
    folder: impl Fn(&T) -> &Path,
) -> Option<&'a T> {
    let around = folders.into_iter().filter(|it| cwd.starts_with(folder(it)));
    around.max_by_key(|it| folder(it).components().count())
}

/// The workspace whose tab has the threads of this folder: that of the open worktree that the folder is in, and
/// else the repository, `owner`. So each thread of a repository is in exactly one of its workspaces, whichever
/// of them are open.
#[must_use]
pub fn home<'a>(
    cwd: &Path,
    owner: &'a WorkspaceId,
    workspaces: &'a [Workspace],
) -> &'a WorkspaceId {
    let worktrees = workspaces.iter();
    let worktrees = worktrees.filter(|it| it.is_worktree() && it.owner() == owner);
    closest(cwd, worktrees, |it| &it.cwd).map_or(owner, |it| &it.id)
}

/// `cwd` decides. The link to a project is used only when the folder belongs to no worktree.
#[must_use]
pub fn place(thread: &Thread, worktrees: &[Worktree]) -> Place {
    let worktree = closest(&thread.cwd, worktrees, |it| &it.cwd);
    match (worktree, &thread.project) {
        (Some(worktree), _) => {
            Place::Worktree(worktree.project.clone(), worktree.id.clone())
        }
        (None, Some(project)) => Place::Project(project.clone()),
        (None, None) => Place::Workspace,
    }
}

/// The most serious of what the threads want the user to know. Those that are put away want nothing.
pub fn attention<'a>(
    threads: impl IntoIterator<Item = &'a Thread>,
) -> Option<Attention> {
    let threads = threads.into_iter().filter(|it| !it.archived);
    threads
        .filter_map(|thread| match thread.status {
            ThreadStatus::Idle => thread.unread.then_some(Attention::Done),
            ThreadStatus::Working => Some(Attention::Working),
            ThreadStatus::Waiting => Some(Attention::Waiting),
            ThreadStatus::Failed => Some(Attention::Failed),
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_decides_and_the_link_is_only_a_fallback() {
        let project = ProjectId::new("invoices");
        let worktree = Worktree {
            id: WorktreeId::new("invoices-1"),
            project: Some(project.clone()),
            name: "invoices-1".into(),
            branch: "invoices".into(),
            cwd: "/shop-invoices".into(),
            missing: false,
            locked: None,
        };
        let thread = |cwd: &str, project: Option<&str>| Thread {
            id: ThreadId::new("1"),
            profile: ProfileId::new("main"),
            title: "Thread".into(),
            cwd: cwd.into(),
            project: project.map(ProjectId::new),
            status: ThreadStatus::Idle,
            created: SystemTime::UNIX_EPOCH,
            modified: SystemTime::UNIX_EPOCH,
            archived: false,
            unread: false,
        };
        let worktrees = [worktree.clone()];
        let in_worktree =
            Place::Worktree(Some(project.clone()), worktree.id.clone());

        assert_eq!(place(&thread("/shop", None), &worktrees), Place::Workspace);
        assert_eq!(
            place(&thread("/shop", Some("invoices")), &worktrees),
            Place::Project(project)
        );
        assert_eq!(
            place(&thread("/shop-invoices", None), &worktrees),
            in_worktree
        );
        // A thread in the worktree of another project belongs where it runs.
        assert_eq!(
            place(&thread("/shop-invoices", Some("other")), &worktrees),
            in_worktree
        );
        // One that is in no project does not get the project of its thread.
        let loose = [Worktree {
            project: None,
            ..worktree.clone()
        }];
        let in_loose = place(&thread("/shop-invoices", Some("other")), &loose);
        assert_eq!(in_loose.project(), None);
        assert_eq!(in_loose, Place::Worktree(None, worktree.id));

        // A folder inside of a worktree belongs to it, one with a similar name does not.
        assert_eq!(
            place(&thread("/shop-invoices/src", None), &worktrees),
            in_worktree
        );
        assert_eq!(
            place(&thread("/shop-invoices-2", None), &worktrees),
            Place::Workspace
        );
    }

    #[test]
    fn a_thread_is_in_the_open_worktree_of_its_folder_and_else_at_the_repository() {
        let workspace = |id: &str, cwd: &str, repository: Option<&str>| Workspace {
            id: WorkspaceId::new(id),
            name: id.into(),
            label: id.into(),
            cwd: cwd.into(),
            main: "/shop".into(),
            repository: repository.map(WorkspaceId::new),
            missing: false,
        };
        let open = [
            workspace("shop", "/shop", None),
            workspace("a", "/shop/.claude/worktrees/a", Some("shop")),
            workspace("inner", "/shop/.claude/worktrees/a/inner", Some("shop")),
            workspace("other", "/shop/.claude/worktrees/b", Some("other-shop")),
        ];
        let owner = WorkspaceId::new("shop");
        for (cwd, expected) in [
            ("/shop", "shop"),
            ("/shop/src", "shop"),
            ("/shop/.claude/worktrees/a", "a"),
            ("/shop/.claude/worktrees/a/src", "a"),
            ("/shop/.claude/worktrees/a/inner/src", "inner"),
            ("/shop/.claude/worktrees/ab", "shop"),
            // That one is open at another repository.
            ("/shop/.claude/worktrees/b", "shop"),
            ("/elsewhere", "shop"),
        ] {
            assert_eq!(home(Path::new(cwd), &owner, &open).as_str(), expected);
        }
    }

    #[test]
    fn the_most_serious_state_wants_the_attention() {
        use ThreadStatus::{Failed, Idle, Waiting, Working};
        let of = |threads: &[(ThreadStatus, bool, bool)]| {
            let threads = threads.iter().map(|(status, unread, archived)| Thread {
                id: ThreadId::new("1"),
                profile: ProfileId::new("main"),
                title: "Thread".into(),
                cwd: "/shop".into(),
                project: None,
                status: *status,
                created: SystemTime::UNIX_EPOCH,
                modified: SystemTime::UNIX_EPOCH,
                archived: *archived,
                unread: *unread,
            });
            attention(&threads.collect::<Vec<_>>())
        };
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[(Idle, false, false)]), None);

        // Each next one outweighs those before it, wherever it is in the list.
        let mut threads = vec![(Idle, false, false)];
        for (status, unread, expected) in [
            (Idle, true, Attention::Done),
            (Working, false, Attention::Working),
            (Waiting, false, Attention::Waiting),
            (Failed, false, Attention::Failed),
        ] {
            threads.push((status, unread, false));
            assert_eq!(of(&threads), Some(expected));
            threads.rotate_right(1);
            assert_eq!(of(&threads), Some(expected));
        }

        // One that is put away is not in sight, so nobody could find it.
        assert_eq!(of(&[(Failed, true, true), (Idle, true, true)]), None);
        let with_archived = [(Failed, true, true), (Working, false, false)];
        assert_eq!(of(&with_archived), Some(Attention::Working));
    }
}
