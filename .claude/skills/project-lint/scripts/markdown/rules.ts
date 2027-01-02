import { MAX_WIDTH, type Kind } from "../project/project.ts";
import { has, type RuleEntry } from "../rule.ts";
import { COMMAND, COMMAND_PROSE, DATE, EMOJI, ENFORCED, HASH, HEDGE, INLINE_QUOTE, INTRO_LABEL, LINE_REF_CODE, LINE_REF_PROSE, MONEY, NARRATIVE, SHOUT_LABEL, SHOUT_WORD, STACK, TEMPORAL, TREE, VAGUE, VERSION } from "./words.ts";

const MARKDOWN: Kind[] = ["claude", "readme", "rule", "skill", "agent", "extra", "doc"];
/** Pokyny pro agenta. README a dokumenty čtou i lidé. */
const ORDERS: Kind[] = ["claude", "rule", "skill", "agent", "extra"];

/** Aspoň 3 slova, spojky se nepočítají. */
const THREE_WORDS = /(?:(?:^|\s)(?!(?:a|i|ani|nebo|či|anebo|ale|že|aby|and|or|nor|but)(?:\s|$))\S*[\p{L}\p{N}]\S*(?:\s+(?:a|i|ani|nebo|či|anebo|ale|že|aby|and|or|nor|but|&|\+)(?=\s|$))*){3}/iu;

