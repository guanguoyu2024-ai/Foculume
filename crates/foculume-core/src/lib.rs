mod cache;
mod discovery;
mod index;
mod launch;

pub use discovery::{Platform, Scope};
pub use index::{Index, Mode};
pub use launch::{Launcher, OpenAction, SystemLauncher, launch_with};

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    App,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchTarget {
    Path(PathBuf),
    Package(String),
}

#[derive(Clone, Debug)]
pub struct SearchItem {
    pub id: PathBuf,
    pub title: String,
    pub subtitle: String,
    pub kind: Kind,
    pub launch_target: LaunchTarget,
}

impl SearchItem {
    pub fn new(kind: Kind, title: String, path: PathBuf) -> Self {
        Self {
            id: path.clone(),
            title,
            subtitle: path.to_string_lossy().into_owned(),
            kind,
            launch_target: LaunchTarget::Path(path),
        }
    }
}
mod calculator;
pub use calculator::calculate;
mod history;
pub use history::{History, preview};
mod usage;
pub use launch::reveal_command;
pub use usage::Usage;
