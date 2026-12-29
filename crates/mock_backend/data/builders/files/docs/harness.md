---
title: Vlastní pravidla
description: 'Pravidla lintu z packages/harness. Ukázky Špatně a Správně ověřuje ESLint RuleTester.'
---

# Vlastní pravidla

## io-callback

Na IO se sahá jen přes ověřený callback

Skutečné IO smí být jen výchozí hodnota parametru s typem `Callback` z `@app/schema`. Parametr se jmenuje po IO, takže `mkdir` je `mkdirCallback` a `Bun.stdout.write` je `stdoutWriteCallback`. Co IO vrátí, je `unknown`, a použít to jde až po ověření schématem přes `validateCallback`, u funkcí bez `Promise` přes `validateSyncCallback`. Každé IO importuje a volá v celém projektu jediný soubor: když už existuje, použij třídu, která ho má. Platí to i pro testy, ty místo IO předají vlastní funkci nebo použijí hotovou třídu.

Špatně:

```ts [packages/fs/src/directory.ts]
import { mkdir } from 'node:fs/promises';

export class Directory {
  async create(directory: string) {
    await mkdir(directory, { recursive: true });
  }
}
```

Správně:

```ts [packages/fs/src/directory.ts]
import { mkdir } from 'node:fs/promises';
import type { Callback, ValidCallback } from '@app/schema';
import { validateCallback, z } from '@app/schema';

export class Directory {
  readonly #mkdir: ValidCallback<typeof mkdir, string | undefined>;

  constructor(mkdirCallback: Callback<typeof mkdir> = mkdir) {
    this.#mkdir = validateCallback(mkdirCallback, z.string().optional());
  }

  async create(directory: string) {
    await this.#mkdir(directory, { recursive: true });
  }
}
```

## no-comment

Jediný komentář je docblock exportu

Komentář uvnitř kódu nikdo neověřuje, takže zastará a začne lhát. Povolený je jen docblock přímo nad exportem a docblock souboru s `@module`. Co kód dělá, řekni jménem funkce nebo konstanty. Pravidlo nebo záměr patří do docblocku exportu nebo do `docs/`.

Špatně:

```ts [packages/clock/src/clock.ts]
// Nejdelší spánek.
const MAX = 60;

export const sleep = () => MAX;
```

Správně:

```ts [packages/clock/src/clock.ts]
const MAX_SLEEP_SECONDS = 60;

/**
 * Vrátí nejdelší spánek v sekundách.
 */
export const sleep = () => MAX_SLEEP_SECONDS;
```

## no-index-file

Soubor index.ts se nepoužívá

Co je veřejné, určuje `exports` v `package.json`, takže `index.ts` by to jen opisoval. Pojmenuj soubor podle toho, co v něm je, a uveď ho v `exports`.

Špatně:

```ts [packages/clock/src/index.ts]
export { now } from '#clock';
```

Správně:

```ts [packages/clock/src/clock.ts]
export const now = () => 1;
```

## no-loop-expect

`expect` v cyklu se musí spustit

Nad prázdným seznamem se tělo cyklu nespustí a test projde, i když kód nic nevrátil. Porovnej celý seznam jedním `expect`. Cyklus smí jít jen přes seznam napsaný přímo v něm, nebo mít pevný počet opakování.

Špatně:

```ts [packages/board/tests/task.test.ts]
for (const task of await listTasks()) {
  expect(task.isMine).toBe(true);
}
```

Správně:

```ts [packages/board/tests/task.test.ts]
const tasks = await listTasks();

expect(tasks.map(({ isMine }) => isMine)).toEqual([true, true]);
```

## no-null

Prázdná hodnota je `undefined`, `null` zůstává na hranici

Dvě prázdné hodnoty znamenají dvojí kontrolu a převody mezi nimi. V kódu je proto jen `undefined`, které vrací i `Map.get`, `find` a `?.`. Formát JSON s `null` čte a zapisuje `nullableSchema`, `null` z cizí funkce převede `?? undefined` hned u volání.

Špatně:

```ts [packages/board/src/task.ts]
export const findName = (names: Names, id: string): null | string => names.get(id) ?? null;
```

Správně:

```ts [packages/board/src/task.ts]
export const findName = (names: Names, id: string): string | undefined => names.get(id);
```

## no-plural-twin

Jedna věc nemá dva soubory lišící se číslem

