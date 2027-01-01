---
paths:
  - "crates/settings/src/**/*.rs"
  - "crates/settings_view/src/**/*.rs"
  - "defaults/settings.toml"
  - "extra/schemas/settings.json"
---

- Nové nastavení je pole v `crates/settings/src/model.rs` a řádek v `SETTINGS` v `crates/settings/src/table.rs`.
- K němu patří výchozí hodnota v `defaults/settings.toml` a řádek v `extra/schemas/settings.json`. Okno ho nakreslí samo.
- Hodnotu čti z `WindowState::settings` a měň ji jen přes `Preferences::set`.
