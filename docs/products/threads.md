# Threads

Thread je rozhovor uživatele s Claudem nad složkou workspace nebo worktree: zprávy, nástroje a jejich povolení, fronta, volby modelu a změněné soubory. Agent ve [workflow](workflows.md) je něco jiného, řídí ho program. Slovo „session“ se v okně nepoužívá, v kódu znamená běžící proces Clauda.

## V okně

- **Thread je v pravém panelu** (`cmd-alt-b`) a zůstává tam, i když se ve středu otevírají soubory. Nový založí `cmd-n` v hlavní složce workspace, hlavní thread worktree se otevře kliknutím na worktree.
- **Záložky threads** jsou v řadě pod titulkem, v pořadí, jak vznikly. Má je jen 20 naposledy použitých, otevřený a ty, o kterých má uživatel vědět (pracují, čekají, selhaly, nepřečtené), protože každá záložka stojí čas v každém snímku. Ostatní najde tlačítko „+N“ nebo paleta s předponou `@`.
- **Co uživatel v rozhovoru rozbalí, zůstane na místě a roste dolů.** Konec se zase sleduje, jakmile je vidět. Jinak by otevření dlouhého výstupu odsunulo jeho vlastní hlavičku.
- **Výstup nástroje je zkrácený na 40 řádků**, u příkazu na posledních 40. Celý se otevře v editoru kitu, který kreslí jen viditelné řádky.

## Zprávy a fronta

| Způsob | Klávesa | Kdy zpráva odejde |
| --- | --- | --- |
| Send | `enter` | po konci odpovědi. Víc zpráv se spojí do jedné |
| Send now | `cmd-shift-enter` | Claude ji přečte uprostřed odpovědi, po dalším kroku |
| Send to queue | `cmd-alt-enter` | až je opravdu hotovo, i práce na pozadí. Jde po jedné |

- **Po zastavení, chybě, pádu a restartu fronta čeká** a řekne proč. Další zpráva z ní počítá s odpovědí, která nedoběhla. Pustí ji až další zpráva uživatele, ta jde první a sama.
- **Když poslední odpověď končí otazníkem, čeká fronta také.** Její zpráva by byla odpovědí na otázku, kterou neviděla.
- **Text zprávy se neztratí:** než Claude začne odpovídat, je uložená jako koncept a když skončí dřív, vrátí se do pole. Rozepsaný text se ukládá po 0,5 s.
- **`/clear`, `/new` a `/reset` otevřou nový thread** a Claudovi se nepošlou. Claude Code by jimi začal jiný rozhovor a po restartu by z jednoho threadu byly dva. Ostatní příkazy jdou beze změny.
- **Zastavení, které Claude do 5 s neposlechne, zavře jeho session.** Stop musí fungovat vždy.

## Na co se Claude ptá

- **Klávesy:** `cmd-y` ano, `shift-cmd-y` vždy, `alt-cmd-y` ne. Fungují i s kurzorem ve zprávě. Enter ani holá písmena nepovolují nic, šlo by to omylem při psaní. Dotaz, u kterého Claude Code radí opatrnost (`defaultToNo`), klávesou povolit nejde.
- **„Always“ pošle všechno, co Claude Code navrhl**, a karta to celé vypíše i s místem, kam se to zapíše.
- **Otázka na úpravu souboru ukazuje diff** proti souboru na disku. Když se složit nedá, třeba u souboru nad 2 MB, je tam text, který poslal Claude.
- **Otázky jsou formulář** s jednou otázkou naráz a polem pro vlastní odpověď. Vynechaná jde Claudovi jako `[No preference]`, tak ji čte Claude Code.
- **Poznámka k plánu patří jen k „ne“**, u souhlasu ji Claude Code nemá jak předat.
- **Z více dotazů je vidět nejstarší a počet ostatních.** Každý má vlastní kartu a odpovídá se podle jeho id, takže klik na starou kartu nepovolí jiný příkaz a rozepsaný důvod neodejde jinam.

## Volby Clauda

