import { testRule, type Case, type Files } from "../testing.ts";

const FILES: Files = {
  "Cargo.toml": '[workspace]\nmembers = []\n\n[workspace.metadata]\nname = "Shop"\n',
  "README.md": "# Shop\n",
  "Taskfile.yml": "version: '3'\n\nincludes:\n  test: ./taskfiles/test.yml\n\ntasks:\n  run: x\n",
  "taskfiles/test.yml": "version: '3'\n\ntasks:\n  unit: x\n",
  "docs/overview.md": "",
  "docs/my file.md": "",
  "src/api/users.ts": "",
  "package.json": "",
  ".env": "",
  ".claude/rules/y.md": "",
  Dockerfile: "",
};
const LIST = "- technologie @README.md\n- úlohy @Taskfile.yml\n";
const CLEAN = `Objednávky se ztrácely v e-mailech.\n\n${LIST}`;

const ok = (...codes: string[]): Record<string, Case> => Object.fromEntries(codes.map((code) => [`v pořádku: ${code}`, { code }]));
const bad = (...codes: string[]): Record<string, Case> => Object.fromEntries(codes.map((code) => [`nález: ${code}`, { code, errors: 1 }]));
const on = (file: string) => (name: string, cases: Record<string, Case>): void => testRule(name, file, FILES, cases);
const claude = on("CLAUDE.md");
const readme = on("README.md");
const doc = on("docs/overview.md");
const rule = on(".claude/rules/x.md");

claude("claude-shape", {
  čistý: { code: CLEAN },
  "odstavec na 2 řádcích a komentář": { code: `<!-- x -->\n\nDůvod\na pokračování.\n\n${LIST}` },
  nadpis: { code: `Důvod.\n\n## Reference\n\n${LIST}`, errors: 2 },
  "2 odstavce": { code: `Důvod.\n\nDruhý.\n\n${LIST}`, errors: ["za odstavcem není odrážkový seznam, je tu další text", "další seznam navíc"] },
  "text za seznamem": { code: `${CLEAN}\nDalší text.\n`, errors: ["další text navíc"] },
  "žádný odstavec": { code: LIST, errors: ["nezačíná odstavcem o důvodu existence projektu"] },
  tabulka: { code: `${CLEAN}\n| a |\n| --- |\n`, errors: ["tabulka navíc"] },
  "blok kódu": { code: `${CLEAN}\n\`\`\`ts\nx\n\`\`\`\n`, errors: ["blok kódu navíc"] },
  "číslovaný seznam": { code: "Důvod.\n\n1. a @README.md\n", errors: 1 },
  "400 znaků": { code: `${"x".repeat(400)}\n\n${LIST}` },
  "401 znaků": { code: `${"x".repeat(401)}\n\n${LIST}`, errors: ["odstavec má 401 znaků, limit 400"] },
});
claude("claude-import", {
  čistý: { code: CLEAN },
  "import na dalším řádku odrážky": { code: "Důvod.\n\n- technologie\n  @README.md\n- úlohy @Taskfile.yml\n" },
  "další import": { code: `${CLEAN}- přehled @docs/overview.md\n` },
  "odrážka bez importu": { code: `${CLEAN}- Piš testy.\n`, errors: ["importů v odrážce: 0"] },
  "2 importy": { code: `${CLEAN}- obojí @docs/overview.md @src/api/users.ts\n`, errors: ["importů v odrážce: 2"] },
  "opakovaný import": { code: `${CLEAN}- znovu @./README.md\n`, errors: ["@./README.md se opakuje"] },
  složka: { code: `${CLEAN}- dokumenty @docs/\n`, errors: ["@docs/ je složka, nenačte se"] },
  "mimo seznam": { code: `Viz @docs/overview.md.\n\n${LIST}`, errors: ["@docs/overview.md je mimo seznam"] },
  "chybí povinný": { code: "Důvod.\n\n- technologie @README.md\n", errors: ["v seznamu chybí @Taskfile.yml"] },
  "v apostrofech to není import": { code: "Důvod.\n\n- technologie @README.md\n- úlohy `@Taskfile.yml`\n", errors: 2 },
});
claude("no-scratch", { ...ok("- `docs/` je zdroj.", "- `/etc` čti."), ...bad("- `var/` je cache.", "- `_to_delete/` neupravuj.") });
claude("intro-label", {
  ...ok(`Synchronizace poznámek mezi zařízeními.\n\n${LIST}`, "Důvod.\n\n- Cílem je x\n"),
  ...bad("Cílem je vidět změny najednou.", "Účel: vidět změny.", "Tento projekt synchronizuje poznámky.", "This file provides guidance to Claude Code."),
});
claude("no-command", {
  ...ok("- Příkaz `/doctor` navrhne škrty.", "- Hook má matcher `Edit|Write`.", "```tsx\nexport default App\n```"),
  ...bad("- Spusť `task perf`.", "- Testy: `CI=1 bun test src`.", "- Před předáním spusť task check.", "```sh\n./run.sh\n```", "```\nnpm install\n```", "- Nástroj `./tools/a.sh`"),
});
claude("no-tech", { ...ok("- V Rustu nepoužívej `unwrap`.", "- Typy z TypeScriptu do Rustu přepisuj ručně."), ...bad("- Projekt je napsaný v Rustu.", "- TypeScript na Bunu.") });
claude("no-h1", { ...ok("## a"), ...bad("# a") });
claude("no-date", {
  ...ok("- Platí kapitoly D.1.1.2.3.01 až 04.", "- Crate používá edition 2021.", "- Soubor nad 2000 znaků rozděl.", "- Nastavení `a.b` má výchozí hodnotu 10."),
  ...bad("- Starý formát skončil (30. 12. 2026).", "- Projekt z 12/2025 neplatí.", "- Podpora skončí v roce 2028.", "- Hotovo v březnu."),
  výjimka: { code: "<!-- eslint-disable-next-line rule-to-test/no-date -->\n- Projekt z 12/2025 neplatí." },
});
claude("no-money", bad("- Běh stojí 120 Kč."));
claude("no-quote", bad("> Není to hračka.", "- Cíl: „Tohle musí být naprosto přesná aplikace.“"));
claude("no-narrative", bad("- Uživatel nechal odebrat tlačítko.", "- The user asked for tabs."));
claude("no-temporal", { ...ok("- Skutečná data načítej jen na zadání."), ...bad("- Zatím se používá starý parser.") });
claude("no-hedge", bad("- Limit je nejspíš 100 řádků."));
claude("no-vague", bad("- Vzhled drž střídmý."));
claude("no-version", { ...ok("- Vzorky jsou v poměru 1:100."), ...bad("- Používá se Bun 1.2.3.") });
claude("no-commit-hash", bad("- Oprava je v `edb4511b`."));
claude("no-line-ref", bad("- Chyba je v `src/api/users.ts:913`.", "- Host ho zahodí kolem řádku 913."));
claude("no-tree", bad("├── src", "```\n├── src\n```"));
claude("no-emphasis", { ...ok("- Nikdy `**x**` nemaž."), ...bad("- **Přesnost.**", "- NIKDY nemaž.", "- POZOR: piš testy", "- Hotovo 🚀") });
claude("enforced-elsewhere", bad("- Logika má unit testy, lint to hlídá."));

