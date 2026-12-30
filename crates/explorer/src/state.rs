//! Which folder it is, and when its files are others.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt;
use gpui_kit::{Context, EventEmitter};

use crate::Files;

/// Files came or went in this folder, which need not be the one that is worked over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed(pub PathBuf);

/// The folder that the tools work over. That it or its files are others is a `notify`.
pub struct Explorer {
    files: Arc<dyn Files>,
    cwd: Option<PathBuf>,
    left_out: Vec<String>,
    version: usize,
}

impl EventEmitter<Changed> for Explorer {}

impl Explorer {
    /// Over no folder yet, see [`Self::show`].
    pub fn new(files: Arc<dyn Files>, cx: &mut Context<Self>) -> Self {
        let mut changed = files.changed();
        cx.spawn(async move |this, cx| {
            while let Some(cwd) = changed.next().await {
                let told = this.update(cx, |this, cx| {
                    if this.cwd.as_ref() == Some(&cwd) {
                        this.version += 1;
                        cx.notify();
                    }
                    cx.emit(Changed(cwd));
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            files,
            cwd: None,
            left_out: Vec::new(),
            version: 0,
        }
    }

    /// Who reads the files.
    #[must_use]
    pub fn files(&self) -> Arc<dyn Files> {
        self.files.clone()
    }

    /// The folder, `None` when there is none to look at.
    #[must_use]
    pub fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    /// What the user wants to see in no list of files.
    #[must_use]
    pub fn left_out(&self) -> &[String] {
        &self.left_out
    }

    /// Grows whenever files came or went, so that who has read them knows that it is old.
    #[must_use]
    pub fn version(&self) -> usize {
        self.version
    }

    /// The tools work over another folder now.
    pub fn show(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.cwd != cwd {
            self.files.watch(cwd.as_deref());
            self.cwd = cwd;
            cx.notify();
        }
    }

    /// The user wants to see other files in no list.
    pub fn set_left_out(&mut self, left_out: Vec<String>, cx: &mut Context<Self>) {
        if self.left_out != left_out {
            self.left_out = left_out;
            cx.notify();
        }
    }
}
