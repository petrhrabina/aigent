//! The table of languages. A new language is one more row, and where the release calls its grammar
//! otherwise than by the id, the row says so.

use crate::{Comment, Indent, Language, Source};

const ROUND_SQUARE_CURLY: &[(&str, &str)] = &[("(", ")"), ("[", "]"), ("{", "}")];

/// A line that ends with a colon.
const COLON: &str = r":\s*$";
/// The ends of lines that open a block in shells.
const SHELL: &str = r"\b(then|do|else|in)\s*$";
const FISH: &str = r"^\s*(if|else|for|while|function|switch|case|begin)\b";
const LUA: &str = r"\b(then|do|else|repeat|function\b.*\))\s*$";
const RUBY: &str = r"^\s*(def|class|module|if|unless|while|until|case|begin|for|else|elsif|when|rescue|ensure)\b|\bdo(\s*\|.*\|)?\s*$";
const ELIXIR: &str = r"(\b(do|else|fn)|->)\s*$";
const JULIA: &str = r"^\s*(function|macro|if|elseif|else|for|while|let|begin|try|catch|finally|struct|mutable struct|module)\b|\bdo\b[^)]*$";
/// The targets of a rule, but no variable.
const MAKE: &str = r"^[^\s:#=][^:=]*::?([^=]|$)";

/// A language of the release, by default with the grammar of its own name, the usual brackets and
/// quotes, four spaces and no comments.
const fn language(id: &'static str, name: &'static str) -> Language {
    Language {
        id,
        name,
        files: &[],
        extensions: &[],
        comment: None,
        indent: Indent::Spaces(4),
        brackets: ROUND_SQUARE_CURLY,
        quotes: "\"'",
        opens: None,
        source: Source::Release {
            library: id,
            queries: id,
        },
        inside: &[],
    }
}

/// One that is compiled in the kit under its id.
const fn compiled(id: &'static str, name: &'static str) -> Language {
    language(id, name).from(Source::Kit(id))
}

impl Language {
    const fn files(mut self, files: &'static [&'static str]) -> Self {
        self.files = files;
        self
    }

    const fn ext(mut self, extensions: &'static [&'static str]) -> Self {
        self.extensions = extensions;
        self
    }

    const fn line(mut self, start: &'static str) -> Self {
        self.comment = Some(Comment::Line(start));
        self
    }

    const fn block(mut self, open: &'static str, close: &'static str) -> Self {
        self.comment = Some(Comment::Block(open, close));
        self
    }

    const fn spaces(mut self, count: u8) -> Self {
        self.indent = Indent::Spaces(count);
        self
    }

    const fn tabs(mut self) -> Self {
        self.indent = Indent::Tab;
        self
    }

    const fn quotes(mut self, quotes: &'static str) -> Self {
        self.quotes = quotes;
        self
    }

    const fn opens(mut self, line: &'static str) -> Self {
        self.opens = Some(line);
        self
    }

    const fn from(mut self, source: Source) -> Self {
        self.source = source;
        self
    }

    /// The release has the library and the queries under other names than the id.
    const fn grammar(self, library: &'static str, queries: &'static str) -> Self {
        self.from(Source::Release { library, queries })
    }

    const fn inside(mut self, languages: &'static [&'static str]) -> Self {
        self.inside = languages;
        self
    }
}

pub(crate) const PLAIN: Language = Language {
    brackets: &[],
    ..language("text", "Plain Text")
        .ext(&["txt", "text"])
        .quotes("")
        .from(Source::Nowhere)
};

