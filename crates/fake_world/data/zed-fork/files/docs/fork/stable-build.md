---
title: Stable Build and ACP v2 - Zed fork
description: task install builds a signed stable Zed.app; the release build uses ACP v2.
---

# Stable Build and ACP v2

`task install` builds a signed stable `Zed.app` and installs it into `/Applications`. Every fork build talks ACP v2 to agents.

## Stable Build {#stable-build}

- `FORK_RELEASE_CHANNEL=stable` sets the release channel in `script/bundle-mac`.
- A local install stops before the DMG step.
- A local install does not compile `remote_server` (about 6 of 18 minutes). It is not in `Zed.app`: Zed downloads the official one for an SSH project.
- The build is signed with the certificate `Zed Fork`, so TCC does not ask again after each build.
- Keychain asks again for each item after each build: the certificate has no Apple Team ID, thus Keychain knows the binary only by its cdhash. The debug build of `task run` therefore reads logins and API keys from `~/.config/zed/development_credentials`, which `script/fork-dev-credentials.ts` copies from Keychain once.
- The installed Zed does not check for updates (`ZED_UPDATE_EXPLANATION`).

## Cleanup of target/ {#cleanup}

Cargo never deletes old build files, thus `target/debug` grows by tens of GB in a day. `task clean` deletes only `target/debug`. The next debug build or test compiles everything again (about 10 minutes), thus no other task runs it. The user runs it when the disk is full.

These folders stay: the release build (`target/aarch64-apple-darwin`, `target/release`), because the next `task install` compiles only the changed crates, `target/rust-analyzer`, `target/dylint` and `target/wasi-sdk`. To delete all of `target/`, run `cargo clean`.

### Old object files {#object-files}

Upstream sets `split-debuginfo = "unpacked"` in the dev profile. rustc then keeps the object files of a build for the debugger. An incremental build gives them new names and the old ones stay until `task clean`: about 0.16 GB after each small change of `agent_ui`.

Do not change it to `"off"`. Measured on 2026-12-28: a small change of `agent_ui` built in 52–70 s instead of 11–15 s, and a backtrace had no line numbers for the crate that is linked into the binary.

## ACP v2 {#acp-v2}

The fork turns on `acp-beta` itself, without a setting and without Zed staff status.

- A release build always uses ACP v2. A settings override cannot turn it off.
- A debug build counts every user as staff, so the staff default turns on ACP v2. With `ZED_DISABLE_STAFF`, the fork turns it on.
- Known limit: in a debug build without `ZED_DISABLE_STAFF`, the override `"acp-beta": "off"` turns off ACP v2.

## Code {#code}

- `script/bundle-mac`: `git grep -n "# fork: stable build\|# fork: no remote_server"`.
- `crates/feature_flags/src/fork_acp_v2.rs`: `git grep -n "// fork: ACP v2"`.

## Tests {#tests}

Tests in `fork_acp_v2.rs` check a release build, a debug build without staff and the flag store. `test_connect_with_default_flags_initializes_with_v2` checks that `initialize` asks for protocol version 2.