Z `context.ts` a `contexts.ts` nejde poznat, co je kde. Obvykle jde o jednu věc: soubory spoj a nech jednotné číslo. Když popisují něco jiného, pojmenuj jeden z nich podle toho, co v něm je.

Špatně:

```ts [packages/board/src/tasks.ts]
export class Tasks {}
```

Správně:

```ts [packages/board/src/task.ts]
export interface Task {}

export class Tasks {}
```

## no-shared-fake-value

Náhrada nemá zadrátovanou hodnotu, kterou musí znát test

Třída v `testing.ts` nečte exportovanou hodnotu ze svého souboru, ani exportovanou funkci bez parametrů, která vrací pořád totéž. Co sdílí náhrada s testem, přijde konstruktorem nebo je vlastností instance, takže test hodnotu vidí u sebe.

Špatně:

```ts [packages/git/src/testing.ts]
export const head = () => 'e'.repeat(40);

export class World {
  readonly commit = head();
}
```

Správně:

```ts [packages/git/src/testing.ts]
export class World {
  constructor(readonly commit: string) {}
}
```

## no-single-call-function

Funkce s jediným voláním patří k volajícímu

Logika se nedrobí na kousky, které čte jediné místo. Vlastní funkci nebo soukromou metodu má jen kód, který volá víc míst. Přednost má `complexity`: když by volající po vložení překročil její limit, funkce zůstane zvlášť a pravidlo ji nehlásí. Nehlásí ani type guard, komponentu a souběžně spuštěnou práci, ty bez funkce napsat nejde.

Špatně:

```ts [packages/board/src/title.ts]
const cut = (text) => text.trim();

export const titleOf = (name) => `Úkol ${cut(name)}`;
```

Správně:

```ts [packages/board/src/title.ts]
export const titleOf = (name) => `Úkol ${name.trim()}`;
```

## no-single-importer-file

Vlastní soubor má jen kód, který se používá zvlášť

Balíček začíná jedním souborem. Dva soubory balíčku patří k sobě, když je čte stejný balíček nebo když jeden používá druhý. Balíček druhu `app` aplikaci skládá a bere všechno, proto soubory nespojuje. Takový soubor patří do souboru, se kterým se používá, a soubor bez čtenáře do hlavního souboru balíčku. Vstupní soubor (`main.ts` nebo soubor s `export default`) se neslučuje a počítá se jako samostatný čtenář. Soubory, které importují různé knihovny třetích stran, se neslučují, aby jeden netáhl závislost druhého. Neslučuje se ani soubor, který skládá jiné soubory balíčku, se souborem, na kterém ty soubory stojí, protože by vznikl kruh importů. Čtenáři se počítají po balíčcích z celého repozitáře. Importy typů se počítají, importy testů ne.

Špatně:

```ts [packages/clock/src/calendar.ts]
export const formatTime = () => 1;
```

Správně:

```ts [packages/clock/src/clock.ts]
const formatTime = () => 1;

export const now = () => formatTime();
```

## no-single-reader-package

Vlastní balíček má jen kód, který čtou aspoň dva

Balíček, který čte jediný jiný balíček, patří do svého čtenáře. Čtenář je balíček, který z něj něco importuje, i kdyby jen typ. Jeden program druhu `app` se nepočítá, protože aplikaci skládá. Dva a víc programů se počítají jako další čtenář, balíček je pak smlouva mezi nimi. Balíčky druhu `tool`, testy a ukázky se nepočítají. Balíček bez čtenáře, který jen skládá program, se nehlásí. Zvlášť zůstane vlastník IO a balíček, který importuje knihovnu třetí strany. Balíčky v `separate` mají výjimku a pravidlo ohlásí i tu, která už není potřeba. Sloučený kód čtenář sám používá, proto ho `no-unrelated-export` zase neoddělí.

Špatně:

```ts [packages/state/src/state.ts]
export class StateStore {}
```

Správně:

```ts [packages/board/src/board.ts]
class StateStore {}

export class Board {
  readonly #state = new StateStore();
}
```

## no-single-use-export

Kód s jednou referencí leží tam, kde se používá

Export je pro kód, na který odkazují aspoň dva soubory: víc cizích, nebo jeden cizí a ten vlastní. Na co odkazuje jediný cizí soubor, patří přímo do něj a bez `export`. Výjimka je stavební díl vytvořený funkcí z `factories`, například worker: skládá se do workflow a samostatný soubor má vždy. Re-export se počítá jako import. Produkční kód, na který odkazují jen testy, nikdo nepoužívá: smaž ho i s jeho testy, náhradu pro testy přesuň do `testing.ts`.

