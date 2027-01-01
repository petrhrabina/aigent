---
paths:
  - "crates/*_view/src/**/*.rs"
  - "crates/{ui,sidebar,overview,workbench}/src/**/*.rs"
---

- Barvu ber z `cx.theme()` a ikonu souboru z `ui::file_icon`. Písmo a barvy podle nastavení dává `ui::wear`.
- GPUI používej jen přes `gpui_kit`. Jeho dokumentace není přesná, platí zdrojáky `gpui-component` v registru Cargo.
- Nový panel nezávisí na crate `window`, spojí ho `crates/workbench/src/panels.rs`. Vzor je `crates/git_view/`.
