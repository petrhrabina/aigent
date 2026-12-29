//! Alone in its process, as the home folder is one for the whole of it.

use std::fs;

use language::LapceLanguage;
use paths::Directory;

#[test]
fn a_language_whose_grammar_is_not_there_or_is_no_library_has_none() {
    let home = tempfile::tempdir().unwrap();
    Directory::set_home(home.path().to_path_buf()).unwrap();
    assert!(LapceLanguage::Rust.grammar().is_none());

    let library = format!("libtree-sitter-rust{}", std::env::consts::DLL_SUFFIX);
    let library = Directory::grammars_directory().unwrap().join(library);
    fs::write(library, "no library").unwrap();
    assert!(LapceLanguage::Rust.grammar().is_none());
}
