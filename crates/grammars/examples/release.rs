//! Tries the release with this version of tree-sitter: downloads it into the folder, unless it is
//! there, and loads the grammar of each language of the table. To be run by hand when the release or
//! the version of the kit changes: `cargo run -p grammars --example release -- /tmp/grammars`.

use std::time::Instant;

use grammars::{Grammars, NoGrammar, Release};
use language::{LANGUAGES, Source};
use process::Environment;

fn main() {
    let folder = std::env::args().nth(1).expect("the folder for the release");
    let begun = Instant::now();
    let grammars = Grammars::new(
        folder.into(),
        Release::current("Aigent", Environment::inherited()),
    );
    let (mut compiled, mut loaded, mut without) = (0, 0, Vec::new());
    for language in LANGUAGES {
        if matches!(language.source, Source::Kit(_)) {
            compiled += 1;
            continue;
        }
        let one = Instant::now();
        match grammars.load(language) {
            Ok(found) => {
                loaded += 1;
                let inside: Vec<_> = found.iter().map(|it| it.of.name).collect();
                let version = found.last().map(|it| it.language.abi_version());
                println!("{:?} {inside:?}, version {version:?}", one.elapsed());
            }
            Err(NoGrammar::Unknown) => without.push(language.name),
            Err(error) => println!("{}: {error:?}", language.name),
        }
    }
    println!("{compiled} compiled in the kit, {loaded} loaded, {without:?} without");
    println!("all in {:?}", begun.elapsed());
}