readme("readme-title", {
  ...ok("# Shop", "# Můj Shop"),
  jiný: { code: "# Jiný\n", errors: ["má obsahovat „Shop“"] },
  žádný: { code: "Text\n", errors: ["chybí nadpis `# Shop`"] },
  "bez názvu v Cargo.toml": { code: "# Shop\n", files: { "Cargo.toml": "[workspace]\n" }, errors: 1 },
  "název balíčku": { code: "# shop-server\n", files: { "Cargo.toml": '[package]\nname = "shop-server"\n' } },
});
readme("readme-rules", { ...ok("## Struktura", "## Start"), ...bad("## Pravidla", "## Coding rules", "### Konvence") });
readme("readme-license", { ...ok("## Structure"), ...bad("## License and attribution", "## Licence") });
readme("readme-status", { ...ok("## Správa stavu"), ...bad("## Stav projektu", "## Changelog", "## Roadmap") });
readme("heading-depth", { ...ok("### a"), ...bad("#### a") });
readme("heading-words", { ...ok("### Důvod a cíl", "## Projektová architektura", "# Jméno o třech slovech"), ...bad("### První spuštění v telefonu") });

rule("rule-paths", {
  ...ok("---\npaths: src/{api,api/users.ts}\n---\n- a", '---\npaths:\n  - "src/**/*.ts"\n---\n- a', '---\npaths: "**/*"\n---\n- a'),
  "bez paths": { code: "- a\n", errors: ["chybí `paths`"] },
  "mrtvá varianta": { code: "---\npaths: src/{api,gone}/**\n---\n- a\n", errors: ["src/gone/** nic nenajde"] },
});
rule("markdown-length", {
  "5 řádků bez frontmatteru": { code: `---\npaths: src/**\n---\n\n${"- a\n".repeat(5)}` },
  "6 řádků": { code: `---\npaths: src/**\n---\n\n${"- a\n".repeat(6)}`, errors: ["6 řádků, limit 5"] },
});
claude("markdown-length", { "20 řádků": { code: "- a\n".repeat(20) }, "21 řádků": { code: "- a\n".repeat(21), errors: 1 } });
doc("markdown-length", { "200 řádků": { code: "x\n".repeat(200) }, "201 řádků": { code: "x\n".repeat(201), errors: 1 } });