/// In the order of the names, as the user chooses from them.
#[rustfmt::skip]
pub static LANGUAGES: &[Language] = &[
    language("ada", "Ada").ext(&["adb", "ads", "ada"]).line("--").spaces(3).quotes("\""),
    language("adl", "ADL").ext(&["adl"]).line("//").spaces(2).quotes("\""),
    language("agda", "Agda").ext(&["agda"]).line("--").spaces(2).quotes("\""),
    language("astro", "Astro").ext(&["astro"]).block("<!--", "-->").spaces(2).quotes("\"'`"),
    language("bass", "Bass").ext(&["bass"]).line(";").spaces(2).quotes("\""),
    language("beancount", "Beancount").ext(&["beancount", "bean"]).line(";").spaces(2).quotes("\""),
    language("bibtex", "BibTeX").ext(&["bib"]).line("%").spaces(2).quotes("\""),
    language("bitbake", "BitBake").ext(&["bb", "bbappend", "bbclass"]).line("#"),
    language("blade", "Blade").ext(&["blade.php"]).block("{{--", "--}}"),
    language("c", "C").ext(&["c", "h"]).line("//"),
    language("csharp", "C#").ext(&["cs", "csx"]).line("//").grammar("c-sharp", "c-sharp"),
    language("cpp", "C++").ext(&["cpp", "cxx", "cc", "c++", "hpp", "hxx", "hh", "h++", "ipp", "ixx", "cppm", "ino"]).line("//"),
    language("clojure", "Clojure").files(&["build.boot"]).ext(&["clj", "edn", "cljs", "cljc", "cljd", "clj_kondo"]).line(";").spaces(2).quotes("\""), // spellchecker:disable-line
    language("cmake", "CMake").files(&["cmakelists.txt"]).ext(&["cmake"]).line("#").spaces(2).quotes("\""),
    compiled("css", "CSS").ext(&["css"]).block("/*", "*/").spaces(2),
    language("csv", "CSV").ext(&["csv"]).quotes("\"").from(Source::Compiled),
    language("cue", "CUE").ext(&["cue"]).line("//").tabs(),
    language("d", "D").ext(&["d", "di", "dlang"]).line("//"),
    language("dart", "Dart").ext(&["dart"]).line("//").spaces(2),
    language("dhall", "Dhall").ext(&["dhall"]).line("--").spaces(2).quotes("\""),
    compiled("diff", "Diff").ext(&["diff", "patch", "rej"]).quotes(""),
    language("dockerfile", "Dockerfile").files(&["dockerfile", "containerfile"]).ext(&["dockerfile", "containerfile"]).line("#"),
    language("dot", "DOT").ext(&["dot", "gv"]).line("//").quotes("\""),
    language("elixir", "Elixir").files(&["mix.lock"]).ext(&["ex", "exs"]).line("#").spaces(2).opens(ELIXIR),
    language("elm", "Elm").ext(&["elm"]).line("--").quotes("\""),
    language("erlang", "Erlang").files(&["rebar.config", "rebar.lock"]).ext(&["erl", "hrl", "app.src"]).line("%"),
    language("fsharp", "F#").ext(&["fs", "fsi", "fsx"]).line("//").quotes("\""),
    language("fish", "Fish").ext(&["fish"]).line("#").opens(FISH),
    language("fluent", "Fluent").ext(&["ftl"]).line("#").quotes("\"").from(Source::Nowhere),
    language("forth", "Forth").ext(&["fth", "forth", "4th"]).line("\\").spaces(2).quotes(""),
    language("fortran", "Fortran").ext(&["f90", "f95", "f03", "f08", "f", "for"]).line("!").spaces(2),
    language("gitattributes", "Git Attributes").files(&[".gitattributes"]).line("#").quotes("\"").grammar("gitattributes", "git-attributes"),
    language("git-commit", "Git Commit").files(&["commit_editmsg", "merge_msg", "tag_editmsg"]).line("#").quotes(""),
    language("git-config", "Git Config").files(&[".gitconfig", ".gitmodules"]).ext(&["gitconfig"]).line("#").tabs().quotes("\""),
    language("git-rebase", "Git Rebase").files(&["git-rebase-todo"]).line("#").quotes(""),
    language("gleam", "Gleam").ext(&["gleam"]).line("//").spaces(2).quotes("\""),
    language("glsl", "GLSL").ext(&["glsl", "vs", "gs", "csh", "vsh", "gsh", "fsh", "cshader", "vshader", "gshader", "fshader", "comp", "vert", "geom", "frag", "tesc", "tese", "mesh", "task", "rgen", "rint", "rahit", "rchit", "rmiss", "rcall"]).line("//"),
    language("gn", "GN").ext(&["gn", "gni"]).line("#").spaces(2).quotes("\""),
    compiled("go", "Go").ext(&["go"]).line("//").tabs().quotes("\"'`"),
    language("gomod", "Go Module").files(&["go.mod"]).line("//").tabs(),
    language("gotmpl", "Go Template").ext(&["gotmpl", "tmpl"]).block("{{/*", "*/}}").spaces(2).quotes("\"`"),
    language("gowork", "Go Workspace").files(&["go.work"]).line("//").tabs(),
    language("graphql", "GraphQL").ext(&["graphql", "gql", "graphqls"]).line("#").spaces(2).quotes("\""),
    language("groovy", "Groovy").files(&["jenkinsfile"]).ext(&["groovy", "gradle"]).line("//"),
    language("glimmer", "Handlebars").ext(&["hbs", "handlebars"]).block("{{!--", "--}}").spaces(2),
    language("hare", "Hare").ext(&["ha"]).line("//").tabs(),
    language("haskell", "Haskell").ext(&["hs", "hs-boot"]).line("--").spaces(2).quotes("\""),
    language("haxe", "Haxe").ext(&["hx"]).line("//").spaces(2).from(Source::Nowhere),
    language("hcl", "HCL").ext(&["hcl", "tf", "tfvars"]).line("#").spaces(2).quotes("\""),
    language("hosts", "Hosts").files(&["hosts"]).line("#").quotes(""),
    compiled("html", "HTML").ext(&["html", "htm", "xhtml"]).block("<!--", "-->").spaces(2),
    language("ini", "INI").files(&[".editorconfig", ".npmrc"]).ext(&["ini", "cfg", "desktop", "service", "properties"]).line(";").quotes("\""),
    language("java", "Java").ext(&["java"]).line("//"),
    compiled("javascript", "JavaScript").ext(&["js", "cjs", "mjs"]).line("//").spaces(2).quotes("\"'`"),
    compiled("jsx", "JavaScript React").ext(&["jsx"]).line("//").spaces(2).quotes("\"'`").from(Source::Kit("tsx")),
    language("jinja", "Jinja").ext(&["jinja", "jinja2", "j2", "twig"]).block("{#", "#}").grammar("jinja2", "jinja"),
    compiled("json", "JSON").files(&["composer.lock", ".babelrc", ".prettierrc"]).ext(&["json", "jsonc", "har", "webmanifest"]).line("//").spaces(2).quotes("\""),
    language("json5", "JSON5").ext(&["json5"]).line("//").spaces(2),
    language("jsonnet", "Jsonnet").ext(&["jsonnet", "libsonnet"]).line("//").spaces(2),
    language("julia", "Julia").ext(&["jl", "julia"]).line("#").quotes("\"").opens(JULIA),
    language("just", "Just").files(&["justfile", ".justfile"]).ext(&["just"]).line("#").quotes("\"'`").opens(MAKE),
    language("kdl", "KDL").ext(&["kdl"]).line("//").quotes("\""),
    language("kotlin", "Kotlin").ext(&["kt", "kts", "ktm"]).line("//"),
    language("latex", "LaTeX").ext(&["tex", "sty", "cls"]).line("%").spaces(2).quotes("$"),
    language("ld", "Linker Script").ext(&["ld", "lds"]).block("/*", "*/").spaces(2).quotes("\""),
    language("llvm", "LLVM").ext(&["ll"]).line(";").spaces(2).quotes("\""),
    language("llvm-mir", "LLVM MIR").ext(&["mir"]).line(";").spaces(2).quotes("\""),
    language("log", "Log").ext(&["log"]).quotes(""),
    language("lua", "Lua").ext(&["lua", "rockspec"]).line("--").spaces(2).opens(LUA),
    compiled("make", "Makefile").files(&["makefile", "gnumakefile"]).ext(&["mk", "mak", "make"]).line("#").tabs().opens(MAKE),
    compiled("markdown", "Markdown").ext(&["md", "mdx", "markdown"]).block("<!--", "-->").spaces(2).quotes("`"),
    language("meson", "Meson").files(&["meson.build", "meson_options.txt"]).line("#").spaces(2).quotes("'"),
    language("nasm", "NASM").ext(&["asm", "nasm"]).line(";"),
    language("nix", "Nix").ext(&["nix"]).line("#").spaces(2).quotes("\""),
    language("nu", "Nushell").ext(&["nu"]).line("#").quotes("\"'`"),
    language("ocaml", "OCaml").ext(&["ml"]).block("(*", "*)").spaces(2).quotes("\""),
    language("ocaml-interface", "OCaml Interface").ext(&["mli"]).block("(*", "*)").spaces(2).quotes("\""),
    language("odin", "Odin").ext(&["odin"]).line("//").tabs(),
    language("opencl", "OpenCL").ext(&["cl"]).line("//"),
    language("pascal", "Pascal").ext(&["pas", "pp", "lpr", "dpr"]).line("//").spaces(2).quotes("'"),
    language("passwd", "Password File").files(&["passwd"]).quotes(""),
    language("pem", "PEM").ext(&["pem", "cert", "crt"]).quotes(""),
    compiled("php", "PHP").files(&["artisan"]).ext(&["php", "php3", "php4", "php5", "phtml"]).line("//"),
    language("pkl", "Pkl").ext(&["pkl", "pcf"]).line("//").spaces(2).quotes("\""),
    language("powershell", "PowerShell").ext(&["ps1", "psm1", "psd1"]).line("#"),
    language("prisma", "Prisma").ext(&["prisma"]).line("//").spaces(2).quotes("\""),
    language("protobuf", "Protocol Buffers").ext(&["proto"]).line("//").spaces(2),
    compiled("python", "Python").files(&["sconstruct"]).ext(&["py", "pyi", "pyw"]).line("#").opens(COLON),
    language("ql", "QL").ext(&["ql", "qll"]).line("//").spaces(2).from(Source::Nowhere),
    language("r", "R").files(&[".rprofile"]).ext(&["r"]).line("#").spaces(2),
    language("rcl", "RCL").ext(&["rcl"]).line("//").spaces(2).quotes("\"").from(Source::Nowhere),
    language("rego", "Rego").ext(&["rego"]).line("#").tabs().quotes("\"`"),
    language("regex", "Regular Expression").ext(&["regex"]).quotes(""),
    language("rst", "reStructuredText").ext(&["rst"]).line("..").spaces(3).quotes("`"),
    language("ron", "RON").ext(&["ron"]).line("//").quotes("\""),
    language("ruby", "Ruby").files(&["gemfile", "rakefile", "podfile", "fastfile", "brewfile", "vagrantfile"]).ext(&["rb", "rake", "gemspec", "ru", "podspec"]).line("#").spaces(2).opens(RUBY),
    compiled("rust", "Rust").ext(&["rs"]).line("//").quotes("\""),
    language("scala", "Scala").ext(&["scala", "sc", "sbt"]).line("//").spaces(2).quotes("\""),
    language("scheme", "Scheme").ext(&["scm", "ss", "sld"]).line(";").spaces(2).quotes("\""),
    language("scss", "SCSS").ext(&["scss"]).line("//").spaces(2),
    compiled("bash", "Shell Script").files(&[".bashrc", ".bash_profile", ".bash_aliases", ".profile", ".zshrc", ".zshenv", ".zprofile", ".zlogin", ".env", ".envrc", "pkgbuild"]).ext(&["sh", "bash", "zsh", "ksh"]).line("#").spaces(2).quotes("\"'`").opens(SHELL),
    language("smithy", "Smithy").ext(&["smithy"]).line("//").quotes("\""),
    compiled("sql", "SQL").ext(&["sql"]).line("--").spaces(2),
    language("sshclientconfig", "SSH Config").files(&["ssh_config"]).line("#").quotes("\""),
    language("strace", "Strace").ext(&["strace"]).quotes(""),
    language("svelte", "Svelte").ext(&["svelte"]).block("<!--", "-->").spaces(2).quotes("\"'`"),
    language("sway", "Sway").ext(&["sw"]).line("//").quotes("\""),
    language("swift", "Swift").ext(&["swift"]).line("//").quotes("\""),
    language("systemverilog", "SystemVerilog").ext(&["sv", "svh"]).line("//").spaces(2).quotes("\"").grammar("verilog", "verilog"),
    language("tcl", "Tcl").ext(&["tcl"]).line("#").quotes("\""),
    compiled("toml", "TOML").files(&["cargo.lock", "poetry.lock", "uv.lock"]).ext(&["toml"]).line("#").spaces(2),
    language("tsv", "TSV").ext(&["tsv"]).tabs().quotes("\"").from(Source::Compiled),
    compiled("typescript", "TypeScript").ext(&["ts", "cts", "mts"]).line("//").spaces(2).quotes("\"'`"),
    compiled("tsx", "TypeScript React").ext(&["tsx"]).line("//").spaces(2).quotes("\"'`"),
    language("typst", "Typst").ext(&["typ"]).line("//").spaces(2).quotes("\"$"),
    language("verilog", "Verilog").ext(&["v", "vh"]).line("//").spaces(2).quotes("\""),
    language("vhdl", "VHDL").ext(&["vhd", "vhdl"]).line("--").spaces(2).quotes("\""),
    language("vue", "Vue").ext(&["vue"]).block("<!--", "-->").spaces(2).quotes("\"'`").inside(&["scss"]),
    language("wat", "WebAssembly Text").ext(&["wat", "wast"]).line(";;").spaces(2).quotes("\""),
    language("wgsl", "WGSL").ext(&["wgsl"]).line("//").quotes(""),
    language("wit", "WIT").ext(&["wit"]).line("//").quotes("").from(Source::Nowhere),
    language("xml", "XML").ext(&["xml", "xsd", "xsl", "xslt", "svg", "plist", "csproj", "ps1xml", "rss"]).block("<!--", "-->").spaces(2),
    compiled("yaml", "YAML").files(&[".clang-format"]).ext(&["yml", "yaml", "neon"]).line("#").spaces(2).opens(COLON),
    language("zig", "Zig").ext(&["zig", "zon"]).line("//"),
];

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use regex::Regex;

    use super::*;

    #[test]
    fn nothing_in_the_table_is_twice() {
        let mut seen = HashMap::new();
        for it in LANGUAGES {
            let lower = [("id", it.id), ("file", "")].into_iter();
            let files = it.files.iter().map(|file| ("file", *file));
            let extensions = it.extensions.iter().map(|it| ("extension", *it));
            let name = [("name", it.name)].into_iter();
            for key in lower.chain(files).chain(extensions).chain(name) {
                if key.0 != "name" {
                    assert_eq!(key.1, key.1.to_lowercase(), "{}", it.name);
                }
                if !key.1.is_empty()
                    && let Some(other) = seen.insert(key, it.name)
                {
                    panic!("{key:?} is both of {other} and of {}", it.name);
                }
            }
        }
    }

    #[test]
    fn the_table_is_in_the_order_of_names() {
        let names: Vec<_> = LANGUAGES.iter().map(|it| it.name).collect();
        let mut sorted = names.clone();
        sorted.sort_by_key(|name| name.to_lowercase());
        assert_eq!(names, sorted);
    }

    /// The kit knows the rules by the name of the grammar, so those of one grammar are the same.
    #[test]
    fn languages_with_one_name_in_the_kit_have_the_same_rules() {
        for (ix, a) in LANGUAGES.iter().enumerate() {
            for b in &LANGUAGES[ix + 1..] {
                if a.kit_name() == b.kit_name() {
                    let rules = |it: &Language| {
                        (it.comment, it.brackets, it.quotes, it.opens)
                    };
                    assert_eq!(rules(a), rules(b), "{} and {}", a.name, b.name);
                }
            }
        }
    }

    #[test]
    fn lines_that_open_a_block_are_known() {
        for (language, opens, does_not) in [
            ("python", "if a:", "a = 1"),
            ("yaml", "  key:", "key: value"),
            ("lua", "if a then", "local a = 1"),
            ("lua", "local function a(b)", "a(b)"),
            ("ruby", "list.each do |it|", "do_it"),
            ("ruby", "  def a", "a if b"),
            ("elixir", "def a(b) do", "a = 1"),
            ("bash", "for a in b; do", "echo done"),
            ("fish", "if test a", "echo if"),
            ("make", "all: build", "A := b"),
            ("make", "build:", "\techo a: b"),
            ("julia", "function a(b)", "a(b)"),
        ] {
            let of = Language::called(language).unwrap();
            let expression = Regex::new(of.opens.unwrap()).unwrap();
            assert!(expression.is_match(opens), "{language}: {opens}");
            assert!(!expression.is_match(does_not), "{language}: {does_not}");
        }
        for it in LANGUAGES.iter().filter_map(|it| it.opens) {
            Regex::new(it).unwrap();
        }
    }
}
