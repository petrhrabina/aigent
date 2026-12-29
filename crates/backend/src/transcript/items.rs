//! The items of a conversation, those of subagents inside of theirs, found by their ids.

use std::collections::HashMap;
use std::sync::Arc;

use domain::{Item, ItemContent, ItemId, ToolState};

#[derive(Debug, Default)]
pub(super) struct Items {
    list: Vec<Arc<Item>>,
    /// The index in `list`, then in the items of the subagent, and so on.
    places: HashMap<ItemId, Vec<usize>>,
    /// The items of `list` that are new, have changed or are gone since they were taken last.
    changed: Vec<ItemId>,
}

impl Items {
    pub(super) fn list(&self) -> &[Arc<Item>] {
        &self.list
    }

    pub(super) fn take_changed(&mut self) -> Vec<ItemId> {
        std::mem::take(&mut self.changed)
    }

    pub(super) fn get(&self, id: &ItemId) -> Option<&Item> {
        let (first, rest) = self.places.get(id)?.split_first()?;
        let mut item = self.list.get(*first)?;
        for index in rest {
            let ItemContent::Subagent(agent) = &item.content else {
                return None;
            };
            item = agent.items.get(*index)?;
        }
        Some(item)
    }

    /// The index in the list of the item, or of the subagent that it is inside of.
    pub(super) fn index(&self, id: &ItemId) -> Option<usize> {
        self.places.get(id)?.first().copied()
    }

    /// Returns `false` when there is no such item.
    pub(super) fn edit(
        &mut self,
        id: &ItemId,
        change: impl FnOnce(&mut Item),
    ) -> bool {
        let Some(place) = self.places.get(id) else {
            return false;
        };
        let Some(item) = item_at(&mut self.list, place) else {
            return false;
        };
        change(item);
        let top = place[0];
        self.mark(top);
        true
    }

    /// Adds the item to the end, or puts it in place of the one with its id. `parent` is the subagent
    /// that it is inside of.
    pub(super) fn put(&mut self, parent: Option<&ItemId>, item: Item) {
        if let Some(known) = self.get(&item.id) {
            if *known != item {
                self.edit(&item.id.clone(), |known| *known = item);
            }
            return;
        }
        let id = item.id.clone();
        let place = match parent {
            None => {
                self.list.push(Arc::new(item));
                vec![self.list.len() - 1]
            }
            Some(parent) => {
                let Some(mut place) = self.places.get(parent).cloned() else {
                    return;
                };
                let Some(Item {
                    content: ItemContent::Subagent(agent),
                    ..
                }) = item_at(&mut self.list, &place)
                else {
                    return;
                };
                agent.items.push(Arc::new(item));
                place.push(agent.items.len() - 1);
                place
            }
        };
        let top = place[0];
        self.places.insert(id, place);
        self.mark(top);
    }

    /// With all that is inside of it.
    pub(super) fn remove(&mut self, id: &ItemId) {
        let Some(place) = self.places.get(id).cloned() else {
            return;
        };
        self.mark(place[0]);
        match place.split_last() {
            Some((index, [])) => {
                self.list.remove(*index);
            }
            Some((index, parent)) => {
                if let Some(Item {
                    content: ItemContent::Subagent(agent),
                    ..
                }) = item_at(&mut self.list, parent)
                {
                    agent.items.remove(*index);
                }
            }
            None => {}
        }
        // The items after it have moved. This happens a few times in a conversation at most.
        self.places.clear();
        places_of(&self.list, &[], &mut self.places);
    }

    pub(super) fn clear(&mut self) {
        self.changed
            .extend(self.list.drain(..).map(|item| item.id.clone()));
        self.places.clear();
    }

    /// The first subagent with this task that nothing is known about.
    pub(super) fn empty_subagent(&self, prompt: &str) -> Option<ItemId> {
        fn find(items: &[Arc<Item>], prompt: &str) -> Option<ItemId> {
            items.iter().find_map(|item| match &item.content {
                ItemContent::Subagent(agent) if agent.items.is_empty() => {
                    (agent.prompt.trim() == prompt).then(|| item.id.clone())
                }
                ItemContent::Subagent(agent) => find(&agent.items, prompt),
                _ => None,
            })
        }
        find(&self.list, prompt.trim())
    }

    /// What still runs inside of the subagent has stopped.
    pub(super) fn stop_inside(&mut self, id: &ItemId) {
        let is_inside = |item: &Item| match &item.content {
            ItemContent::Subagent(agent) => {
                agent.items.iter().any(|it| is_running(it))
            }
            _ => false,
        };
        if self.get(id).is_some_and(is_inside) {
            self.edit(id, |item| {
                if let ItemContent::Subagent(agent) = &mut item.content {
                    stop(&mut agent.items);
                }
            });
        }
    }

    /// What still runs from this item on has stopped.
    pub(super) fn stop_from(&mut self, id: &ItemId) {
        let Some(&first) = self.places.get(id).and_then(|place| place.first())
        else {
            return;
        };
        for index in first..self.list.len() {
            if is_running(&self.list[index]) {
                stop(&mut self.list[index..=index]);
                self.mark(index);
            }
        }
    }

    fn mark(&mut self, top: usize) {
        let id = &self.list[top].id;
        if self.changed.last() != Some(id) && !self.changed.contains(id) {
            self.changed.push(id.clone());
        }
    }
}

/// The items above it are copied when somebody else has them too, that is how it is seen that they
/// have changed.
fn item_at<'a>(list: &'a mut [Arc<Item>], place: &[usize]) -> Option<&'a mut Item> {
    let (first, rest) = place.split_first()?;
    let item = Arc::make_mut(list.get_mut(*first)?);
    if rest.is_empty() {
        return Some(item);
    }
    match &mut item.content {
        ItemContent::Subagent(agent) => item_at(&mut agent.items, rest),
        _ => None,
    }
}

fn places_of(
    items: &[Arc<Item>],
    parent: &[usize],
    places: &mut HashMap<ItemId, Vec<usize>>,
) {
    for (index, item) in items.iter().enumerate() {
        let place = [parent, &[index]].concat();
        if let ItemContent::Subagent(agent) = &item.content {
            places_of(&agent.items, &place, places);
        }
        places.insert(item.id.clone(), place);
    }
}

fn is_running(item: &Item) -> bool {
    match &item.content {
        ItemContent::Tool(tool) => tool.state == ToolState::Running,
        ItemContent::Subagent(agent) => {
            agent.state == ToolState::Running
                || agent.items.iter().any(|it| is_running(it))
        }
        _ => false,
    }
}

fn stop(items: &mut [Arc<Item>]) {
    for item in items.iter_mut().filter(|item| is_running(item)) {
        match &mut Arc::make_mut(item).content {
            ItemContent::Tool(tool) => tool.state = ToolState::Stopped,
            ItemContent::Subagent(agent) => {
                if agent.state == ToolState::Running {
                    agent.state = ToolState::Stopped;
                }
                stop(&mut agent.items);
            }
            _ => {}
        }
    }
}
