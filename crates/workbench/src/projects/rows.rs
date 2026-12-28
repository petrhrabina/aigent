//! Which rows the Projects panel shows.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use agent_ui::{ProjectThreads, ThreadInfo, ThreadState};
use app_types::session::ProjectInfo;
use bridge::session::SessionId;

/// How many threads of a project are shown until the user asks for more.
pub(crate) const SHOWN: usize = 5;
/// How many more there are then.
pub(crate) const MORE: usize = 20;

/// A row, by what it is of. What it says is read by its view, which so stays when that changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Row {
    Project(PathBuf),
    Thread(PathBuf, SessionId),
    /// Something to say in place of the threads of the project.
    Note(PathBuf, String),
    /// The button that shows more threads of the project.
    More(PathBuf),
}

impl Row {
    /// The project it belongs to.
    pub(crate) fn project(&self) -> &Path {
        match self {
            Row::Project(path)
            | Row::Thread(path, _)
            | Row::Note(path, _)
            | Row::More(path) => path,
        }
    }

    /// Whether something can be done with it.
    pub(crate) fn is_used(&self) -> bool {
        !matches!(self, Row::Note(..))
    }
}

/// What is known about a project and its threads.
pub(crate) struct Known {
    pub(crate) threads: ProjectThreads,
    pub(crate) infos: Vec<ThreadInfo>,
    pub(crate) is_missing: bool,
}

/// The rows of `projects`. A `filter` shows the threads it is in, and all of a project whose
/// name it is in, whether they are folded or not. `limits` has how many threads are shown of the
/// projects where the user asked for more.
pub(crate) fn rows(
    projects: &[ProjectInfo],
    known: impl Fn(&Path) -> Known,
    filter: &str,
    limits: &HashMap<PathBuf, usize>,
) -> Vec<Row> {
    let filter = filter.trim().to_lowercase();
    let matches = |text: &str| text.to_lowercase().contains(&filter);
    let mut rows = Vec::new();
    for ProjectInfo { path, folded } in projects {
        let project = Row::Project(path.clone());
        let thread =
            |info: &ThreadInfo| Row::Thread(path.clone(), info.thread.id.clone());
        if !filter.is_empty() {
            let is_whole = matches(&project_name(path));
            let infos = known(path).infos;
            let shown = infos
                .iter()
                .filter(|info| is_whole || matches(&info.thread.title));
            let mut threads = shown.map(thread).peekable();
            if is_whole || threads.peek().is_some() {
                rows.push(project);
                rows.extend(threads);
            }
            continue;
        }
        rows.push(project);
        if *folded {
            continue;
        }
        let known = known(path);
        if known.is_missing {
            let note = "The folder is not there.".to_string();
            rows.push(Row::Note(path.clone(), note));
            continue;
        }
        let limit = limits.get(path).copied().unwrap_or(SHOWN);
        // One that needs the user is never left out.
        let shown =
            known.infos.iter().enumerate().filter(|(at, info)| {
                *at < limit || info.state() != ThreadState::Idle
            });
        rows.extend(shown.map(|(_, info)| thread(info)));
        let note = match &known.threads {
            ProjectThreads {
                error: Some(error), ..
            } => Some(error.clone()),
            of if !known.infos.is_empty() => {
                if of.next.is_some() || known.infos.len() > limit {
                    rows.push(Row::More(path.clone()));
                }
                None
            }
            of if of.loading => Some("Loading…".to_string()),
            of if of.listed => Some("No threads yet.".to_string()),
            _ => None,
        };
        rows.extend(note.map(|note| Row::Note(path.clone(), note)));
    }
    rows
}

/// The name of the project at `path`, that of its folder.
pub(crate) fn project_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_ui::{ProjectThreads, ThreadInfo};
    use app_types::session::ProjectInfo;
    use bridge::agent::{Thread, ThreadStatus};

    use super::{Known, Row, rows};

    /// Two projects, `one` with the threads `t0` to `t7`, the last of which works.
    fn shown(filter: &str, folded: bool, limit: Option<usize>) -> String {
        let project = |path: &str, folded| ProjectInfo {
            path: path.into(),
            folded,
        };
        let known = |path: &Path| {
            let threads = if path.ends_with("one") { 8 } else { 0 };
            let info = |n: usize| ThreadInfo {
                thread: Thread {
                    id: format!("t{n}").into(),
                    title: format!("Title {n}"),
                    cwd: path.into(),
                    updated_at: String::new(),
                    status: match n {
                        7 => ThreadStatus::Working,
                        _ => ThreadStatus::Idle,
                    },
                    profile: None,
                },
                unread: false,
            };
            let mut listed = ProjectThreads::default();
            listed.listed = true;
            Known {
                infos: (0..threads).map(info).collect(),
                threads: listed,
                is_missing: path.ends_with("gone"),
            }
        };
        let limits = limit.map(|limit| ("/p/one".into(), limit));
        let rows = rows(
            &[
                project("/p/one", folded),
                project("/p/two", false),
                project("/p/gone", false),
            ],
            known,
            filter,
            &limits.into_iter().collect(),
        );
        let row = |row: &Row| match row {
            Row::Project(path) => path.display().to_string(),
            Row::Thread(_, id) => id.to_string(),
            Row::Note(_, note) => format!("({note})"),
            Row::More(_) => "more".to_string(),
        };
        rows.iter().map(row).collect::<Vec<_>>().join(" ")
    }

    const OTHERS: &str =
        "/p/two (No threads yet.) /p/gone (The folder is not there.)";

    #[test]
    fn a_few_threads_are_shown_and_those_that_do_something() {
        let few = format!("/p/one t0 t1 t2 t3 t4 t7 more {OTHERS}");
        assert_eq!(shown("", false, None), few);
        let all = format!("/p/one t0 t1 t2 t3 t4 t5 t6 t7 {OTHERS}");
        assert_eq!(shown("", false, Some(25)), all);
        assert_eq!(shown("", true, None), format!("/p/one {OTHERS}"));
    }

    #[test]
    fn a_filter_looks_into_folded_projects_too() {
        assert_eq!(shown(" title 6", true, None), "/p/one t6");
        assert_eq!(shown("TWO", false, None), "/p/two");
        assert_eq!(shown("nothing", false, None), "");
    }
}
