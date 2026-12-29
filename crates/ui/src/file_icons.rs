//! The icon of a file by its name, its extension or its language. The pictures are of Seti UI, their licence
//! is next to them, and they take the colours of the theme. What has none gets one of Lucide.

use std::borrow::Cow;
use std::path::Path;

use gpui_kit::component::{ActiveTheme, Icon};
use gpui_kit::{App, AssetSource, Result, SharedString, Styled, assets};
use language::Language;

/// Where the pictures are among the assets.
const FOLDER: &str = "file-icons/";

#[derive(Clone, Copy)]
enum Colour {
    Blue,
    Green,
    Magenta,
    Red,
    Yellow,
    /// The one of less important texts.
    Muted,
}

struct Picture {
    path: &'static str,
    data: &'static [u8],
    colour: Colour,
    /// The ids from the table of languages.
    languages: &'static [&'static str],
    /// Those of files that are in no language, or say more than it.
    extensions: &'static [&'static str],
    /// Whole names in small letters.
    files: &'static [&'static str],
}

macro_rules! picture {
    ($name:literal, $colour:ident, $languages:expr, $extensions:expr, $files:expr) => {
        Picture {
            path: concat!("file-icons/", $name, ".svg"),
            data: include_bytes!(concat!("../file-icons/", $name, ".svg")),
            colour: Colour::$colour,
            languages: $languages,
            extensions: $extensions,
            files: $files,
        }
    };
}