readme("import-outside", { ...ok("Viz @nic.json a @src/", "a@b.cz"), ...bad("Viz @./src/api/users.ts") });
readme("ref-alias", { ...ok("Viz @package.json, @src/ a a@b.cz"), ...bad("Viz @nic.json", "Viz @/repo/package.json", "Viz @~/x.md", "Viz @target/x.md") });
readme("ref-ignored", { ...ok("[a](package.json) [b](gone.md) [c](https://a.cz/target/x)"), ...bad("[výstup](target/x.html)", "![výstup](target/x.png)") });
readme("ref-relative", { ...ok("[a](package.json) [b](#cast) [c](https://a.cz/x)"), ...bad("[x](/repo/package.json)", "[x](file:///repo/package.json)", "[x](~/a.md)") });
readme("link-http", {
  ...ok("[foo](https://foo.com) [a](http://localhost:3000) [b](http://127.0.0.1:48/x) [c](mailto:a@b.cz) [d](docs/x.md)"),
  ...bad("[foo](http://foo.com)", "[foo](http://localhost.evil.com)", "[foo](//foo.com)", "[foo](ftp://foo.com)", "[foo]: http://foo.com"),
});
readme("link-label", {
  ...ok("[foo dokumentace](https://foo.com/docs)", "[![CI](https://foo.com/a.svg)](https://foo.com/ci)", "[`fetch`](https://foo.com/fetch)", "Vzor `https://{host}/api`.", "```ts\n// https://foo.com\n```", "[foo]: https://foo.com/docs"),
  ...bad("Viz https://foo.com/docs.", "Viz <https://foo.com/docs>.", "Viz `https://foo.com/docs`.", "| a |\n| --- |\n| https://foo.com |", "[https://foo.com/docs](https://foo.com/docs)", "[`https://foo.com/docs/`](https://foo.com/docs)", "[](https://foo.com/docs)"),
});
readme("ref-backtick", {
  ...ok(
    ...["package.json", "src/", "src/api/users.ts", ".env", ".claude/", "Dockerfile", "**/*.png", "{a,b}/x.ts", "origin/main", "text/html", ".vue", "Vue.js", "displayName", "/doctor", "/etc/hosts", "src", "~/.app/x.json", "target/x.json"].map((text) => `Text \`${text}\`.`),
    ...["TZ=Europe/Prague", "node:fs", "{{.VAR}}", "path/to/x.ts", "@types/bun", "1.2"].map((text) => `Text \`${text}\`.`),
  ),
  ...bad(...["nic.json", "src/b.ts", ".env/", ".env.local", ".claude", "gone/", "/Users/nekdo/x.md", "~/x.md", "src/gone/", "../../package.json"].map((text) => `Text \`${text}\`.`)),
});
doc("ref-backtick", { ...ok("`src/api/users.ts`, `users.ts` a `docs`", "`runs/`, `index.toml` a `clippy`"), ...bad("`src/gone/`", "`gone.rs`", "`~/code/x`") });
doc("ref-task", {
  ...ok("`test:unit`, `task run`, `task test:unit -- -v` a `test:*`", "`node:fs` a `origin:main`", "Jiný repozitář: `task setup`", "```sh\n$ task test:unit\n```"),
  ...bad("`test:gone`", "`task pr:push`", "```sh\ntask test:gone\n```"),
});
rule("ref-task", bad("Viz `task setup`."));
doc("doc-orphan", {
  nedosažitelný: { code: "", errors: 1 },
  "přes jiný dokument": { code: "", files: { "README.md": "[a](docs/a.md)", "docs/a.md": "[b](overview.md#cast)" } },
});
claude("context-budget", { "8 000 znaků": { code: "x".repeat(8000) }, "8 001 znaků": { code: "x".repeat(8001), errors: 1 } });
claude("claude-nested", {
  "testovací data": { code: "a", files: { "crates/x/data/CLAUDE.md": "" } },
  "další CLAUDE.md": { code: "a", files: { "crates/x/CLAUDE.md": "" }, errors: ["crates/x/CLAUDE.md"] },
});
const reference = on(".claude/skills/x/SKILL.md");
reference("ref-backtick", {
  "cesta od složky skillu": { code: "`scripts/a.ts` a `SKILL.md`", files: { ".claude/skills/x/scripts/a.ts": "" } },
  "mrtvá cesta": { code: "`scripts/gone.ts`", errors: 1 },
});
