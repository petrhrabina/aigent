//! What a program is told of its terminal, and the integration of a shell with it: where a prompt and a
//! command begin, and a cursor that is a bar while a command is written.
//!
//! The integration is only read from the installed application Ghostty. Its scripts are under GPL, so none
//! of them is here.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::Program;

/// Where the application has its files.
const RESOURCES: &str = "/Applications/Ghostty.app/Contents/Resources";

type Variables = HashMap<OsString, OsString>;

/// The files of the application, when it is installed.
pub(crate) fn resources() -> Option<PathBuf> {
    Some(PathBuf::from(RESOURCES)).filter(|it| it.is_dir())
}

/// Without `resources` the terminal calls itself by a name that every system knows, and the shell is not
/// integrated. `own` are the variables that the program has already.
pub(crate) fn variables(
    program: &Program,
    resources: Option<&Path>,
    does_cursor_blink: bool,
    own: impl Fn(&str) -> Option<OsString>,
) -> Variables {
    // By it programs know what the terminal can do.
    let mut variables: Variables = HashMap::from([
        ("TERM_PROGRAM".into(), "ghostty".into()),
        (
            "TERM_PROGRAM_VERSION".into(),
            env!("CARGO_PKG_VERSION").into(),
        ),
    ]);
    let Some(resources) = resources else {
        return variables;
    };
    let files = resources.join("ghostty");
    let cursor = if does_cursor_blink { "blink" } else { "steady" };
    let mut add = |name: &str, value: OsString| {
        variables.insert(name.into(), value);
    };
    add("TERM", "xterm-ghostty".into());
    add("TERMINFO", resources.join("terminfo").into());
    add("GHOSTTY_RESOURCES_DIR", files.clone().into());
    add("GHOSTTY_BIN_DIR", resources.with_file_name("MacOS").into());
    add(
        "GHOSTTY_SHELL_FEATURES",
        format!("cursor:{cursor},path").into(),
    );
    // Zsh reads its first file from there. That one starts the integration and then reads the files of
    // the user.
    if Path::new(&program.path).file_name() == Some("zsh".as_ref()) {
        if let Some(folder) = own("ZDOTDIR") {
            add("GHOSTTY_ZSH_ZDOTDIR", folder);
        }
        add("ZDOTDIR", files.join("shell-integration/zsh").into());
    }
    variables
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(path: &str, resources: Option<&str>, own: Option<&str>) -> Variables {
        let program = Program {
            path: path.to_string(),
            arguments: Vec::new(),
        };
        variables(&program, resources.map(Path::new), false, |name| {
            assert_eq!(name, "ZDOTDIR");
            own.map(OsString::from)
        })
    }

    #[test]
    fn zsh_starts_with_the_integration_and_others_without_it() {
        let value = |variables: &Variables, name: &str| {
            let value = variables.get(&OsString::from(name));
            value.map(|it| it.to_str().unwrap().to_string())
        };
        let zsh = of("/bin/zsh", Some(RESOURCES), Some("/Users/me/.zsh"));
        let zsh = |name| value(&zsh, name).unwrap();
        assert_eq!(zsh("TERM"), "xterm-ghostty");
        assert_eq!(
            zsh("ZDOTDIR"),
            format!("{RESOURCES}/ghostty/shell-integration/zsh")
        );
        assert_eq!(zsh("GHOSTTY_ZSH_ZDOTDIR"), "/Users/me/.zsh");
        assert_eq!(
            zsh("GHOSTTY_BIN_DIR"),
            "/Applications/Ghostty.app/Contents/MacOS"
        );
        assert_eq!(zsh("GHOSTTY_SHELL_FEATURES"), "cursor:steady,path");
        let bash = of("/bin/bash", Some(RESOURCES), None);
        assert_eq!(value(&bash, "ZDOTDIR"), None);
        // Without the application each has the name that `pty` gives.
        assert_eq!(value(&of("/bin/zsh", None, None), "TERM"), None);
    }
}
