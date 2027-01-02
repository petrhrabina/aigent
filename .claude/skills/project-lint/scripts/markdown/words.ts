/** Podle čeho se pozná obsah, který do harnessu nepatří. Texty jsou česky i anglicky. */

const B = "(?<![\\p{L}\\p{N}_])";
const E = "(?![\\p{L}\\p{N}_])";
const words = (list: string[], flags = "iu"): RegExp => new RegExp(`${B}(?:${list.join("|")})${E}`, flags);

export const DATE: RegExp[] = [
  /(?<![\d.])(?:3[01]|[12]?\d)\.\s?(?:1[0-2]|0?[1-9])\.(?:\s?(?:19|20)\d{2})?(?!\d)/u,
  /(?<![\d/])(?:1[0-2]|0?[1-9])\/(?:19|20)\d{2}(?!\d)/u,
  /(?<!\d)(?:19|20)\d{2}-(?:0[1-9]|1[0-2])(?:-\d{2})?(?!\d)/u,
  /(?<![\d.,/-]|edition |edice )20(?:1[5-9]|[23]\d)(?![\d/-]|[.,]\d|\s?(?:px|mm|ms|kB|MB))/u,
  words([
    "led(?:en|na|nu)",
    "únor[au]?",
    "břez(?:en|na|nu)",
    "dub(?:en|na|nu)",
    "květ(?:en|na|nu)",
    "červ(?:en|na|nu)",
    "červen(?:ec|ce|ci)",
    "srp(?:en|na|nu)",
    "říj(?:en|na|nu)",
    "listopadu?",
    "prosin(?:ec|ce|ci)",
  ]),
  /(?<![\p{L}\p{N}_])(?:January|February|March|April|May|June|July|August|September|October|November|December)\s+\d/u,
];

export const MONEY: RegExp[] = [
  /(?<![\p{L}\d])\d[\d\u00a0 .,]*\s?(?:Kč|CZK|EUR|USD|€|korun)(?![\p{L}])/u,
  /[$€£]\s?\d/u,
];

export const NARRATIVE: RegExp[] = [
  /(?<![\p{L}])uživatel\p{L}*(?:\s+\p{L}+){0,3}?\s+(?:řekl|říká|chce|chtěl|zvolil|nechal|rozhodl|zvažuje|potvrdil|nepotvrdil|požádal|odebral|odebíral|změří|měří|doplní|zpřesní|projde|projít|schválil|napsal|zmínil)(?![\p{L}])/iu,
  words(["jeho slovy", "podle uživatele", "na přání uživatele", "domluvili jsme", "dohodli jsme"]),
  words([
    "(?:the )?user (?:said|says|wants|wanted|asked|prefers|decided|chose|confirmed|requested|mentioned)",
    "we agreed",
    "as discussed",
    "per (?:the |our )?discussion",
  ]),
];

export const TEMPORAL = words([
  "zatím",
  "prozatím",
  "dočasn\\p{L}*",
  "aktuáln\\p{L}*",
  "momentáln\\p{L}*",
  "nyní",
  "teď",
  "dnes",
  "dnešní\\p{L}*",
  "dřív",
  "dříve",
  "původně",
  "nově",
  "nedávno",
  "později",
  "časem",
  "brzy",
  "už ne\\p{L}*",
  "do té doby",
  "od té doby",
  "rozhodnuto",
  "hotovo",
  "dokončen\\p{L}*",
  "rozpracovan\\p{L}*",
  "v plánu",
  "plánuj\\p{L}*",
  "chystá\\p{L}*",
  "čeká na",
  "stav k",
  "TODO",
  "FIXME",
  "WIP",
  "TBD",
  "currently",
  "right now",
  "for now",
  "temporar(?:y|ily)",
  "recently",
  "previously",
  "formerly",
  "used to",
  "no longer",
  "soon",
  "later on",
  "eventually",
  "planned",
  "in progress",
  "as of",
  "at the moment",
  "not yet",
  "upcoming",
]);

export const HEDGE = words([
  "nejspíš",
  "zřejmě",
  "asi",
  "možná",
  "pravděpodobně",
  "snad",
  "přibližně",
  "zhruba",
  "není jisté",
  "neznáme",
  "nevíme",
  "ověř ve zdroji",
  "probably",
  "maybe",
  "perhaps",
  "roughly",
  "approximately",
  "presumably",
  "not sure",
  "unclear",
  "seems to",
  "appears to",
]);

export const VAGUE = words([
  "čistý kód",
  "kvalitn\\p{L}*",
  "best practices",
  "osvědčen\\p{L}* postup\\p{L}*",
  "podle potřeby",
  "pokud možno",
  "rozumně",
  "vhodně",
  "pořádně",
  "střídm\\p{L}*",
  "svižn\\p{L}*",
  "properly",
  "clean code",
  "as needed",
  "as appropriate",
  "when possible",
  "good practices",
  "high quality",
]);

