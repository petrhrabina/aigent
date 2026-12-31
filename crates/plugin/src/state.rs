//! The plugins as the window knows them.

use std::sync::Arc;

use diagnostics::Call;
use futures::StreamExt;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use lsp::VoltID;

use crate::{
    error::Error,
    store::{List, News, Store},
};

/// What went wrong with the plugins.
#[derive(Clone, Debug)]
pub enum Event {
    /// It was not done.
    Failed {
        /// What, as a sentence without its full stop.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// The plugins of the whole application. That they are others or in another state is a `notify`.
pub struct Installed {
    store: Arc<dyn Store>,
    list: Option<List>,
    reading: Option<Task<()>>,
    /// They have changed since the reading began.
    is_old: bool,
}

impl EventEmitter<Event> for Installed {}

type Change = fn(&dyn Store, &VoltID) -> Result<(), Error>;

impl Installed {
    /// Reads them at once.
    pub fn new(store: Arc<dyn Store>, cx: &mut Context<Self>) -> Self {
        let mut news = store.news();
        cx.spawn(async move |this, cx| {
            while let Some(news) = news.next().await {
                if this.update(cx, |this, cx| this.hear(news, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            store,
            list: None,
            reading: None,
            is_old: false,
        };
        this.read(cx);
        this
    }

    /// `None` before the first reading.
    #[must_use]
    pub fn list(&self) -> Option<&List> {
        self.list.as_ref()
    }

    /// Reads them again. Nobody tells of another list to install from, so who shows them asks for it.
    pub fn look_again(&mut self, cx: &mut Context<Self>) {
        self.read(cx);
    }

    /// Installs the plugin from the folder of the settings, or another version of it.
    pub fn install(&self, id: &VoltID, cx: &mut Context<Self>) {
        let what = "The plugin was not installed";
        self.change("install", what, id, |store, id| store.install(id), cx);
    }

    /// Ends the plugin until it is turned on.
    pub fn turn_off(&self, id: &VoltID, cx: &mut Context<Self>) {
        let what = "The plugin was not turned off";
        self.change("turn_off", what, id, |store, id| store.turn_off(id), cx);
    }

    /// It starts again with the files that it is for.
    pub fn turn_on(&self, id: &VoltID, cx: &mut Context<Self>) {
        let what = "The plugin was not turned on";
        self.change("turn_on", what, id, |store, id| store.turn_on(id), cx);
    }

    /// Ends it and starts it again.
    pub fn restart(&self, id: &VoltID, cx: &mut Context<Self>) {
        let what = "The plugin was not restarted";
        self.change("restart", what, id, |store, id| store.restart(id), cx);
    }

    /// Removes the plugin from the disk. Who calls it has asked the user.
    pub fn remove(&self, id: &VoltID, cx: &mut Context<Self>) {
        let what = "The plugin was not removed";
        self.change("remove", what, id, |store, id| store.remove(id), cx);
    }

    fn change(
        &self,
        operation: &'static str,
        what: &'static str,
        id: &VoltID,
        change: Change,
        cx: &mut Context<Self>,
    ) {
        let (store, id) = (self.store.clone(), id.clone());
        let changing = cx.background_spawn(async move {
            Call::new("plugin", operation, &id.to_string())
                .observe(|| change(store.as_ref(), &id))
        });
        cx.spawn(async move |this, cx| {
            let Err(error) = changing.await else {
                return;
            };
            let failed = Event::Failed { what, error };
            if this.update(cx, |_, cx| cx.emit(failed)).is_err() {
                tracing::debug!(
                    "a plugin was not changed, and the window is closed"
                );
            }
        })
        .detach();
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Changed => self.read(cx),
            News::Failed(error) => {
                let what = "A plugin for an opened file is missing";
                cx.emit(Event::Failed { what, error });
            }
        }
    }

    /// One reading at a time: many changes come at once when a folder starts.
    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.is_old = true;
            return;
        }
        let store = self.store.clone();
        let reading = cx.background_spawn(async move { store.list() });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let list = reading.await;
            let told = this.update(cx, |this, cx| {
                this.reading = None;
                if this.list.as_ref() != Some(&list) {
                    this.list = Some(list);
                    cx.notify();
                }
                if std::mem::take(&mut this.is_old) {
                    this.read(cx);
                }
            });
            if told.is_err() {
                tracing::trace!("the plugins were read after the window was closed");
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use events::Sender;
    use futures::channel::mpsc::UnboundedReceiver;
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::store::{ListSource, Plugin, PluginState};

    /// One plugin, which cannot be removed.
    #[derive(Default)]
    struct Told {
        news: Sender<News>,
        is_off: Mutex<bool>,
    }

    impl Told {
        fn turn(&self, off: bool) {
            *self.is_off.lock().unwrap() = off;
            self.news.send(&News::Changed);
        }
    }

    fn id() -> VoltID {
        VoltID {
            author: "test".to_string(),
            name: "volt".to_string(),
        }
    }

    impl Store for Told {
        fn news(&self) -> UnboundedReceiver<News> {
            self.news.subscribe()
        }

        fn list(&self) -> List {
            let is_off = *self.is_off.lock().unwrap();
            let plugins = vec![Plugin {
                id: id(),
                name: "Volt".to_string(),
                version: "0.1.0".to_string(),
                update: None,
                languages: Vec::new(),
                state: if is_off {
                    PluginState::Off
                } else {
                    PluginState::Sleeping
                },
            }];
            List {
                plugins,
                source: ListSource::Read,
            }
        }

        fn install(&self, _: &VoltID) -> Result<(), Error> {
            Ok(())
        }

        fn turn_off(&self, _: &VoltID) -> Result<(), Error> {
            self.turn(true);
            Ok(())
        }

        fn turn_on(&self, _: &VoltID) -> Result<(), Error> {
            self.turn(false);
            Ok(())
        }

        fn restart(&self, _: &VoltID) -> Result<(), Error> {
            Ok(())
        }

        fn remove(&self, id: &VoltID) -> Result<(), Error> {
            Err(Error::Unknown(id.to_string()))
        }
    }

    #[gpui_kit::test]
    fn the_window_sees_each_state_and_hears_of_failures(cx: &mut TestAppContext) {
        let store = Arc::new(Told::default());
        let installed = cx.new(|cx| Installed::new(store.clone(), cx));
        let failures = Arc::new(Mutex::new(Vec::new()));
        let heard = failures.clone();
        cx.update(|cx| {
            cx.subscribe(&installed, move |_, Event::Failed { what, error }, _| {
                heard.lock().unwrap().push(format!("{what}: {error}"));
            })
            .detach();
        });
        let state = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.read(|cx| installed.read(cx).list().unwrap().plugins[0].state.clone())
        };
        assert_eq!(state(cx), PluginState::Sleeping);
        installed.update(cx, |it, cx| it.turn_off(&id(), cx));
        assert_eq!(state(cx), PluginState::Off);
        installed.update(cx, |it, cx| it.turn_on(&id(), cx));
        assert_eq!(state(cx), PluginState::Sleeping);
        installed.update(cx, |it, cx| {
            it.install(&id(), cx);
            it.restart(&id(), cx);
            it.remove(&id(), cx);
        });
        store
            .news
            .send(&News::Failed(Error::WrongChecksum("a.b".to_string())));
        cx.run_until_parked();
        let failures = failures.lock().unwrap();
        assert_eq!(failures.len(), 2, "{failures:?}");
    }
}
