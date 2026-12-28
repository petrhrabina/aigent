//! Which rows the lists show.

use bridge::workflow::{Run, Task};

/// A row of the list of tasks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Row {
    /// A state of the board with the number of its tasks that are shown.
    Group(String, usize),
    /// A task, by its key.
    Task(String),
}

/// Whether all words of `filter` are in one of `texts`, whatever their case.
fn matches(filter: &str, texts: &[&str]) -> bool {
    let texts: Vec<String> = texts.iter().map(|text| text.to_lowercase()).collect();
    filter
        .to_lowercase()
        .split_whitespace()
        .all(|word| texts.iter().any(|text| text.contains(word)))
}

/// The first `limit` tasks that match `filter`, under the states of the board in the order they
/// come in, and how many more match.
pub(crate) fn task_rows(
    tasks: &[Task],
    filter: &str,
    limit: usize,
) -> (Vec<Row>, usize) {
    let mut groups: Vec<(&str, Vec<&Task>)> = Vec::new();
    for task in tasks {
        if !matches(filter, &[&task.key, &task.title, &task.state]) {
            continue;
        }
        match groups.iter_mut().find(|(state, _)| *state == task.state) {
            Some((_, group)) => group.push(task),
            None => groups.push((&task.state, vec![task])),
        }
    }
    let matching: usize = groups.iter().map(|(_, group)| group.len()).sum();
    let mut rows = Vec::new();
    let mut left = limit;
    for (state, group) in groups {
        if left == 0 {
            break;
        }
        rows.push(Row::Group(state.to_string(), group.len()));
        let shown = group.iter().take(left);
        left -= shown.len();
        rows.extend(shown.map(|task| Row::Task(task.key.clone())));
    }
    (rows, matching.saturating_sub(limit))
}

/// Whether the run belongs to what the user looks for in the history. `title` is that of its
/// task, when it is known.
pub(crate) fn run_matches(
    run: &Run,
    workflow: &str,
    title: Option<&str>,
    filter: &str,
) -> bool {
    matches(filter, &[&run.task, workflow, title.unwrap_or_default()])
}

#[cfg(test)]
mod tests {
    use bridge::workflow::{Preparation, PreparationState, Task};

    use super::{Row, task_rows};

    fn task(key: &str, title: &str, state: &str) -> Task {
        Task {
            key: key.to_string(),
            title: title.to_string(),
            state: state.to_string(),
            url: None,
            route: format!("/tasks/{key}"),
            preparation: Preparation {
                state: PreparationState::None,
                at: None,
                error: None,
            },
            merge_request: None,
        }
    }

    fn group(state: &str, count: usize) -> Row {
        Row::Group(state.to_string(), count)
    }

    fn row(key: &str) -> Row {
        Row::Task(key.to_string())
    }

    #[test]
    fn tasks_are_under_their_states_in_the_order_of_the_board() {
        let tasks = [
            task("A-1", "One", "Review"),
            task("A-2", "Two", "New"),
            task("A-3", "Three", "Review"),
        ];
        let expected = vec![
            group("Review", 2),
            row("A-1"),
            row("A-3"),
            group("New", 1),
            row("A-2"),
        ];
        assert_eq!(task_rows(&tasks, "", 10), (expected, 0));
    }

    #[test]
    fn the_filter_takes_all_words_from_the_key_the_title_and_the_state() {
        let tasks = [
            task("SHOP-1", "The total is wrong", "New"),
            task("SHOP-2", "Add a filter", "New"),
        ];
        let found = |filter| task_rows(&tasks, filter, 10).0;
        assert_eq!(found("shop TOTAL"), [group("New", 1), row("SHOP-1")]);
        assert_eq!(found("new filter"), [group("New", 1), row("SHOP-2")]);
        assert_eq!(found("total filter"), []);
    }

    #[test]
    fn a_long_list_is_cut_and_says_how_much_is_left() {
        let tasks = [
            task("A-1", "", "Review"),
            task("A-2", "", "Review"),
            task("A-3", "", "New"),
        ];
        let expected = vec![group("Review", 2), row("A-1")];
        assert_eq!(task_rows(&tasks, "", 1), (expected, 2));
    }
}
