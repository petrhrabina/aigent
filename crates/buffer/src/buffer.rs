pub mod disk;

use std::{
    fs,
    fs::File,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::Result;
use floem_rope::{RopeDelta, rope::Rope};
use rpc::{
    buffer::BufferId,
    disk::{DiskStamp, Overwrite},
};

/// An edit that does not follow the text of the buffer: one before it was lost, or it came twice.
/// The buffer stays as it was and has to be given the whole text.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("not the right rev")]
pub struct OutOfStep;

/// Why a file cannot be opened.
#[derive(Debug, thiserror::Error)]
pub enum CannotOpen {
    #[error("it is not UTF-8 text: {0}")]
    NotText(#[from] std::string::FromUtf8Error),
    #[error(transparent)]
    Unreadable(#[from] io::Error),
}

/// How a save ended that got as far as the disk.
#[derive(Debug, PartialEq)]
pub enum Saved {
    Written,
    /// Nothing was written over this.
    Refused(DiskStamp),
    /// The write failed after it had begun.
    Broken(String),
}

#[derive(Clone)]
pub struct Buffer {
    pub language_id: &'static str,
    pub id: BufferId,
    pub rope: Rope,
    pub path: PathBuf,
    pub rev: u64,
    /// When the file was last written, as of the last time it was read or saved here. `None` if
    /// there was no file.
    pub mod_time: Option<SystemTime>,
    /// What was on disk when the text was read from it or last saved. A mere report of a change
    /// does not move it on.
    pub text_from: DiskStamp,
    /// Whether another program has deleted the file. The text stays.
    pub deleted: bool,
    /// Whether an edit was refused since the text was last known to be that of the app.
    is_out_of_step: bool,
    /// What was on disk before a save that broke off, and what that save has left there.
    kept: Option<(disk::KeptCopy, DiskStamp)>,
}

impl Buffer {
    /// Reads the file. One that is not there is a new one, without a text.
    pub fn open(id: BufferId, path: PathBuf) -> Result<Buffer, CannotOpen> {
        let (bytes, text_from, mod_time) = match disk::read(&path) {
            Ok(read) => (read.bytes, read.stamp, read.mod_time),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                (Vec::new(), DiskStamp::NoFile, None)
            }
            Err(err) => return Err(err.into()),
        };
        let mut buffer = Buffer::of_text(id, path, &String::from_utf8(bytes)?);
        buffer.text_from = text_from;
        buffer.mod_time = mod_time;
        Ok(buffer)
    }

    /// A buffer with this text, for a file that has another one or is not there.
    pub fn of_text(id: BufferId, path: PathBuf, text: &str) -> Buffer {
        let rope = Rope::from(text);
        Buffer {
            id,
            language_id: language_id_from_path(&path).unwrap_or(""),
            rev: u64::from(!rope.is_empty()),
            rope,
            path,
            mod_time: None,
            text_from: DiskStamp::NoFile,
            deleted: false,
            is_out_of_step: false,
            kept: None,
        }
    }

    /// A buffer with the text of a document that was open before. It comes from `text_from`, whatever
    /// is on the disk now.
    pub fn reopened(
        id: BufferId,
        path: PathBuf,
        text: &str,
        rev: u64,
        text_from: DiskStamp,
    ) -> Buffer {
        let mod_time = get_mod_time(&path);
        Buffer {
            rev,
            mod_time,
            text_from,
            ..Buffer::of_text(id, path, text)
        }
    }

    /// Goes on as the file at `path`, whose name can be that of another language.
    pub fn set_path(&mut self, path: PathBuf) {
        self.language_id = language_id_from_path(&path).unwrap_or("");
        if let Some((copy, _)) = &mut self.kept {
            copy.goes_beside(&path);
        }
        self.path = path;
    }

    fn can_write_over(&self, on_disk: &DiskStamp, over: &Overwrite) -> bool {
        *on_disk == DiskStamp::NoFile
            || *on_disk == self.text_from
            || match over {
                Overwrite::Anything => true,
                Overwrite::Nothing => false,
                Overwrite::Only(known) => on_disk == known,
            }
    }

    fn chunks(&self) -> impl Iterator<Item = &[u8]> {
        self.rope.iter_chunks(..).map(str::as_bytes)
    }

    fn is_text_of(&self, on_disk: &DiskStamp) -> bool {
        matches!(on_disk, DiskStamp::Bytes(_))
            && *on_disk == disk::stamp_of_bytes(self.chunks())
    }

    /// The disk has the text already.
    fn is_on_disk_as(&mut self, on_disk: DiskStamp) {
        self.mod_time = get_mod_time(&self.path);
        self.text_from = on_disk;
        self.deleted = false;
    }

    /// What is on disk, if a save would be refused for it.
    pub fn check_save(&mut self, over: &Overwrite) -> io::Result<Option<DiskStamp>> {
        let on_disk = disk::stamp(&self.path)?;
        if self.can_write_over(&on_disk, over) {
            return Ok(None);
        }
        if !self.is_text_of(&on_disk) {
            return Ok(Some(on_disk));
        }
        self.is_on_disk_as(on_disk);
        Ok(None)
    }

    /// Writes the text to the file, unless something else is there than what the text comes from
    /// and `over` allows.
    pub fn save(
        &mut self,
        rev: u64,
        create_parents: bool,
        over: &Overwrite,
    ) -> Result<Saved> {
        if self.rev != rev {
            return Err(OutOfStep.into());
        }
        let path = if self.path.is_symlink() {
            self.path.canonicalize()?
        } else {
            self.path.clone()
        };
        if create_parents && let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let remove = |copy: Option<disk::KeptCopy>| {
            if let Some(copy) = copy {
                copy.remove();
            }
        };
        let mut copy = None;
        let mut copy_of = None;
        // The copy takes time, so the file is looked at once more after it. Nothing comes between the
        // last look and the write.
        loop {
            let on_disk = match disk::stamp(&path) {
                Ok(on_disk) => on_disk,
                Err(err) => {
                    remove(copy);
                    return Err(err.into());
                }
            };
            if !self.can_write_over(&on_disk, over) {
                remove(copy);
                if !self.is_text_of(&on_disk) {
                    return Ok(Saved::Refused(on_disk));
                }
                self.is_on_disk_as(on_disk);
                return Ok(Saved::Written);
            }
            // What a save that broke off has left needs no copy: it is half of a text that is here
            // whole.
            self.kept.take_if(|(_, left)| *left != on_disk);
            let is_copied = copy_of.as_ref() == Some(&on_disk)
                || (copy.is_some() && *over == Overwrite::Anything);
            if is_copied || self.kept.is_some() || on_disk == DiskStamp::NoFile {
                break;
            }
            remove(copy.take());
            copy = Some(disk::KeptCopy::of(&path)?);
            copy_of = Some(on_disk);
            #[cfg(test)]
            if let Some(act) = tests::AFTER_COPY.take() {
                act();
            }
        }

        let opened = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path);
        let mut f = match opened {
            Ok(f) => f,
            Err(err) => {
                remove(copy);
                return Err(err.into());
            }
        };
        if let Err(err) = write_all(&mut f, self.chunks()) {
            drop(f);
            self.mod_time = get_mod_time(&path);
            let mut message = err.to_string();
            let copy = copy.or(self.kept.take().map(|(copy, _)| copy));
            if let Some(copy) = &copy {
                let copy = copy.path.display();
                message += &format!(". What was on disk before is kept in {copy}");
            }
            match disk::stamp(&path) {
                Ok(left) => {
                    self.kept = copy.map(|copy| (copy, left.clone()));
                    self.text_from = left;
                }
                // The copy stays where the message says, and is no longer this buffer's.
                Err(stamp_err) => tracing::warn!(
                    "what the broken save of {path:?} has left could not be \
                     read: {stamp_err:#}"
                ),
            }
            // The disk's failure, which the person is told with the message.
            tracing::warn!("the save of {path:?} broke off: {message}");
            return Ok(Saved::Broken(message));
        }

        // The time of the file while it is open is surely that of this write.
        let metadata = f.metadata();
        if let Err(err) = &metadata {
            // The text that was written stands for what is on disk.
            tracing::warn!(
                "{path:?} is saved, but could not be examined after it: {err:#}"
            );
        }
        // Not every platform knows when a file was written.
        self.mod_time = metadata.as_ref().ok().and_then(|m| m.modified().ok());
        self.text_from = metadata
            .ok()
            .and_then(|metadata| disk::stamp_of_large(&metadata))
            .unwrap_or_else(|| disk::stamp_of_bytes(self.chunks()));
        self.deleted = false;
        remove(copy.or(self.kept.take().map(|(copy, _)| copy)));

        Ok(Saved::Written)
    }

    /// Makes the edits of one change, each in the text after the one before it. `rev` is the number
    /// of the change, by one greater than that of the last one.
    pub fn update(
        &mut self,
        deltas: &[RopeDelta],
        rev: u64,
    ) -> Result<(), OutOfStep> {
        let mut rope = self.rope.clone();
        let fits = self.rev + 1 == rev
            && deltas.iter().all(|delta| {
                let fits = can_follow(delta, &rope);
                if fits {
                    rope = delta.apply(&rope);
                }
                fits
            });
        if !fits {
            return Err(OutOfStep);
        }
        self.rope = rope;
        self.rev = rev;
        Ok(())
    }

    /// Says that an edit was refused, and returns whether that is news. The edits that come before
    /// the whole text does are refused too.
    pub fn falls_out_of_step(&mut self) -> bool {
        !std::mem::replace(&mut self.is_out_of_step, true)
    }

    /// Takes the whole text of the app in place of its own.
    pub fn set_text(&mut self, text: &str, rev: u64) {
        self.rope = Rope::from(text);
        self.rev = rev;
        self.is_out_of_step = false;
    }

    pub fn get_document(&self) -> String {
        self.rope.to_string()
    }
}

/// Whether the delta was made for a text of this length and cuts no character of it. Applying
/// another one would panic or make a mess.
fn can_follow(delta: &RopeDelta, rope: &Rope) -> bool {
    let (interval, new_len) = delta.summary();
    let (start, end) = interval.start_end();
    let base_len = delta.new_document_len() + (end - start) - new_len;
    base_len == rope.len()
        && rope.is_codepoint_boundary(start)
        && rope.is_codepoint_boundary(end)
}

pub fn language_id_from_path(path: &Path) -> Option<&'static str> {
    // recommended language_id values
    // https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocumentItem
    Some(match path.extension() {
        Some(ext) => {
            match ext.to_str()? {
                "C" | "H" => "cpp",
                "M" => "objective-c",
                // stop case-sensitive matching
                ext => match ext.to_lowercase().as_str() {
                    "bat" => "bat",
                    // spellchecker:ignore-next-line
                    "clj" | "cljs" | "cljc" | "edn" => "clojure",
                    "coffee" => "coffeescript",
                    "c" | "h" => "c",
                    "cpp" | "hpp" | "cxx" | "hxx" | "c++" | "h++" | "cc" | "hh" => {
                        "cpp"
                    }
                    "cs" | "csx" => "csharp",
                    "css" => "css",
                    "d" | "di" | "dlang" => "dlang",
                    "diff" | "patch" => "diff",
                    "dart" => "dart",
                    "dockerfile" => "dockerfile",
                    "elm" => "elm",
                    "ex" | "exs" => "elixir",
                    "erl" | "hrl" => "erlang",
                    "fs" | "fsi" | "fsx" | "fsscript" => "fsharp",
                    "git-commit" | "git-rebase" => "git",
                    "go" => "go",
                    "groovy" | "gvy" | "gy" | "gsh" => "groovy",
                    "hbs" => "handlebars",
                    "htm" | "html" | "xhtml" => "html",
                    "ini" => "ini",
                    "java" | "class" => "java",
                    "jinja" | "j2" => "jinja2",
                    "js" | "mjs" | "cjs" => "javascript",
                    "jsx" => "javascriptreact",
                    "json" => "json",
                    "jl" => "julia",
                    "kt" => "kotlin",
                    "kts" => "kotlinbuildscript",
                    "less" => "less",
                    "lua" => "lua",
                    "makefile" | "gnumakefile" => "makefile",
                    "md" | "markdown" => "markdown",
                    "m" => "objective-c",
                    "mm" => "objective-cpp",
                    "plx" | "pl" | "pm" | "xs" | "t" | "pod" | "cgi" => "perl",
                    "p6" | "pm6" | "pod6" | "t6" | "raku" | "rakumod"
                    | "rakudoc" | "rakutest" => "perl6",
                    "php" | "phtml" | "pht" | "phps" => "php",
                    "proto" => "proto",
                    "ps1" | "ps1xml" | "psc1" | "psm1" | "psd1" | "pssc"
                    | "psrc" => "powershell",
                    "py" | "pyi" | "pyc" | "pyd" | "pyw" => "python",
                    "r" => "r",
                    "rb" => "ruby",
                    "rs" => "rust",
                    "scss" | "sass" => "scss",
                    "sc" | "scala" => "scala",
                    "sh" | "bash" | "zsh" => "shellscript",
                    "sql" => "sql",
                    "swift" => "swift",
                    "svelte" => "svelte",
                    "thrift" => "thrift",
                    "toml" => "toml",
                    "ts" | "mts" | "cts" => "typescript",
                    "tsx" => "typescriptreact",
                    "tex" => "tex",
                    "vb" => "vb",
                    "xml" | "csproj" => "xml",
                    "xsl" => "xsl",
                    "yml" | "yaml" => "yaml",
                    "zig" => "zig",
                    "vue" => "vue",
                    _ => return None,
                },
            }
        }
        // Handle paths without extension
        #[allow(clippy::match_single_binding)]
        None => match path.file_name()?.to_str()? {
            // case-insensitive matching
            filename => match filename.to_lowercase().as_str() {
                "dockerfile" => "dockerfile",
                "makefile" | "gnumakefile" => "makefile",
                _ => return None,
            },
        },
    })
}

