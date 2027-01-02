//! The order of the list. The user moves what they want, and a repository stays together with its worktrees.

use crate::{Workspace, WorkspaceId};

/// The list with each worktree right after its repository, behind its other worktrees. All else keeps its
/// order.
#[must_use]
pub fn gathered(list: Vec<Workspace>) -> Vec<Workspace> {
    let (worktrees, mains): (Vec<_>, Vec<_>) =
        list.into_iter().partition(Workspace::is_worktree);
    let of = |main: &Workspace| {
        let own = worktrees.iter().filter(|it| *it.owner() == main.id);
        own.cloned().collect::<Vec<_>>()
    };
    mains
        .into_iter()
        .flat_map(|main| {
            let own = of(&main);
            std::iter::once(main).chain(own)
        })
        .collect()
}

/// The ids in their order after a move by one place, up or down. A repository moves with its worktrees over the
/// next repository, a worktree only among those of its repository. `None` when it has nowhere to move.
#[must_use]
pub fn shifted(
    list: &[Workspace],
    id: &WorkspaceId,
    is_up: bool,
) -> Option<Vec<WorkspaceId>> {
    let moved = list.iter().find(|it| it.id == *id)?;
    let is_peer = |it: &&Workspace| {
        it.is_worktree() == moved.is_worktree()
            && (!it.is_worktree() || it.owner() == moved.owner())
    };
    let peers: Vec<_> = list.iter().filter(is_peer).map(|it| &it.id).collect();
    let from = peers.iter().position(|it| *it == id)?;
    let to = if is_up {
        from.checked_sub(1)?
    } else {
        from + 1
    };
    let other = *peers.get(to)?;
    let mut order = list.to_vec();
    let place = |of: &WorkspaceId| list.iter().position(|it| it.id == *of);
    order.swap(place(id)?, place(other)?);
    Some(gathered(order).into_iter().map(|it| it.id).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `a`, or `a/x` for a worktree of `a`.
    fn list(names: &[&str]) -> Vec<Workspace> {
        let all = names.iter().map(|name| {
            let main = name.split('/').next().unwrap();
            Workspace {
                id: WorkspaceId::new(*name),
                name: (*name).to_string(),
                label: (*name).to_string(),
                cwd: name.into(),
                main: main.into(),
                repository: (main != *name).then(|| WorkspaceId::new(main)),
                missing: false,
            }
        });
        all.collect()
    }

    fn moved(names: &[&str], id: &str, is_up: bool) -> Option<Vec<String>> {
        let order = shifted(&list(names), &WorkspaceId::new(id), is_up)?;
        Some(order.iter().map(ToString::to_string).collect())
    }

    #[test]
    fn a_repository_and_its_worktrees_stay_together() {
        let all = ["a", "a/1", "a/2", "b", "c", "c/1"];
        for (id, is_up, expected) in [
            ("a", false, Some(["b", "a", "a/1", "a/2", "c", "c/1"])),
            ("b", true, Some(["b", "a", "a/1", "a/2", "c", "c/1"])),
            ("c", true, Some(["a", "a/1", "a/2", "c", "c/1", "b"])),
            ("a/1", false, Some(["a", "a/2", "a/1", "b", "c", "c/1"])),
            ("a", true, None),
            ("c", false, None),
            ("a/1", true, None),
            ("a/2", false, None),
            ("c/1", false, None),
            ("nobody", false, None),
        ] {
            let expected = expected.map(|it| it.map(str::to_string).to_vec());
            assert_eq!(moved(&all, id, is_up), expected, "{id}, up: {is_up}");
        }
    }

    #[test]
    fn a_new_worktree_comes_behind_the_others_of_its_repository() {
        let order = gathered(list(&["a", "a/1", "b", "a/2"]));
        let order: Vec<_> = order.iter().map(|it| it.id.as_str()).collect();
        assert_eq!(order, ["a", "a/1", "a/2", "b"]);
    }
}
