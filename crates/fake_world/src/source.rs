//! The pages as the window asks for them.

use futures::channel::mpsc::UnboundedReceiver;
use page::{Content, Error, News, Page, Scope, Source};

use crate::FakeWorld;

/// With the delay of the world.
impl Source for FakeWorld {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.pages.changed()
    }

    fn folder(&self, scope: &Scope, folder: &str) -> Result<Vec<Page>, Error> {
        drop(self.answer());
        self.pages.folder(scope, folder)
    }

    fn search(&self, scope: &Scope, query: &str) -> Result<Vec<Page>, Error> {
        drop(self.answer());
        self.pages.search(scope, query)
    }

    fn follow(&self, scope: &Scope, id: &str) -> Result<Content, Error> {
        drop(self.answer());
        self.pages.follow(scope, id)
    }
}