fn write_all<'a>(
    file: &mut File,
    parts: impl Iterator<Item = &'a [u8]>,
) -> io::Result<()> {
    #[cfg(test)]
    let mut left = tests::WRITES_LEFT.take();
    for part in parts {
        #[cfg(test)]
        if let Some(left) = &mut left {
            file.write_all(&part[..part.len().min(*left)])?;
            *left = left.saturating_sub(part.len());
            if *left == 0 {
                return Err(io::Error::other("the disk is full"));
            }
            continue;
        }
        file.write_all(part)?;
    }
    file.flush()
}

/// Returns the modification timestamp for the file at a given path,
/// if present.
pub fn get_mod_time<P: AsRef<Path>>(path: P) -> Option<SystemTime> {
    let path = path.as_ref();
    match File::open(path)
        .and_then(|f| f.metadata())
        .and_then(|meta| meta.modified())
    {
        Ok(time) => Some(time),
        // No file, which is what `None` tells.
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::NotFound | ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(err) => {
            tracing::warn!(
                "when {path:?} was last written could not be read: {err:#}"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, path::Path};

    use floem_rope::{Rope, RopeDelta};
    use rpc::{
        buffer::BufferId,
        disk::{DiskStamp, Overwrite},
    };

    use super::{Buffer, CannotOpen, OutOfStep, Saved};
    use crate::disk;

    thread_local! {
        /// Runs once, right after the next save has made its copy.
        pub static AFTER_COPY: Cell<Option<Box<dyn FnOnce()>>> =
            const { Cell::new(None) };
        /// How many bytes the next save can write before the disk is full.
        pub static WRITES_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    fn open(path: &Path, text: &str) -> Buffer {
        let mut buffer = Buffer::open(BufferId::next(), path.to_path_buf()).unwrap();
        buffer.rope = Rope::from(text);
        buffer
    }

    fn save(buffer: &mut Buffer, over: &Overwrite) -> Saved {
        buffer.save(buffer.rev, true, over).unwrap()
    }

    /// Saves "mine, longer" over "alpha", and the disk is full after four bytes.
    fn a_broken_save(path: &Path) -> Buffer {
        std::fs::write(path, "alpha").unwrap();
        let mut buffer = open(path, "mine, longer");
        WRITES_LEFT.set(Some(4));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(matches!(ended, Saved::Broken(_)), "{ended:?}");
        assert_eq!(std::fs::read_to_string(path).unwrap(), "mine");
        buffer
    }

    /// `text` in place of the bytes `range` of a text of `len` bytes.
    fn edit(range: std::ops::Range<usize>, text: &str, len: usize) -> RopeDelta {
        RopeDelta::simple_edit(range, Rope::from(text), len)
    }

    #[test]
    fn an_edit_that_does_not_follow_the_text_changes_nothing() {
        let mut buffer = Buffer::of_text(BufferId::next(), "a.txt".into(), "héllo");
        assert_eq!(buffer.rev, 1);
        // Two edits of one change, the second in the text after the first.
        let both = [edit(0..1, "J", 6), edit(6..6, "!", 6)];
        assert_eq!(buffer.update(&both, 2), Ok(()));
        assert_eq!((buffer.get_document().as_str(), buffer.rev), ("Jéllo!", 2));

        let fits = || edit(0..0, "x", 7);
        for (what, deltas, rev) in [
            ("a repeated one", vec![fits()], 2),
            ("one after a lost one", vec![fits()], 4),
            ("one of a longer text", vec![edit(0..0, "x", 8)], 3),
            ("one of a shorter text", vec![edit(0..0, "x", 6)], 3),
            ("a cut character", vec![edit(2..3, "", 7)], 3),
            ("a wrong second edit", vec![fits(), fits()], 3),
        ] {
            assert_eq!(buffer.update(&deltas, rev), Err(OutOfStep), "{what}");
            assert_eq!(
                (buffer.get_document().as_str(), buffer.rev),
                ("Jéllo!", 2),
                "{what}"
            );
        }
        assert!(buffer.falls_out_of_step());
        assert!(!buffer.falls_out_of_step(), "it is told once");
        buffer.set_text("all of it", 9);
        assert_eq!(buffer.update(&[edit(0..3, "each", 9)], 10), Ok(()));
        assert_eq!(buffer.get_document(), "each of it");
        assert!(buffer.falls_out_of_step(), "the next time is news again");
    }

    #[test]
    fn a_file_that_is_no_text_is_not_opened() {
        let folder = tempfile::tempdir().unwrap();
        let open =
            |name: &str| Buffer::open(BufferId::next(), folder.path().join(name));
        std::fs::write(folder.path().join("a.bin"), [0xff, 0x00]).unwrap();
        assert!(matches!(open("a.bin"), Err(CannotOpen::NotText(_))));
        assert!(matches!(open(""), Err(CannotOpen::Unreadable(_))));
        let new = open("new.txt").unwrap();
        assert_eq!(
            (new.rope.is_empty(), new.text_from),
            (true, DiskStamp::NoFile)
        );
    }

    #[test]
    fn a_save_after_one_that_broke_off_is_not_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine, longer");
    }

    #[test]
    fn a_change_after_a_save_that_broke_off_is_not_written_over() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        std::fs::write(&path, "theirs").unwrap();
        let theirs = disk::stamp(&path).unwrap();
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert_eq!(ended, Saved::Refused(theirs));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
    }

    #[test]
    fn a_save_writes_over_what_it_names_and_no_other_change() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        std::fs::write(&path, "one").unwrap();
        let one = disk::stamp(&path).unwrap();
        std::fs::write(&path, "two").unwrap();
        let two = disk::stamp(&path).unwrap();
        let ended = save(&mut buffer, &Overwrite::Only(one));
        assert_eq!(ended, Saved::Refused(two.clone()));
        // The copy that a save keeps while it writes does not stay either.
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        assert_eq!(save(&mut buffer, &Overwrite::Only(two)), Saved::Written);
        assert_eq!(buffer.text_from, disk::stamp(&path).unwrap());
        std::fs::write(&path, "three").unwrap();
        assert_eq!(save(&mut buffer, &Overwrite::Anything), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn a_check_refuses_what_the_save_would() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let mut check = |over: &Overwrite| buffer.check_save(over).unwrap();
        assert_eq!(check(&Overwrite::Nothing), None);
        std::fs::write(&path, "theirs").unwrap();
        let theirs = disk::stamp(&path).unwrap();
        assert_eq!(check(&Overwrite::Nothing), Some(theirs.clone()));
        assert_eq!(check(&Overwrite::Only(theirs)), None);
        std::fs::write(&path, "mine").unwrap();
        assert_eq!(check(&Overwrite::Nothing), None);
        // The disk had the text, so what a formatter makes of it can be written.
        buffer.rope = Rope::from("mine, formatted");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(buffer.check_save(&Overwrite::Nothing).unwrap(), None);
    }

    #[test]
    fn a_large_file_is_asked_about_only_once_it_has_changed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(17 * 1024 * 1024).unwrap();
        let mut buffer = Buffer::open(BufferId::next(), path.clone()).unwrap();
        assert!(matches!(buffer.text_from, DiskStamp::Large { .. }));
        for _ in 0..2 {
            assert_eq!(buffer.check_save(&Overwrite::Nothing).unwrap(), None);
            assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
            assert!(matches!(buffer.text_from, DiskStamp::Large { .. }));
        }
        file.set_len(18 * 1024 * 1024).unwrap();
        let theirs = disk::stamp(&path).unwrap();
        let checked = buffer.check_save(&Overwrite::Nothing).unwrap();
        assert_eq!(checked, Some(theirs.clone()));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert_eq!(ended, Saved::Refused(theirs.clone()));
        let ended = save(&mut buffer, &Overwrite::Only(theirs));
        assert_eq!(ended, Saved::Written);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 17 * 1024 * 1024);
    }

    /// The names in `folder`, sorted, but for a.txt.
    fn beside(folder: &Path) -> Vec<String> {
        let names = std::fs::read_dir(folder).unwrap();
        let name =
            |entry: std::fs::DirEntry| entry.file_name().into_string().unwrap();
        let mut names: Vec<_> = names.map(|entry| name(entry.unwrap())).collect();
        names.retain(|name| name != "a.txt");
        names.sort();
        names
    }

    /// Whether the file cannot be written then: root can all the same.
    fn set_readonly(path: &Path, readonly: bool) -> bool {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(readonly);
        std::fs::set_permissions(path, permissions).unwrap();
        std::fs::File::options().write(true).open(path).is_err()
    }

    #[test]
    fn a_bak_file_of_the_persons_own_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let bak = folder.path().join("a.txt.bak");
        std::fs::write(&path, "alpha").unwrap();
        std::fs::write(&bak, "my own").unwrap();
        let stays = |after: &str| {
            let text = std::fs::read_to_string(&bak);
            assert_eq!(text.ok().as_deref(), Some("my own"), "after {after}");
        };
        let mut buffer = open(&path, "mine, longer");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        stays("a save");
        WRITES_LEFT.set(Some(4));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(matches!(ended, Saved::Broken(_)), "{ended:?}");
        stays("a save that broke off");
        std::fs::write(&path, "theirs").unwrap();
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(matches!(ended, Saved::Refused(_)), "{ended:?}");
        stays("a refused save");
    }

    #[test]
    fn a_file_that_cannot_be_written_has_no_copy_left_beside_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let is_readonly = set_readonly(&path, true);
        let ended = buffer.save(buffer.rev, true, &Overwrite::Nothing);
        assert_eq!(ended.is_err(), is_readonly);
        assert!(beside(folder.path()).is_empty());
        set_readonly(&path, false);
    }

    #[test]
    fn a_save_that_breaks_off_keeps_what_was_there_until_one_works() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine, longer");
        // The second one finds the half that the first one left, which needs no copy.
        for left in [4, 6] {
            WRITES_LEFT.set(Some(left));
            let ended = save(&mut buffer, &Overwrite::Nothing);
            let Saved::Broken(message) = ended else {
                panic!("{ended:?}");
            };
            let names = beside(folder.path());
            let [copy] = names.as_slice() else {
                panic!("{names:?}");
            };
            assert!(message.contains(copy), "{message:?} names {copy:?}");
            let kept = std::fs::read_to_string(folder.path().join(copy));
            assert_eq!(kept.unwrap(), "alpha");
        }
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine, longer");
        assert!(beside(folder.path()).is_empty());
    }

    /// The file has only half of Lapce's text then.
    #[test]
    fn a_kept_copy_outlives_a_save_that_cannot_begin() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        if set_readonly(&path, true) {
            let ended = buffer.save(buffer.rev, true, &Overwrite::Nothing);
            assert!(ended.is_err(), "{ended:?}");
            assert_eq!(beside(folder.path()).len(), 1);
        }
        set_readonly(&path, false);
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert!(beside(folder.path()).is_empty());
    }

    #[test]
    fn a_kept_copy_that_was_changed_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        let names = beside(folder.path());
        let copy = folder.path().join(&names[0]);
        std::fs::write(&copy, "alpha, and more").unwrap();
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "alpha, and more");
    }

    #[test]
    fn a_file_of_the_longest_name_can_be_saved() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("n".repeat(255));
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_kept_copy_is_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        a_broken_save(&folder.path().join("a.txt"));
        let copy = folder.path().join(&beside(folder.path())[0]);
        let mode = std::fs::metadata(copy).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    #[test]
    fn a_text_can_come_from_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = open(&path, "mine");
        assert_eq!(buffer.text_from, DiskStamp::NoFile);
        std::fs::write(&path, "").unwrap();
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(
            matches!(ended, Saved::Refused(_)),
            "an empty file is one too"
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
    }

    #[test]
    fn a_change_during_the_copy_is_not_written_over() {
        for over in [
            Overwrite::Nothing,
            Overwrite::Only(disk::stamp_of_bytes([b"alpha".as_slice()])),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("a.txt");
            std::fs::write(&path, "alpha").unwrap();
            let mut buffer = open(&path, "mine");
            let theirs = path.clone();
            AFTER_COPY.set(Some(Box::new(move || {
                std::fs::write(theirs, "theirs").unwrap()
            })));
            assert_eq!(
                save(&mut buffer, &over),
                Saved::Refused(disk::stamp(&path).unwrap())
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
            assert!(
                beside(folder.path()).is_empty(),
                "{:?}",
                beside(folder.path())
            );
        }
    }

    #[test]
    fn a_file_deleted_during_the_copy_is_written_again() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let gone = path.clone();
        AFTER_COPY.set(Some(Box::new(move || std::fs::remove_file(gone).unwrap())));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert_eq!(ended, Saved::Written);
        assert!(
            beside(folder.path()).is_empty(),
            "{:?}",
            beside(folder.path())
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_after_the_copy_has_none_left_beside_it() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let shut = path.clone();
        AFTER_COPY.set(Some(Box::new(move || {
            std::fs::set_permissions(shut, std::fs::Permissions::from_mode(0o000))
                .unwrap()
        })));
        let ended = buffer.save(buffer.rev, true, &Overwrite::Nothing);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .unwrap();
        // Root can read it all the same.
        assert!(
            beside(folder.path()).is_empty(),
            "{ended:?} leaves {:?}",
            beside(folder.path())
        );
    }

    #[test]
    fn a_file_with_the_name_of_the_copy_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        for name in ["a.txt.aigent-copy", "a.txt.aigent-copy2"] {
            std::fs::write(folder.path().join(name), "my own").unwrap();
        }
        let mut buffer = open(&path, "mine, longer");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        WRITES_LEFT.set(Some(4));
        let Saved::Broken(message) = save(&mut buffer, &Overwrite::Nothing) else {
            panic!()
        };
        assert!(message.contains("a.txt.aigent-copy3"), "{message}");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(
            beside(folder.path()),
            ["a.txt.aigent-copy", "a.txt.aigent-copy2"]
        );
        for name in beside(folder.path()) {
            assert_eq!(
                std::fs::read_to_string(folder.path().join(name)).unwrap(),
                "my own"
            );
        }
    }

    /// What another program wrote over our half gets a copy of its own before it is written over.
    #[test]
    fn a_change_over_the_half_gets_a_copy_too() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        std::fs::write(&path, "theirs").unwrap();
        let theirs = disk::stamp(&path).unwrap();
        WRITES_LEFT.set(Some(4));
        let Saved::Broken(message) = save(&mut buffer, &Overwrite::Only(theirs))
        else {
            panic!()
        };
        assert!(message.contains("a.txt.aigent-copy2"), "{message}");
        let read =
            |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!(
            (
                read("a.txt.aigent-copy").as_str(),
                read("a.txt.aigent-copy2").as_str()
            ),
            ("alpha", "theirs")
        );
    }

    #[test]
    fn a_link_has_its_copy_beside_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let (real, links) =
            (folder.path().join("real"), folder.path().join("links"));
        std::fs::create_dir(&real).unwrap();
        std::fs::create_dir(&links).unwrap();
        std::fs::write(real.join("b.txt"), "alpha").unwrap();
        std::os::unix::fs::symlink(real.join("b.txt"), links.join("a.txt")).unwrap();
        let mut buffer = open(&links.join("a.txt"), "mine, longer");
        WRITES_LEFT.set(Some(4));
        assert!(matches!(
            save(&mut buffer, &Overwrite::Nothing),
            Saved::Broken(_)
        ));
        assert_eq!(
            std::fs::read_to_string(real.join("b.txt.aigent-copy")).unwrap(),
            "alpha"
        );
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert!(links.join("a.txt").is_symlink());
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&links).unwrap().count(), 1);
    }

    #[test]
    fn a_kept_copy_goes_after_its_folder_is_renamed() {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("old"), folder.path().join("new"));
        std::fs::create_dir(&old).unwrap();
        let mut buffer = a_broken_save(&old.join("a.txt"));
        std::fs::rename(&old, &new).unwrap();
        buffer.set_path(new.join("a.txt"));
        assert_eq!(beside(&new).len(), 1);
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert!(beside(&new).is_empty());
        // The file alone gets another name, and its copy keeps its own.
        WRITES_LEFT.set(Some(4));
        assert!(matches!(
            save(&mut buffer, &Overwrite::Nothing),
            Saved::Broken(_)
        ));
        std::fs::rename(new.join("a.txt"), new.join("z.txt")).unwrap();
        buffer.set_path(new.join("z.txt"));
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(beside(&new), ["z.txt"]);
    }
}