Špatně:

```ts [packages/board/src/title.ts]
export const titleOf = (name) => name.trim();
```

Správně:

```ts [packages/board/src/board.ts]
const titleOf = (name) => name.trim();

export const createBoard = (name) => ({ title: titleOf(name) });
```

## no-single-user-declaration

Konstanta a funkce s jediným uživatelem leží v něm

Konstanta nebo funkce na úrovni souboru je pro věc, kterou používají aspoň dvě jiné věci v souboru. Když ji používá jediná třída nebo funkce, patří dovnitř: do třídy jako privátní statické pole nebo metoda, do funkce jako místní konstanta. Délka třídy ani funkce není důvod ji nechat venku. Když ji používá jen jiná konstanta, zůstává vedle ní, protože konstanta nemá tělo, kam by šla. Totéž platí pro kód na úrovni souboru a pro `export default`. V souboru `.tsx` zůstává venku i objekt, pole a funkce, protože uvnitř komponenty by při každém vykreslení vznikly znovu.

Špatně:

```ts [packages/clock/src/clock.ts]
const MAX_SLEEP = 60;

export const sleep = () => MAX_SLEEP;
```

Správně:

```ts [packages/clock/src/clock.ts]
export const sleep = () => {
  const maxSleep = 60;

  return maxSleep;
};
```

## no-test-data-export

Soubor testing.ts exportuje chování, ne data

Export v `testing.ts` je třída, funkce nebo typ. Hodnotu, kterou test potřebuje znát, si test volí sám a náhradě ji předá: přijde konstruktorem nebo je vlastností instance. Z hotového objektu se stane funkce, která ho vytvoří.

Špatně:

```ts [packages/git/src/testing.ts]
export const HEAD = 'e'.repeat(40);

export class World {
  readonly head = HEAD;
}
```

Správně:

```ts [packages/git/src/testing.ts]
export class World {
  constructor(readonly head: string) {}
}
```

## no-type-escape

Typ se nesmí jen prohlásit

Typ, který nikdo neověřil, lže, a chyba se ukáže až jinde. Data zvenku ověř schématem, uvnitř kódu zužuj podmínkou nebo přes `assert`. Typ konstanty napiš k její deklaraci.

Špatně:

```ts [packages/board/src/task.ts]
export const isName = (value: unknown): value is Name => value !== '';
export const sizes = { small: 1 } satisfies Sizes;
```

Správně:

```ts [packages/board/src/task.ts]
export const parseName = (value: unknown) => nameSchema.parse(value);
export const sizes: Sizes = { small: 1 };
```

## no-unowned-global

Na platformu smí jen balíček, který ji vlastní

Každé volání ven z programu má jediný balíček, aby šlo nahradit v testu a najít na jednom místě. Když hláška jmenuje balíček, vezmi si z něj rozhraní, například `Fetch`, a objekt dostaň jako parametr. Když volání vlastníka nemá, neobcházej to a zeptej se uživatele, který balíček ho dostane v `packages/harness/src/harness.ts`.

Špatně:

```ts [packages/board/src/board.ts]
export const loadTasks = () => fetch(new Request('https://example.com/tasks'));

export const worker = new Worker('worker.ts');
```

Správně:

```ts [packages/board/src/board.ts]
import type { Fetch } from '@app/http/fetch';

export const loadTasks = (fetch: Fetch) => fetch.send(new Request('https://example.com/tasks'));
```

## no-unrelated-export

Balíček i soubor drží jen exporty, které se používají spolu

Dva exporty patří k sobě, když je čte stejný balíček nebo když jeden používá druhý. Balíček druhu `app` aplikaci skládá a bere všechno, proto exporty nespojuje a skupina, kterou čte jen on, se nehlásí. Když jiné balíčky čtou z jednoho balíčku víc skupin, které nic nespojuje, patří každá do vlastního balíčku. Export, který čte jen jiný vstupní soubor téhož balíčku než zbytek souboru, patří do vlastního souboru. Importy typů se počítají, importy testů ne.

Špatně:

```ts [packages/git/src/git.ts]
export class Git {}

export const readHunks = () => [];
```

Správně:

```ts [packages/hunk/src/hunk.ts]
export const readHunks = () => [];
```