export const ENFORCED: RegExp[] = [
  /(?<![\p{L}])(?:lint\p{L}*|test\p{L}*|hook\p{L}*|kontrol\p{L}*|ci|clippy|eslint)\s+(?:to\s+|ho\s+|je\s+)?(?:hlídá|kontroluje|vynutí|vynucuje|shodí|selže)(?![\p{L}])/iu,
  /(?<![\p{L}])(?:hlídá|kontroluje|vynucuje|shodí)\s+(?:to\s+|ho\s+|je\s+)?(?:lint\p{L}*|test\p{L}*|hook\p{L}*|ci|clippy|eslint)(?![\p{L}])/iu,
  /\benforced by\b/iu,
  /\b(?:lint|ci|hook|test)s? (?:will )?(?:fails?|catch(?:es)?|enforces?)\b/iu,
];

export const INLINE_QUOTE = /[„"][^„“”"]{20,}[.!?][“”"]/u;
export const VERSION = /(?<![\w.])v?\d+\.\d+\.\d+(?!\w|\.\d)/u;
export const HASH = /(?<![\w-])(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}(?![\w-])/u;
export const LINE_REF_CODE = /\.[A-Za-z]{1,6}:\d+/u;
export const LINE_REF_PROSE = /(?<![\p{L}])(?:řádek|řádku|řádcích|lines?)\s+\d+/iu;
export const TREE = /[├└]──|^\s*│/u;
export const COMMAND =
  /^(?:\$\s+)?(?:[A-Z_][A-Z0-9_]*=\S*\s+)*(?:sudo\s+)?(?:(?:task|cargo|rustup|rustc|bun|bunx|node|npm|npx|tsc|git|gh|docker|brew|curl|xcrun|xcodebuild|cd|mkdir|chmod|cp|mv|rm|export|source|bash|sh|zsh)\s+\S|\.{1,2}\/\S+\.sh(?:\s|$))/u;
export const COMMAND_PROSE =
  /(?<![\p{L}])(?:spusť|spusťte|spouštěj|zavolej|run|execute)\s+(?:task|cargo|bun|bunx|npm|npx|git|gh)\s+[a-z][\w:.-]*/iu;

// Jméno 1 technologie smí být v pravidle. Nález je až popis, čím je projekt postavený, nebo výčet.
const TECH =
  "(?<![\\p{L}\\p{N}])(?:(?:Rust|Tokio|Axum|Tauri|TypeScript|JavaScript|Bun|React|Vue|Svelte|Electron|Swift|SQLite|Postgres|PostgreSQL|Docker)\\p{L}{0,3}|Node(?:\\.js)?)(?![\\p{L}\\p{N}])";
export const STACK: RegExp[] = [
  new RegExp(`(?:[Nn]aps[aá]n\\p{L}*|[Pp]ostaven\\p{L}*|[Bb]ěží|[Vv]yžaduje|[Pp]otřebuje|[Bb]uilt|[Ww]ritten|[Pp]owered by|[Rr]uns on|[Rr]equires)(?![\\p{L}])[^.]{0,40}?${TECH}`, "u"),
  new RegExp(`${TECH}\\s+(?:na|nad|on|with)\\s+${TECH}`, "u"),
  new RegExp(`${TECH}(?:\\s*(?:[,+/&]|a|and|na|nad)\\s*${TECH}){2,}`, "u"),
];
export const SHOUT_LABEL =
  /^(\s*(?:[-*+]\s+|\d+[.)]\s+)?)(?:IMPORTANT|CRITICAL|WARNING|NOTE|DŮLEŽITÉ|POZOR|UPOZORNĚNÍ|POZNÁMKA|VAROVÁNÍ)\s*[:!]\s*(\p{L})/u;
export const SHOUT_WORD =
  /(?<![\p{L}\p{N}_])(?:YOU MUST|MUST NOT|DO NOT|NEVER|ALWAYS|MUST|NIKDY|VŽDY|MUSÍŠ|MUSÍ|NESMÍŠ|NESMÍ|ZAKÁZÁNO|POVINNĚ|POVINNÉ)(?![\p{L}\p{N}_])/gu;
export const EMOJI = /[\u{1F000}-\u{1FAFF}\u{2600}-\u{2712}\u{2714}-\u{2716}\u{2718}-\u{27BF}]\uFE0F?\u200D?/gu;
export const INTRO_LABEL =
  /(?<![\p{L}])(?:(?:hlavním\s+)?(?:cílem|účelem|smyslem|důvodem|záměrem)(?:\s+[\p{L}]+){0,3}\s+(?:je|bylo)|(?:cíl|účel|smysl|důvod|záměr)(?:\s+(?:existence|projektu|tohoto|této|aplikace)){0,3}\s*(?::|je(?![\p{L}]))|(?:tento|tenhle)\s+(?:projekt|repozitář)|(?:projekt|repozitář)\s+(?:existuje|vznikl|slouží|má\s+za\s+cíl)|(?:the\s+)?(?:goal|purpose|aim)\s+(?:of\s+[\w\s]{1,30}\s)?is|this\s+(?:project|repo(?:sitory)?|file))(?![\p{L}])/iu;