/// The name of the picture, its colour, then the languages, the extensions and the names it is for.
#[rustfmt::skip]
const PICTURES: [Picture; 74] = [
    picture!("asm", Red, &["nasm", "llvm", "llvm-mir", "ld"], &[], &[]),
    picture!("audio", Magenta, &[], &["mp3", "wav", "flac", "ogg", "m4a", "aac"], &[]),
    picture!("bazel", Green, &[], &["bazel", "bzl"], &[]),
    picture!("c", Blue, &["c", "opencl"], &[], &[]),
    picture!("c-sharp", Blue, &["csharp"], &["sln"], &[]),
    picture!("clojure", Green, &["clojure"], &[], &[]),
    picture!("config", Muted, &["ini", "hosts", "passwd", "sshclientconfig", "git-config", "kdl", "ron", "just", "pkl", "cue", "dhall", "jsonnet", "nu", "smithy"], &["conf", "cnf", "env"], &[]),
    picture!("cpp", Blue, &["cpp"], &[], &[]),
    picture!("css", Blue, &["css"], &[], &[]),
    picture!("csv", Green, &[], &["csv", "tsv"], &[]),
    picture!("d", Red, &["d"], &[], &[]),
    picture!("dart", Blue, &["dart"], &[], &[]),
    picture!("db", Magenta, &["sql", "ql"], &["db", "sqlite", "sqlite3"], &[]),
    picture!("docker", Blue, &["dockerfile"], &[], &[".dockerignore", "docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"]),
    picture!("editorconfig", Muted, &[], &[], &[".editorconfig"]),
    picture!("elixir", Magenta, &["elixir"], &[], &[]),
    picture!("elm", Blue, &["elm"], &[], &[]),
    picture!("eslint", Magenta, &[], &[], &[".eslintrc", ".eslintrc.json", ".eslintignore", "eslint.config.js", "eslint.config.mjs", "eslint.config.ts"]),
    picture!("f-sharp", Blue, &["fsharp"], &[], &[]),
    picture!("font", Red, &[], &["ttf", "otf", "woff", "woff2", "eot"], &[]),
    picture!("git", Red, &["git-commit", "git-rebase", "gitattributes", "diff"], &[], &[".gitignore", ".gitattributes", ".gitmodules", ".gitkeep", ".gitconfig"]),
    picture!("go", Blue, &["go", "gomod", "gowork", "gotmpl"], &[], &["go.sum"]),
    picture!("gradle", Green, &["groovy"], &["gradle"], &["gradlew", "gradlew.bat"]),
    picture!("graphql", Magenta, &["graphql"], &[], &[]),
    picture!("haskell", Magenta, &["haskell", "agda"], &[], &[]),
    picture!("haxe", Yellow, &["haxe"], &[], &[]),
    picture!("html", Yellow, &["html", "astro"], &[], &[]),
    picture!("image", Magenta, &[], &["png", "jpg", "jpeg", "gif", "webp", "ico", "icns", "bmp", "avif", "tiff"], &[]),
    picture!("java", Red, &["java"], &["jar", "class"], &[]),
    picture!("javascript", Yellow, &["javascript"], &[], &[]),
    picture!("jinja", Red, &["jinja"], &[], &[]),
    picture!("json", Yellow, &["json", "json5"], &[], &[]),
    picture!("julia", Magenta, &["julia"], &[], &[]),
    picture!("kotlin", Magenta, &["kotlin"], &[], &[]),
    picture!("license", Yellow, &[], &[], &["license", "license.txt", "license.md", "licence", "licence.md", "license-mit", "license-apache", "copying", "notice"]),
    picture!("lock", Green, &["pem"], &["lock", "key", "pub"], &["package-lock.json", "bun.lockb", "pnpm-lock.yaml"]),
    picture!("lua", Blue, &["lua"], &[], &[]),
    picture!("makefile", Yellow, &["make", "cmake", "meson"], &[], &["taskfile.yml", "taskfile.yaml"]),
    picture!("markdown", Blue, &["markdown", "rst"], &[], &[]),
    picture!("mustache", Yellow, &["glimmer"], &["mustache"], &[]),
    picture!("npm", Red, &[], &[], &["package.json", ".npmrc", ".npmignore"]),
    picture!("ocaml", Yellow, &["ocaml", "ocaml-interface"], &[], &[]),
    picture!("pdf", Red, &[], &["pdf"], &[]),
    picture!("php", Magenta, &["php", "blade"], &[], &[]),
    picture!("powershell", Blue, &["powershell"], &[], &[]),
    picture!("prisma", Blue, &["prisma"], &[], &[]),
    picture!("python", Blue, &["python"], &["ipynb"], &[]),
    picture!("r", Blue, &["r"], &[], &[]),
    picture!("react", Blue, &["jsx", "tsx"], &[], &[]),
    picture!("ruby", Red, &["ruby"], &[], &[]),
    picture!("rust", Muted, &["rust"], &[], &[]),
    picture!("sass", Magenta, &["scss"], &["sass"], &[]),
    picture!("scala", Red, &["scala"], &[], &[]),
    picture!("settings", Muted, &["toml"], &[], &[]),
    picture!("shell", Green, &["bash", "fish"], &[], &[]),
    picture!("svelte", Red, &["svelte"], &[], &[]),
    picture!("svg", Magenta, &[], &["svg"], &[]),
    picture!("swift", Yellow, &["swift"], &[], &[]),
    picture!("terraform", Magenta, &["hcl"], &[], &[]),
    picture!("tex", Blue, &["latex", "bibtex", "typst"], &[], &[]),
    picture!("tsconfig", Blue, &[], &[], &["tsconfig.json", "jsconfig.json", "tsconfig.base.json"]),
    picture!("typescript", Blue, &["typescript"], &[], &[]),
    picture!("video", Magenta, &[], &["mp4", "mov", "avi", "mkv", "webm"], &[]),
    picture!("vite", Yellow, &[], &[], &["vite.config.js", "vite.config.ts", "vite.config.mjs", "vitest.config.ts"]),
    picture!("vue", Green, &["vue"], &[], &[]),
    picture!("wasm", Magenta, &["wat", "wit"], &["wasm"], &[]),
    picture!("webpack", Blue, &[], &[], &["webpack.config.js", "webpack.config.ts"]),
    picture!("word", Blue, &[], &["doc", "docx", "odt"], &[]),
    picture!("xls", Green, &[], &["xls", "xlsx", "ods"], &[]),
    picture!("xml", Yellow, &["xml"], &[], &[]),
    picture!("yarn", Blue, &[], &[], &["yarn.lock"]),
    picture!("yml", Magenta, &["yaml"], &[], &[]),
    picture!("zig", Yellow, &["zig"], &[], &[]),
    picture!("zip", Muted, &[], &["zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "dmg"], &[]),
];

/// The assets of the application: every icon of Lucide and the pictures of files.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if !path.starts_with(FOLDER) {
            return assets::AllAssets.load(path);
        }
        let picture = PICTURES.iter().find(|it| it.path == path);
        Ok(picture.map(|it| Cow::Borrowed(it.data)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let pictures = PICTURES.iter().map(|it| SharedString::from(it.path));
        let pictures = pictures.filter(|it| it.starts_with(path));
        let mut all = assets::AllAssets.list(path)?;
        all.extend(pictures);
        Ok(all)
    }
}

/// What the name says is stronger than the extension, and that is stronger than the language.
fn picture_of(path: &str) -> Option<&'static Picture> {
    let name = Path::new(path).file_name()?.to_str()?.to_lowercase();
    let extension = name.rsplit_once('.').map(|(_, it)| it);
    let of_extension = |it: &&Picture| {
        extension.is_some_and(|extension| it.extensions.contains(&extension))
    };
    let language = Language::of_path(path).id;
    let mut pictures = PICTURES.iter();
    let named = pictures.find(|it| it.files.contains(&name.as_str()));
    named
        .or_else(|| PICTURES.iter().find(of_extension))
        .or_else(|| PICTURES.iter().find(|it| it.languages.contains(&language)))
}

