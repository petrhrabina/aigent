# Aigent

- Editor kódu s terminálem v Rustu, fork [lapce/lapce](https://github.com/lapce/lapce) (Apache 2.0).
- Okno se přepisuje z Floemu na gpui-kit podle [docs/plan.md](docs/plan.md). Okno běží nad skutečnými workspaces, umí upravit a uložit jejich soubory, hledat v nich, stav gitu, terminály, stránky, workflows a rozhovor s Claudem. Starý kód i jeho dokumentace jsou v tagu `floem-final`: `git show floem-final:crates/…`.
- Kód je v `crates/`, dělí se podle částí aplikace: pravidla a cíl [docs/architecture.md](docs/architecture.md), dnešní mapa [docs/crates.md](docs/crates.md).
- `claude_agent/` je malý program v TypeScriptu nad Claude Agent SDK, uvnitř ho nese crate `crates/claude_agent`: [claude_agent/README.md](claude_agent/README.md). Kdo ho změní, zvýší verzi v `claude_agent/package.json`, hlídá to hook. Bez sestaveného programu nebo se starším se workspace nepřeloží: úlohy Tasku si ho vyrobí samy, před samotným `cargo` pusť `task claude_agent:build`. Placené `claude_agent:e2e`, `claude_agent:chat` a `claude_agent:workflow` pouští jen uživatel.
- Terminál řídí knihovna Ghostty (`libghostty-vt`, crate `terminal`), kreslí ho `terminal_view`. Z aplikace Ghostty se jen čte integrace se zsh, její kód je pod GPL a nekopíruje se. Knihovnu stáhne `task ghostty:library` do `lib/`, bez ní se workspace nepřeloží: úlohy Tasku si ji i `claude_agent` připraví samy (`prepare`).
- Výchozí nastavení a klávesy jsou v `defaults/`, uživatelovy v `~/.aigent/settings.toml` a `keymap.toml`, motivy v `~/.aigent/themes`: [docs/settings.md](docs/settings.md).
- Příkazy vypíše `task`, aplikaci spustí `task run`. `Taskfile.yml` má jen úlohy aplikace a sdílené proměnné, ostatní úlohy jsou podle tématu v `taskfiles/`.
- Uživatel vidí jméno Aigent. V kódu zůstává Lapce: typy `Lapce…`, proměnné `LAPCE_*` (nová je `AIGENT_HOME`, složka místo `~/.aigent`), složka `.lapce` v projektu a rozhraní pluginů.
- Aigent je aplikace jen pro macOS. Větev podle systému smí být jen tam, kde bez ní nejde překlad nebo test. Hlídá to `task checks:lint:structure`.
- Kód a komentáře piš anglicky.
- Chybu nejdřív potvrď testem, který kvůli ní padá, a teprve pak oprav kód. V commitu napiš, který test to je.
- Chyby nezamlčuj: žádné `.ok()`, `let _ =` ani `unwrap_or_default()` nad `Result` bez záznamu. `let _ =` a `unwrap` mimo testy hlídá clippy, pravidla jsou v `[workspace.lints]` v kořenovém `Cargo.toml`. Výjimka je `#[expect(…, reason = "…")]` u kódu, ne `#[allow]`.
- Log každého běhu a deník problémů jsou v `~/.aigent/logs`. `task errors` vypíše problémy posledního běhu, `task errors -- 3` celý třetí od konce: co uživatel dělal, co předcházelo, stav a řetěz příčin. Když v souboru běhu chybí poslední řádek „the run ended“, aplikace spadla.
- Každé tlačítko má tooltip, který řekne, co udělá. Hlídá to `task checks:lint:structure`.
- `pub` má v knihovně jen to, co čte jiný crate, jinak `pub(crate)`. Moduly netvoří kruhy. Hlídá to `task checks:lint:structure`, starší nálezy v `xtask/baseline.txt` se smí jen ubírat.
- Před commitem hook pustí jen rychlé kontroly bez překladu (`task checks:commit`: formát, pravidla stavby). Clippy a testy pouští CI na GitHubu nad každým PR. `task checks:full`, tedy všechny kontroly zdarma i dlouhé náhodné testy, se pouští jen po velkém celku práce. `task checks:build` před vydáním pouští uživatel, agent jen na jeho výslovný pokyn. Druhy testů a kam který patří: [docs/testing.md](docs/testing.md).
- Změna crate nesmí znovu překládat víc crates než dřív: počty jsou v `xtask/rebuilds.txt` a smí jen klesat. Hlídá to `task checks:lint:structure`, řádek nového crate přidá `task checks:lint:structure:fix`.
- Než rozdělíš crate, podívej se na `task crates:analyze` (co ušetří překlad) a `task crates:exports` (co patří jinam).

## Okno

| Pojem | Co to je |
|---|---|
| Workspace | codebase s hlavní složkou, má stránky, workflows, projekty a vlastní threads |
| Project | dlouhodobý kontext práce, nezaniká |
| Worktree | místo práce na projektu s vlastní složkou a větví, vzniká a zaniká, má jeden hlavní thread |
| Thread | rozhovor s Claudem. Řadí se podle složky (`cwd`), odkaz na projekt platí, jen když složka není žádný worktree |
| Agent | agent uvnitř workflow, řídí ho program |
| Draft workflow | `workflow::Draft`: workflow otevřené v editoru, žije jako jeho záložka (`TabKind::Workflow`) |
| `View` | co ukazuje záložka stránky: přehled, projekt, stránka dokumentace (`Page`), workflow, problémy, nastavení |

- **Tok dat:** views (`sidebar`, `thread_view`, …) čtou entity částí a `WindowState` a volají jejich metody. O sobě navzájem nevědí, skládá je `workbench`. Jen přehledy (`sidebar`, `overview`, `project_view`) si od view části berou řádek nebo ikonu.
- **Část aplikace** (`terminal`, `git`, `search`, `taskfile`, `explorer`, `settings`, `workspace`, `project`, `worktree`, `page`, `workflow`, `thread`, `lsp` a `document`) má v jednom crate typy, trait pro přístup ven, skutečnou i falešnou implementaci, entitu se stavem a vlastní `Error`. Okno ji dostane ve `window::Parts` (skutečné složí `LocalParts`, vymyšlené `FakeWorld`), co není nabízené, je `None`. Její chybu ukáže jako `Notice` `WindowState`. Volání zapisuje `diagnostics::Call`, akci uživatele `diagnostics::note`.
- **Program** spouští jen `process::Environment::command`, který mu dá prostředí login shellu. `Command::new` a změnu prostředí odmítne clippy. Stejně tak `std::fs`: soubory čte a zapisuje crate `fs`, jména funkcí má stejná.
- **Nová akce:** metoda v `window/src` u své části, začíná `note`, aby byla v deníku.
- **Nový příkaz:** akce a řádek v `commands()` ve `workbench/src/actions.rs`, obsluha ve `Workbench::with_actions`, klávesa v `defaults/keymap.toml` (v kódu se neváže žádná). Kdy nemá co dělat, říká `actions::is_offered`: pak není v paletě a klávesa nic neudělá.
- **Střed** má jeden pruh záložek, první je vždy stránka a zavřít nejde. Thread není stránka: je v panelu vpravo a jeho záložka ve status baru.
- **Otevřený soubor** je `Document` (crate `document`) a žije tak dlouho jako jeho záložka. Sám ví, co je neuložené a co je jinak na disku. Drží je entita `document::Documents`, která je i ukládá a provádí úpravy více souborů od jazykového serveru. Views čtou `DocumentState` z `WindowState::file_of`, tlačítka volají akce v `window/src/documents.rs`.
- **Co zavírá soubory** (záložka, přepnutí nebo odebrání workspace, worktree, okno), jde přes `WindowState::leave`. Ten se napřed zeptá na neuložené, a když tím skončí Claude (okno, odebrání workspace), i na threads, kde pracuje, a na běžící workflows. Jinou cestou se záložka souboru ani okno zavřít nesmí.
- **Thread** je rozhovor Claude Code a má jeho id. Seznam a historie se čtou ze souborů bez spuštění Clauda, session se otevře s panelem a po 5 minutách bez práce se zavře, když na ni nikdo nekouká. Drží je entita `thread::Threads`, změny jí chodí jako `thread::News` a na nic se nedotazuje. Panel volá přímo ji, `WindowState` rozhoduje, který thread je otevřený. Co ztratí práci, když Claude skončí, říká `Threads::busy`. Text zprávy ani jméno threadu nepatří do logu.
- **Běh workflow** začíná v okně jen přes `WindowState::ask_to_start`, dialog řekne nejvyšší cenu. Vstup ani výstup kroku nepatří do logu.
- **Kořen** (`root`) je worktree nebo hlavní složka, nad kterou pracují nástroje, a následuje otevřený thread. Záložka souboru si drží vlastní `cwd`.
- **Nový jazyk** je řádek v `language/src/table.rs`, jiná tabulka není. Gramatiky, které nejsou přeložené v kitu, stáhne `grammars` s prvním souborem, který je potřebuje.
- **Nový příkaz editoru** patří do `workbench/src/editor.rs`: jméno v paletě a kdy má co dělat.
- **Nové nastavení** je pole v `settings/src/model.rs`, řádek v `SETTINGS` (`table.rs`), výchozí hodnota v `defaults/settings.toml` a řádek ve schématu `extra/schemas/settings.json`. Okno nastavení se z tabulky kreslí samo. Views čtou `WindowState::settings`, mění je jen `Preferences::set`.
- **Písmo a barvy** dává `ui::wear` podle nastavení. Barvu ber z `cx.theme()`, ikonu souboru z `ui::file_icon`.
- **Kit:** GPUI jen přes `gpui_kit`, žádný jiný crate nad GPUI. Jména se importují výslovně, `use …::*` smí být jen `super::*` v testech a `prelude::*`. Dokumentace kitu není přesná, platí zdrojáky v `~/.cargo/registry/src/*/gpui-component-1.2.0`. Z kódu Zedu nic nekopíruj, je pod GPL.
- **Co má přežít restart** (místo okna, panely, poslední workspace), patří do `Layout` (`window/src/layout.rs`), uloží se samo.
- **V klidu se okno nekreslí.** Hlídá to `expect_rest` v testech okna.
- Jak psát test okna: [docs/testing.md](docs/testing.md#okno). Jak okno vypadá, ukáže `task preview`.

## Pracovní postup

### Vždy

- Práce jde do `main` přes PR z vlastní větve. Po každém dílčím celku commit a push. Repozitář je veřejný: nic soukromého do něj nepatří, ani do popisu PR.
- **Na GitHubu píše Claude pod svým jménem, nikdy pod uživatelovým.** Commit, PR i komentář proto dělej přes `sh .githooks/scripts/as-claude.sh git commit …` a `sh .githooks/scripts/as-claude.sh gh pr create …`: autorem je pak `aigent-claude[bot]`. Komentář piš, jen když o něj uživatel řekne, ostatní patří do odpovědi. `git push` a čtení přes `gh` zůstávají bez něj.
- **Popis PR je celý plán** (`--body-file <soubor plánu>`) ve tvaru, který chce hook na `ExitPlanMode`: `# Název`, úkoly `## 1. Název`, pod každým `Cíl: …` a seznam kritérií. Bez něj CI nic dalšího nespustí. Když se záměr změní, uprav i popis: Claude v CI podle něj pozná, co je správně.
- **Dál běží PR samo:** CI ho otestuje na Linuxu, spadlé CI opraví Claude commitem do větve a zelené PR se sloučí (squash). Rozdělanou práci proto otevírej jako draft: ten se neopravuje ani neslučuje. Jak to funguje: [docs/testing.md](docs/testing.md#pull-request).
- Než v takové větvi pokračuješ, udělej `git pull`, může v ní být oprava od Clauda. Když opravu zamítl, je v komentáři PR otázka: rozhodne ji uživatel a oprava se udělá lokálně.
- Po naklonování spusť `task repo:setup`. Zapne git hooky z `.githooks` a pravidla slučování.
- Větev stačí vytvořit. Hook `post-checkout` ji posadí na nejnovější `main` a smaže sloučené větve a jejich worktree.
- Lokálně pouštěj jen clippy nad crates, které měníš, a vybrané testy podle jména. Celé sady testů patří CI.
- Když je PR v konfliktu s `main`, CI se nespustí a nic ho neopraví: přimerguj do větve `origin/main` lokálně.
- Hooky nikdy nepřeskakuj přes `--no-verify`.
- Nový worktree dostane od hooku klon `target/checks` (kontroly a testy) a `target/fastdev` (spuštění aplikace) z hlavní složky, takže překládá jen náš kód. Úlohy Tasku překládají přes `sccache`, když je nainstalovaný (`brew install sccache`).
- Push do vlastní větve a otevření PR patří k práci, do cizích větví jen na pokyn uživatele. Do `main` se nepushuje.

### Implementace z plan mode

- Kód píše jeden agent na pozadí přímo v hlavní složce ve větvi toho plánu, bez worktree. Zadání dostává po dílčích částech, týž agent pokračuje další.
- Agent necommituje. Pouští jen clippy nad crates, které mění, a testy, které napsal nebo změnil. Celé sady nepouští.
- Zadání obsahuje jen to, co agent potřebuje: místo „přečti celý plán“ jmenuje konkrétní části a soubory. Agent nedostává historii rozhovoru.
- Hlavní session projde diff, vrátí případné chyby, pak commitne a pushne. Náhledy okna a měření rychlosti ověřuje sama.
- Překlad běží vždy jen jeden: kdo pouští něco ručně, použije `sh .githooks/scripts/one-build.sh <příkaz>`.
- `target/` se zmenšuje samo před commitem, když přeroste 25 GB, nebo když dochází místo na disku, ručně `task repo:sweep`.
- `task checks:full` běží dvakrát za celý plán: v polovině a na konci.

### Implementace mimo plan mode

- Pracuje hlavní session sama v hlavní složce, bez worktree.
- Když na změně pracuje uživatel s agentem spolu, zkouší si ji uživatel přes `task run`. PR do té doby zůstane draft, označí se za připravené, až když řekne, že je to podle jeho představ.
