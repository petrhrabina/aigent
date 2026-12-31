//! The colours that the open files ask for.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use document::{
    Copies, DocumentCopy, DocumentOrigin, DocumentText, Documents, Error, Event,
    News, OpenedDocument,
};
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::{AppContext as _, TestAppContext};
use language::{Grammar, Language};

/// Copies that have no colours and say so, and note which language they were asked for.
#[derive(Default)]
struct Colourless(Mutex<Vec<&'static str>>);

impl Colourless {
    fn asked(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl Copies for Colourless {
    fn news(&self) -> UnboundedReceiver<News> {
        futures::channel::mpsc::unbounded().1
    }

    fn open(&self, _: &Path, path: &str) -> Result<OpenedDocument, Error> {
        Err(Error::NotFound(path.to_string()))
    }

    fn reopen(
        &self,
        _: &Path,
        path: &str,
        _: DocumentText,
        _: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>, Error> {
        Err(Error::NotFound(path.to_string()))
    }

    fn text(&self, _: &Path, path: &str) -> Result<DocumentText, Error> {
        Err(Error::NotOpen(path.to_string()))
    }

    fn grammars(&self, language: &'static Language) -> Result<Vec<Grammar>, Error> {
        self.0.lock().unwrap().push(language.id);
        Err(Error::NoColours("nothing was downloaded".to_string()))
    }
}

#[gpui_kit::test]
fn colours_are_asked_for_once_and_only_when_the_kit_has_none(
    cx: &mut TestAppContext,
) {
    let copies = Arc::new(Colourless::default());
    cx.update(gpui_kit::init);
    let documents = cx.new(|cx| Documents::new(copies.clone(), None, cx));
    let mut events = cx.events(&documents);
    let need = |name: &str, cx: &mut TestAppContext| {
        let language = Language::called(name).unwrap();
        documents.update(cx, |it, cx| it.need_grammar(language, cx));
    };
    need("rust", cx);
    need("csv", cx);
    need("csv", cx);
    cx.run_until_parked();
    assert_eq!(copies.asked(), ["csv"], "the second waits for the first");
    let told = Event::NoColours(Error::NoColours("nothing was downloaded".into()));
    assert_eq!(events.try_recv().unwrap(), told);

    // The next file tries it again, and nobody hears the same twice.
    need("csv", cx);
    cx.run_until_parked();
    assert_eq!(copies.asked(), ["csv"]);
    events.try_recv().unwrap_err();
}