## no-unused-export

Exportuje se jen to, co importuje jiný soubor

Export je pro věc, kterou importuje jiný soubor v repozitáři. Věc, kterou používá jen vlastní soubor, export nemá. Importy z testů se nepočítají.

Špatně:

```ts [packages/clock/src/clock.ts]
export const MAX_SLEEP = 60;

export const sleep = () => MAX_SLEEP;
```

Správně:

```ts [packages/clock/src/clock.ts]
const MAX_SLEEP = 60;

export const sleep = () => MAX_SLEEP;
```

## require-export-doc

Veřejný export má docblock s ukázkou

Soubor z `exports` v `package.json` je veřejné API balíčku. Nahoře má docblock s jednou větou a `@module`. Každý jeho export má docblock s popisem a blokem `ts`, který jde zkopírovat a spustit: importuje balíček jménem a výsledek ověří přes `expect`. Pomocnou funkci, která veřejná být nemá, přesuň do vlastního souboru. Ukázky spouští `task doctest`.

Špatně:

```ts [packages/clock/src/clock.ts]
export const now = () => 1;
```

Správně:

````ts [packages/clock/src/clock.ts]
/**
 * Aktuální čas.
 *
 * @module Clock
 */

/**
 * Vrátí aktuální čas v milisekundách.
 *
 * ```ts
 * import { now } from '@app/clock';
 * import { expect } from '@app/testing';
 *
 * expect(now()).toBeGreaterThan(0);
 * ```
 */
export const now = () => 1;
````

## require-package-manifest

package.json nemá předepsaný tvar

Všechny balíčky mají stejný tvar, aby šlo jejich jméno, API a závislosti najít bez čtení kódu. Uprav pole podle ukázky. `#*` i `exports` míří do `src/`. Co je v `exports`, je veřejné, ostatní soubory zůstanou jen balíčku. Balíčky workspace mají verzi `workspace:*`, knihovny `catalog:` a jejich verze je v kořenovém `package.json`. Závislost, kterou druh balíčku nesmí, nahraď rozhraním nižšího balíčku.

Špatně:

```json [packages/board/package.json]
{
  "name": "@app/boards",
  "private": true,
  "type": "module",
  "imports": { "#*": "./src/*.ts" },
  "dependencies": { "zod": "4.6.7" },
  "kind": "domain"
}
```

Správně:

```json [packages/board/package.json]
{
  "name": "@app/board",
  "private": true,
  "type": "module",
  "imports": { "#*": "./src/*.ts" },
  "exports": { ".": "./src/board.ts" },
  "dependencies": { "@app/files": "workspace:*" },
  "kind": "domain"
}
```

## require-subpath-import

Vlastní soubory se importují přes #

Cesta přes `#` se při přesunu souboru nemění a je z ní vidět, že import zůstává v balíčku. Nahraď `./`, `../` i vlastní jméno balíčku za `#{modul}`, nebo spusť `task lint:fix`. Data, například `.json`, převeď na modul `.ts`. Cizí balíček importuj jménem `@app/{balíček}` a přidej ho do `dependencies`.

Špatně:

```ts [packages/clock/tests/clock.test.ts]
import { SystemClock } from '../src/clock';
import { fakeTime } from '@app/clock/testing';
```

Správně:

```ts [packages/clock/tests/clock.test.ts]
import { SystemClock } from '#clock';
import { fakeTime } from '#testing';
```

## require-table-naming

Tabulka se jmenuje v jednotném čísle a sloupec ve snake_case

Řádek tabulky je jedna věc, proto se tabulka jmenuje po ní: `user`, ne `users`. Jméno je malými písmeny a slova odděluje podtržítko, takže vedle sebe nevzniknou `board_tasks`, `boardTask` a `board-task`. Platí pro `table(…)` z `@app/database` i pro `CREATE TABLE` v textu SQL. Slovo, které na `s` končí už v jednotném čísle (`status`, `class`, `analysis`), projde. Sloupec v `CREATE TABLE` je ve snake_case: `started_at`, ne `startedAt`. Sloupcům z `table(…)` dává jméno ve snake_case sama funkce.

Špatně:

```ts [packages/board/src/board.ts]
import { table } from '@app/database';

export const userTable = table('users', userSchema);
```

Správně:

```ts [packages/board/src/board.ts]
import { table } from '@app/database';

export const userTable = table('user', userSchema);
```