/// The icon of the file in the colour that belongs to it.
pub fn file_icon(path: &str, cx: &App) -> Icon {
    let theme = cx.theme();
    let Some(picture) = picture_of(path) else {
        let is_code = Language::of_path(path).id != Language::PLAIN.id;
        let icon = match is_code {
            true => assets::IconName::FileCode,
            false => assets::IconName::File,
        };
        return Icon::new(icon).text_color(theme.muted_foreground);
    };
    let colour = match picture.colour {
        Colour::Blue => theme.blue,
        Colour::Green => theme.green,
        Colour::Magenta => theme.magenta,
        Colour::Red => theme.red,
        Colour::Yellow => theme.yellow,
        Colour::Muted => theme.muted_foreground,
    };
    Icon::empty().path(picture.path).text_color(colour)
}

#[cfg(test)]
mod tests {
    use gpui_kit::AssetSource;
    use language::{LANGUAGES, Language};

    use super::{Assets, PICTURES, picture_of};

    fn name(path: &str) -> Option<&'static str> {
        let path = picture_of(path)?.path;
        path.strip_prefix("file-icons/")?.strip_suffix(".svg")
    }

    #[test]
    fn a_file_has_its_picture_by_name_extension_and_language() {
        for (path, wanted) in [
            ("src/main.rs", Some("rust")),
            ("Cargo.toml", Some("settings")),
            ("Cargo.lock", Some("lock")),
            ("a/package.json", Some("npm")),
            ("a/other.json", Some("json")),
            ("views/index.blade.php", Some("php")),
            ("App.TSX", Some("react")),
            ("logo.svg", Some("svg")),
            ("Taskfile.yml", Some("makefile")),
            ("LICENSE", Some("license")),
            ("notes", None),
            ("", None),
        ] {
            assert_eq!(name(path), wanted, "{path}");
        }
    }

    #[test]
    fn the_pictures_are_there_and_name_languages_that_are() {
        for picture in &PICTURES {
            let data = Assets.load(picture.path).unwrap().unwrap();
            assert!(data.starts_with(b"<svg"), "{}", picture.path);
            for id in picture.languages {
                assert!(LANGUAGES.iter().any(|it| it.id == *id), "{id}");
            }
        }
        assert!(Assets.load("icons/file.svg").unwrap().is_some());
        assert!(Assets.load("file-icons/none.svg").unwrap().is_none());
    }

    /// The others have the sheet with a code on it.
    #[test]
    fn only_languages_that_are_seldom_seen_have_no_picture() {
        let has = |it: &&Language| {
            PICTURES
                .iter()
                .any(|picture| picture.languages.contains(&it.id))
        };
        let without = LANGUAGES.iter().filter(|it| !has(it)).count();
        assert!(without * 2 < LANGUAGES.len(), "{without}");
        for id in [
            "rust",
            "typescript",
            "tsx",
            "javascript",
            "php",
            "python",
            "go",
            "java",
            "c",
            "cpp",
            "csharp",
            "ruby",
            "swift",
            "kotlin",
            "bash",
            "sql",
            "html",
            "css",
            "scss",
            "vue",
            "svelte",
            "json",
            "yaml",
            "toml",
            "xml",
            "markdown",
            "dockerfile",
            "make",
        ] {
            let language = LANGUAGES.iter().find(|it| it.id == id).unwrap();
            assert!(has(&language), "{id}");
        }
    }
}