/** Všechna pravidla pro markdown. */
export const MARKDOWN_RULES: Record<string, RuleEntry> = {
  // Hotová pravidla
  "md-style/max-len": {
    kinds: MARKDOWN, options: () => [{ heading: MAX_WIDTH, paragraph: MAX_WIDTH, table: MAX_WIDTH, html: MAX_WIDTH, code: MAX_WIDTH, list: MAX_WIDTH, blockquote: MAX_WIDTH, ignoreUrls: false }],
    what: "Řádek je delší než limit.",
    fix: "Zkrať větu: odeber vysvětlení, příklad nebo vedlejší informaci. Zalomit řádek bez zkrácení věty není oprava. Dvě pravidla na řádku rozděl. Z buňky tabulky přesuň podrobnosti do textu. Dlouhý příkaz v Taskfile rozděl do `vars`.",
  },
  "links/no-missing-path": {
    kinds: MARKDOWN, options: () => [{ checkAnchor: true }],
    what: "Cíl markdown odkazu neexistuje, nebo v něm není nadpis z části za `#`.",
    fix: "Oprav cestu, počítá se od složky tohoto souboru. Když cíl už není, odkaz smaž.",
  },
  "links/no-missing-fragments": {
    kinds: MARKDOWN,
    what: "Nadpis, na který odkaz v tomto souboru míří, neexistuje.",
    fix: "Oprav část za `#` podle dnešního nadpisu.",
  },
  "links/no-dead-urls": {
    kinds: MARKDOWN, web: true, options: () => [{ ignoreLocalhost: true, checkAnchor: false, timeout: 10_000 }],
    what: "Stránka nevrátila kód 200.",
    fix: "Najdi správnou adresu a ověř, že na ní je to, co popisek slibuje. Když není, odkaz smaž. Když server odmítá jen automatické dotazy nebo nejde síť, napiš to do odpovědi.",
  },
  "markdown/no-multiple-h1": {
    kinds: ["readme"],
    what: "README.md má víc nadpisů `#`.",
    fix: "Nech jen první, s názvem projektu.",
  },
  // Zákazy podle selektoru
  "no-h1": {
    kinds: ["claude", "rule"], select: ["heading[depth=1]"],
    what: "Soubor obsahuje nadpis `#`.",
    fix: "Smaž ho. Soubor začíná rovnou textem o důvodu existence projektu, části jsou `##`.",
  },
  "heading-depth": {
    kinds: ["readme", "rule"], select: ["heading[depth>3]"],
    what: "Nadpis hlubší než `###`.",
    fix: "Zruš ho, nebo ho zvedni na `###`.",
  },
  "heading-words": {
    kinds: ["readme", "rule"], select: has(["heading[depth>1] > text"], THREE_WORDS),
    what: "Nadpis má víc než 2 slova. Spojky se nepočítají.",
    fix: "Zkrať ho, třeba na `## Projektová architektura` nebo `## Důvod a cíl`.",
  },
  "readme-rules": {
    kinds: ["readme"], select: has(["heading[depth>1] > text"], /(?<![\p{L}])(?:pravidl|rules?(?![\p{L}])|guidelines?|conventions?|konvence|zásady|principles)/iu),
    what: "README.md má sekci s pravidly.",
    fix: "Pravidla patří do `.claude/rules/` s `paths`. Pravidlo, které umí ohlídat nástroj, nikam nepřesouvej a navrhni tu kontrolu v odpovědi.",
  },
  "readme-license": {
    kinds: ["readme"], select: has(["heading[depth>1] > text"], /(?<![\p{L}])(?:licen[cs]|attribution|copyright)/iu),
    what: "README.md má sekci o licenci.",
    fix: "Licence a autoři patří do souboru `LICENSE`, případně `NOTICE`.",
  },
  "readme-status": {
    kinds: ["readme"], select: has(["heading[depth>1] > text"], /(?<![\p{L}])(?:stav|status|progress|todo|roadmap|plán|plány|plans?|changelog|histori\p{L}*|history|novinky|aktuáln\p{L}*|what.?s new|release notes)(?![\p{L}])/iu),
    what: "README.md má sekci o stavu nebo historii.",
    fix: "Stav a historie jsou v gitu, sekci smaž.",
  },
  "intro-label": {
    kinds: ["claude"], select: has(["root > paragraph > text"], INTRO_LABEL),
    what: "Úvod oznamuje, že jde o cíl nebo důvod.",
    fix: "Řekni rovnou, co to je a k čemu to slouží. Místo „Cílem je synchronizovat poznámky“ napiš „Synchronizace poznámek mezi zařízeními“.",
  },
  "no-command": {
    kinds: ["claude", "readme"], select: [...has(["inlineCode", "code[lang=null]"], COMMAND), ...has(["text"], COMMAND_PROSE), "code[lang=/^(?:sh|bash|zsh|shell|console|terminal|fish|powershell|ps1|bat|cmd)$/i]"],
    what: "Příkaz nebo sekce s příkazy.",
    fix: "Příkaz patří jen do Taskfile a popis do `desc` nebo `summary` úlohy. Ověř, že tam je, a tady ho smaž. Omezení, kdy se něco nesmí spustit, zapiš slovy bez příkazu.",
  },
  "no-tech": {
    kinds: ["claude"], select: has(["text"], ...STACK),
    what: "Technické informace o projektu.",
    fix: "Technologie, sestavení a nástroje patří do README.md, příkazy do Taskfile. Co tam chybí, doplň, a tady řádek smaž.",
  },
  "no-tree": {
    kinds: ORDERS, select: has(["text", "code"], TREE),
    what: "Strom adresářů.",
    fix: "Strukturu agent přečte z disku. Smaž ho. Nech nejvýš řádek o místě, které je zavádějící.",
  },
  "no-quote": {
    kinds: ORDERS, select: ["blockquote", ...has(["text"], INLINE_QUOTE)],
    what: "Citace.",
    fix: "Smaž ji. Pokud z ní plyne pravidlo, zapiš pravidlo jednou větou.",
  },
  "no-date": {
    kinds: ORDERS, select: has(["text"], ...DATE),
    what: "Datum nebo rok.",
    fix: "Datum označuje stav nebo historii. Řádek smaž, nebo ho přepiš na pravidlo bez data.",
  },
  "no-money": {
    kinds: ORDERS, select: has(["text"], ...MONEY),
    what: "Částka.",
    fix: "Částky se mění a patří do dat. Řádek smaž.",
  },
  "no-narrative": {
    kinds: ORDERS, select: has(["text"], ...NARRATIVE),
    what: "Vyprávění o uživateli nebo o session.",
    fix: "Kdo co řekl nebo udělal, je historie. Přepiš na pravidlo v rozkazovacím způsobu, nebo smaž.",
  },
  "no-temporal": {
    kinds: ORDERS, select: has(["text"], TEMPORAL),
    warn: true,
    what: "Slovo označuje dočasný stav nebo plán.",
    fix: "Stav a plány zastarají. Nech jen to, co platí trvale.",
  },
  "no-hedge": {
    kinds: ORDERS, select: has(["text"], HEDGE),
    warn: true,
    what: "Nejistý údaj.",
    fix: "Ověř ho v kódu a zapiš jistě, nebo řádek smaž.",
  },
  "no-vague": {
    kinds: ORDERS, select: has(["text"], VAGUE),
    warn: true,
    what: "Pokyn nejde ověřit.",
    fix: "Napiš, co přesně má agent udělat nebo spustit, nebo řádek smaž.",
  },
  "enforced-elsewhere": {
    kinds: ORDERS, select: has(["text"], ...ENFORCED),
    warn: true,
    what: "Pravidlo podle textu hlídá nástroj.",
    fix: "Ověř, že kontrola v kódu existuje. Pokud ano, řádek smaž.",
  },
  "no-line-ref": {
    kinds: ORDERS, select: [...has(["text"], LINE_REF_PROSE), ...has(["inlineCode"], LINE_REF_CODE)],
    what: "Odkaz na číslo řádku.",
    fix: "Číslo řádku přestane platit po první úpravě. Odkaž na soubor nebo symbol.",
  },
  "no-commit-hash": {
    kinds: ORDERS, select: has(["text", "inlineCode"], HASH),
    what: "Hash commitu.",
    fix: "Historie je v gitu. Smaž ho.",
  },
  "no-version": {
    kinds: ORDERS, select: has(["text", "inlineCode"], VERSION),
    warn: true,
    what: "Číslo verze.",
    fix: "Verze je v manifestu. Smaž ji, pokud na ní nezávisí pravidlo.",
  },
  "no-emphasis": {
    kinds: ORDERS, select: ["strong", ...has(["text"], SHOUT_LABEL, SHOUT_WORD, EMOJI)],
    what: "Důraz: tučné písmo, velká písmena nebo emoji.",
    fix: "Napiš to obyčejnou větou.",
  },
  "link-label": {
    kinds: MARKDOWN, select: ["link[children.length=0]", ...has(["link > text", "inlineCode"], /^(?:https?:\/\/|www\.)[^\s{}<>*$]+$/iu)],
    what: "Webová adresa není v markdown odkazu, nebo je jeho popisek prázdný či stejný jako adresa.",
    fix: "Napiš do něj, co na stránce je: `[foo dokumentace](https://foo.com/docs)`.",
  },
  "link-http": {
    kinds: MARKDOWN, select: has(["link", "definition"], /^(?:(?!https?:|mailto:|tel:|file:)[a-z][a-z\d+.-]*:|\/\/|http:\/\/(?!(?:localhost|127\.0\.0\.1)(?:[:/?#]|$)))/iu),
    what: "Odkaz nezačíná na `https://`.",
    fix: "Změň ho na `https://`. `http://` smí mít jen `localhost` a `127.0.0.1`.",
  },
  "ref-relative": {
    kinds: MARKDOWN, select: has(["link", "definition", "image"], /^(?:\/(?!\/)|~|file:)/iu),
    what: "Odkaz na soubor není relativní.",
    fix: "Cesta se počítá od složky tohoto souboru.",
  },
  // Vlastní pravidla, kód je v checks.ts
  "claude-shape": {
    kinds: ["claude"],
    what: "CLAUDE.md není 1 odstavec a za ním odrážkový seznam importů.",
    fix: "Nadpis, tabulku, blok kódu, citaci i další text smaž. Obsah přesuň: technologie a struktura do README.md, příkaz do Taskfile, pravidlo do `.claude/rules/<téma>.md` s `paths`, vysvětlení do `docs/`.",
  },
  "claude-import": {
    kinds: ["claude"],
    what: "Odrážka v CLAUDE.md nemá právě 1 import `@cesta`, import se opakuje, míří na složku, je mimo seznam, nebo chybí povinný.",
    fix: "Každá odrážka je krátký popis a 1 import souboru: `- spustitelné úlohy @Taskfile.yml`. Povinné jsou `@README.md` a `@Taskfile.yml`. Složka se nenačte vůbec: smaž ji a mapu dokumentů měj v README.md.",
  },
  "context-budget": {
    kinds: ["claude"],
    what: "Do každé session se načte víc znaků, než je rozpočet.",
    fix: "Zkracuj od největšího souboru: odeber to nejméně důležité. Co nepotřebuje každá session, přesuň do `docs/`, do pravidla s užšími `paths` nebo do vloženého Taskfile. Přesun do dalšího importu ani do pravidla s `**/*` nepomůže, počítají se také.",
  },
  "no-scratch": {
    kinds: ["claude"],
    what: "Zmínka o dočasné, ladicí nebo generované složce.",
    fix: "Smaž ji, agent o té složce vědět nemusí. Jen když by neznalost způsobila škodu, dej varování do `.claude/rules/<složka>.md` s `paths` na tu složku.",
  },
  "import-outside": {
    kinds: MARKDOWN.filter((kind) => kind !== "claude"),
    what: "Import `@cesta` je mimo CLAUDE.md.",
    fix: "Zapiš ho jako markdown odkaz: `[přehled](docs/prehled.md)`. Import patří jen do CLAUDE.md, protože načte celý soubor.",
  },
  "ref-alias": {
    kinds: MARKDOWN,
    what: "`@cesta` není relativní k tomuto souboru, nebo cíl neexistuje.",
    fix: "Oprav cestu, počítá se od složky tohoto souboru. Když to není odkaz na soubor, dej text do zpětných apostrofů.",
  },
  "ref-backtick": {
    kinds: MARKDOWN,
    warn: true,
    what: "Cesta ve zpětných apostrofech v projektu není.",
    fix: "Prověř ji. Cesta se počítá od kořene projektu, ve skillu i od jeho složky. Složka končí lomítkem (`src/`), všechno ostatní je soubor. Když to cesta v projektu není, nech ji.",
  },
  "ref-task": {
    kinds: MARKDOWN,
    what: "Úloha v žádném Taskfile projektu není.",
    fix: "Najdi její dnešní název v Taskfile a oprav ho. Když už úloha není, oprav i tvrzení kolem.",
  },
  "ref-ignored": {
    kinds: MARKDOWN,
    what: "Odkaz míří na soubor, který git ignoruje. Na jiném počítači nebude.",
    fix: "Odkaz smaž, nebo odkaž na soubor, ze kterého vzniká.",
  },
  "rule-paths": {
    kinds: ["rule"],
    what: "`paths` ve frontmatteru chybí, nebo jeho vzor nic nenajde.",
    fix: "Doplň vzor na složku nebo soubory, kterých se pravidlo týká, a každou variantu ve složených závorkách oprav podle skutečných souborů. Pravidlo pro jakoukoliv práci má `paths: \"**/*\"` a počítá se do rozpočtu session. Když ta část projektu už není, smaž celé pravidlo.",
  },
  "markdown-length": {
    kinds: MARKDOWN,
    what: "Soubor má víc řádků, než je limit.",
    fix: "Odeber to nejméně důležité: co agent najde v kódu, co ohlídá nástroj a co je i jinde. Zbytek přesuň: jak věc funguje a proč do `docs/`, pravidlo pro část kódu do `.claude/rules/` s `paths`. Dlouhé pravidlo nebo dokument rozděl podle tématu, podklady ze SKILL.md dej do souboru vedle něj.",
  },
  "claude-nested": {
    kinds: ["claude"],
    warn: true,
    what: "V projektu je další CLAUDE.md.",
    fix: "Pravidla pro část kódu přesuň do `.claude/rules/<téma>.md` s `paths` a soubor smaž.",
  },
  "doc-orphan": {
    kinds: ["doc"],
    what: "Na dokument nevede z README.md žádná cesta přes markdown odkazy.",
    fix: "Doplň odkaz do mapy `docs/` v README.md, nebo do dokumentu, který v ní už je. Když ho nikdo nepotřebuje, smaž ho.",
  },
  "readme-title": {
    kinds: ["readme"],
    what: "README.md nemá nadpis `#` s názvem projektu z Cargo.toml.",
    fix: "Název je `workspace.metadata.name`, bez něj `package.name`. Oprav podle něj nadpis. Když v Cargo.toml chybí, zeptej se na něj uživatele.",
  },
};
