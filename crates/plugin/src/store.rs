//! What the window asks of the plugins.

use futures::channel::mpsc::UnboundedReceiver;
use lsp::VoltID;

use crate::error::Error;

/// A plugin that is installed, or can be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plugin {
    /// Which one it is.
    pub id: VoltID,
    /// For the user.
    pub name: String,
    /// The one that is installed, or would be.
    pub version: String,
    /// The version in the list, when what is installed is another one. It can have the same number and be
    /// another build of it. [`Store::install`] brings it.
    pub update: Option<String>,
    /// The languages that it is for.
    pub languages: Vec<String>,
    /// How it is.
    pub state: PluginState,
}

/// How a plugin is, in all folders together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginState {
    /// It is in the list that is installed from, and not here.
    NotInstalled,
    /// It is on its way here. An older version of it can run meanwhile.
    Installing,
    /// It runs in some folder.
    Running,
    /// It starts with the first open file that it is for.
    Sleeping,
    /// The user has turned it off.
    Off,
    /// It or its server does not run, and why. It tries it again after [`Store::restart`].
    Failed(String),
}

/// All plugins, and whether the list that they are installed from is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    /// Those that are installed and those that can be, by their names.
    pub plugins: Vec<Plugin>,
    /// How it is with the list.
    pub source: ListSource,
}

/// The list that plugins are installed from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListSource {
    /// It was read.
    Read,
    /// The setting `plugins.folder` is empty.
    NoFolder,
    /// It cannot be read, and why.
    Unreadable(String),
}

/// What has happened to the plugins.
#[derive(Clone, Debug)]
pub enum News {
    /// [`Store::list`] has another answer.
    Changed,
    /// One could not be installed by itself, or the one that it replaces could not be removed.
    Failed(Error),
}

/// The plugins of the whole application. A change holds in all folders at once, and after a restart. All
/// but [`Self::news`] wait for the disk, so they belong to a background thread.
pub trait Store: Send + Sync {
    /// What happens from now on.
    fn news(&self) -> UnboundedReceiver<News>;

    /// What is there now. It reads the list that they are installed from each time.
    fn list(&self) -> List;

    /// Installs the plugin from the list. Over one that is installed it is an update, and that one is
    /// there again when it fails.
    ///
    /// # Errors
    ///
    /// Any of [`Error`]. [`Error::NotRemoved`] is of the plugin that it replaces, this one is installed.
    fn install(&self, id: &VoltID) -> Result<(), Error>;

    /// Ends the plugin with its servers. It does not start until [`Self::turn_on`].
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`], or [`Error::NotSaved`] when it holds only until the end of the application.
    fn turn_off(&self, id: &VoltID) -> Result<(), Error>;

    /// It starts again with the open files that it is for.
    ///
    /// # Errors
    ///
    /// Those of [`Self::turn_off`].
    fn turn_on(&self, id: &VoltID) -> Result<(), Error>;

    /// Ends it and starts it again, also after a failure.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`].
    fn restart(&self, id: &VoltID) -> Result<(), Error>;

    /// Ends the plugin and removes its folder. It is not installed again by itself.
    ///
    /// # Errors
    ///
    /// [`Error::NotRemoved`] when it is still there, and those of [`Self::turn_off`].
    fn remove(&self, id: &VoltID) -> Result<(), Error>;
}
