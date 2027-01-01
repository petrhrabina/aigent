---
paths:
  - "crates/{thread,thread_view,transcript}/src/**/*.rs"
  - "crates/window/src/threads.rs"
---

- Text zprávy, jméno threadu ani `SystemText` nepiš do logu.
- O tom, kdy zpráva odejde, rozhoduj jen v `crates/thread/src/queue.rs`, pravidla odtud čte i `fake_world`.
- Na změny se nedotazuj, přijdou jako `thread::News`.
