//! A bounded cache of rendered diagrams.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::{MermaidError, RenderOptions, RenderedDiagram, render};

/// The outcome of rendering one diagram, as stored in a [`DiagramCache`].
pub type CachedRender = Result<Arc<RenderedDiagram>, MermaidError>;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: String,
    options: RenderOptions,
}

struct Entry {
    result: CachedRender,
    last_used: u64,
}

#[derive(Default)]
struct State {
    entries: HashMap<Key, Entry>,
    clock: u64,
}

/// A thread-safe least-recently-used cache of rendered diagrams, keyed by
/// diagram source and [`RenderOptions`].
///
/// A preview that re-renders on every edit calls
/// [`DiagramCache::get_or_render`] for each diagram; unchanged diagrams are
/// answered from the cache without laying them out again. Failed renders are
/// cached too, so an invalid diagram is not re-parsed on every keystroke
/// elsewhere in the document; only timeouts are never cached, because they
/// depend on machine load.
pub struct DiagramCache {
    state: Mutex<State>,
    capacity: usize,
}

impl DiagramCache {
    /// Creates a cache holding at most `capacity` diagrams (at least one).
    pub fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(State::default()),
            capacity: capacity.max(1),
        }
    }

    /// Maximum number of diagrams the cache holds.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of diagrams currently cached.
    pub fn len(&self) -> usize {
        self.state.lock().entries.len()
    }

    /// Whether the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Removes all cached diagrams.
    pub fn clear(&self) {
        self.state.lock().entries.clear();
    }

    /// Returns the cached result for `source` and `options` without
    /// rendering, marking it as recently used.
    pub fn get(
        &self,
        source: &str,
        options: &RenderOptions,
    ) -> Option<CachedRender> {
        let key = Key {
            source: source.to_string(),
            options: options.clone(),
        };
        let mut state = self.state.lock();
        state.clock += 1;
        let clock = state.clock;
        state.entries.get_mut(&key).map(|entry| {
            entry.last_used = clock;
            entry.result.clone()
        })
    }

    /// Returns the rendered diagram for `source` and `options`, rendering it
    /// with [`render`] if it is not cached yet.
    ///
    /// The cache is not locked while rendering, so other threads are never
    /// blocked by a slow diagram; two threads asking for the same uncached
    /// diagram at once may both render it.
    pub fn get_or_render(
        &self,
        source: &str,
        options: &RenderOptions,
    ) -> CachedRender {
        if let Some(cached) = self.get(source, options) {
            return cached;
        }
        let result = render(source, options).map(Arc::new);
        if matches!(result, Err(MermaidError::Timeout)) {
            return result;
        }
        let key = Key {
            source: source.to_string(),
            options: options.clone(),
        };
        let mut state = self.state.lock();
        state.clock += 1;
        let clock = state.clock;
        state.entries.insert(
            key,
            Entry {
                result: result.clone(),
                last_used: clock,
            },
        );
        while state.entries.len() > self.capacity {
            let oldest = state
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    state.entries.remove(&key);
                }
                None => break,
            }
        }
        result
    }
}

impl std::fmt::Debug for DiagramCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DiagramCache")
            .field("len", &self.len())
            .field("capacity", &self.capacity)
            .finish()
    }
}