- **Model, úsilí a režim** jsou v nabídkách pod zprávou, nebo místo nich tlačítka [presetů](settings.md#presety-clauda).
- **Nový thread začíná s výchozím presetem.** Bez něj má poslední použitý model a úsilí a režim, který se ptá: volnost, kterou uživatel dal jedné práci, nemá potichu platit pro jinou.
- **Modely a úsilí říká Claude Code při startu**, náš kód nezná jediné jméno. Poslední známý seznam se ukazuje do dalšího startu. Režimy Claude Code nevypisuje, proto jsou výčet v `thread`.
- **Volba platí, až ji Claude přijme**, i uprostřed odpovědi. Když odmítne, nic se nezmění a okno řekne proč.
- **Model, který už v nabídce není, nahradí výchozí** a thread to napíše. Jinak by selhala až první zpráva.
- **Režim nastavuje vždy Aigent**, i když má uživatel v nastavení Claude Code jiný. `bypassPermissions` se nenabízí a Auto jen u modelu, který ho umí.
- **Volný režim je vidět pořád**, pole pro zprávu má okraj v barvě varování. Volný je každý, ve kterém Claude mění soubory nebo pouští příkazy bez otázky.
- **Když režim změní Claude, okno ho následuje a zapamatuje si ho.** Výjimka je režim z „Always“, ten skončí s jeho session.
- **Vybraný preset se nikde nepamatuje**, pozná se z toho, co v threadu platí (`selected_preset`). Kliknutí nastavuje model, úsilí a pak režim: co model umí, ví až on.
- **Text presetu pro systémový prompt patří threadu.** Uloží se k jeho volbám a Claude Code ho dostane při každém startu. V logu je jen jeho délka.

## Změněné soubory

- **Na konci odpovědi je seznam souborů, které změnila.** Každý je v něm jednou, od stavu před první úpravou po stav za poslední, i s tím, co s ním mezitím udělal formátovač. Co se vrátilo do původního stavu, v seznamu není.
- **Soubory změněné příkazem v seznamu být nemusí**, rozhovor neříká, co změnil Bash. Nápověda seznamu to říká.
- **Diff ukazuje změnu toho volání nebo tahu**, ne stav proti commitu, takže platí i po commitu a dalších úpravách. Ze záložky vede tlačítko na soubor, jak je teď, a na diff proti commitu.
- **Změna jsou celé texty souboru před a po**, patch se z nich složí až při otevření. Patch od Claude Code má místo tabulátorů mezery, proto slouží jen ke kontrole počtu řádků.
- **U uložených rozhovorů dodává texty změn program `claude_agent`**, SDK je vynechává.

## Spojení s Claudem

- **Id threadu je id rozhovoru v Claude Code.** Nový thread si ho určí sám, takže se nikdy nemění a žádný převod není potřeba. Nepoužitý nový thread se vrátí znovu, aby se nehromadily.
- **Rozhovory patří Claude Code**, Aigent je nemaže. V databázi (`thread_meta`) je jen to, co Claude Code neví: projekt, nepřečteno, koncept, volby a fronta. Řádek přežije odebrání workspace a po novém přidání složky se najde podle `cwd`.
- **Jeden proces programu `claude_agent` a v něm session pro každý otevřený thread.** Start čeká na prostředí login shellu, po pádu se spustí znovu při další potřebě.
- **Session se otevře s otevřením threadu.** Když ji nikdo nevidí a nic nedělá, nepoužitá se zavře hned a použitá po 5 minutách. Tak dlouho žije cache v API, proces drží stovky MB a nový start trvá asi 0,5 s. Pracující, čekající a ta s úlohou na pozadí se nezavře nikdy.
- **Thread obnovený po startu Clauda nespustí**, udělá to až první písmeno.
- **Send now jde s prioritou `next`, ne `now`**, která by odpověď ukončila. Claude Code zprávu drží, dokud ji Claude nepřečte, a do té doby je v kartě fronty.
- **Že je hotovo, říká Claude Code stavem `idle`.** Posílá ho jen s proměnnou `CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS`. Po konci úlohy na pozadí totiž Claude často promluví sám a fronta by ho předběhla. Když stav nepřijde, jde fronta po 2 s dál.
- **Zaplnění kontextu** roste s každou odpovědí podle jejích tokenů. Rozpis se ptá `context_usage` s `detail: summary`, výchozí `full` počítá tokeny voláním API.
- **Text zprávy ani jméno threadu nejsou v logu**, jméno bývá první zpráva.

## Kreslení rozhovoru

- **Položky dělá `transcript`**, stejně ze živého i z uloženého rozhovoru. Id jim dává Claude (`uuid` zprávy, id z API, `tool_use_id`), takže views drží stav i po novém načtení. Uložený rozhovor nezná cenu ani délku tahu, Claude Code je do něj nezapisuje.
- **Neznámý druh zprávy se jednou zapíše do logu jako varování** a rozhovor jde dál.
- **Změny rozhovoru se sbírají 30 ms a jen pro otevřený thread.** Když se změnily jen položky, přijde `TranscriptChanged` místo `notify` a zbytek okna se nekreslí.
- **Každá položka má vlastní view a kreslí se jen viditelné.** Cena snímku roste s délkou odpovědi, která je vidět, protože `TextView` rozvrhne vždy celý text.
- **Odpověď se objevuje plynule:** nová slova rozsvěcí kit (`stream_fade`) a rozhovor klouže ke konci přes `thread_view/src/glide.rs`. Obaluje seznam kitu, který řádky jinam dát neumí, a posouvá je už při rozmístění, takže klik i výběr trefí to, co je vidět. Klouže jen psaná odpověď, kterou panel sleduje na konci.
- **Diagramy, vzorce a upozornění** kreslí `ui`, stejně jako na stránkách. Diagram je do uzavření bloku kód, a když nejde nakreslit, zůstane zdroj a důvod. `$5 a pak $10` není vzorec: platí pravidlo Pandocu, uvnitř nesmí být mezera na kraji a za posledním `$` číslice.

## Co neumí

- obrázky ve zprávě a zmínky souborů s našeptáváním,
- vrácení ke starší zprávě a větvení rozhovoru,
- kvótu a víc účtů,
- formuláře MCP serverů: odmítnou se a thread to napíše.

## Crates

| Crate | Co v něm je |
| --- | --- |
| `thread` | rozhovory, fronta a volby |
| `thread_view` | kreslení rozhovoru a pole pro zprávu |
| `transcript` | položky rozhovoru ze zpráv Claude Code |
| `claude_agent` | spojení s Claude Code, viz [jeho README](../../sidecar/claude/README.md) |

Na čem závisí, je v [mapě crates](../architecture/crates.md).
