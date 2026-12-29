---
title: Claude Adapter Selection - Zed fork
description: Zed starts the fork Claude adapter instead of the registry adapter.
---

# Claude Adapter Selection

For Claude Agent, Zed starts the fork adapter instead of the registry adapter. `settings.json` keeps `agent_servers.claude-acp` with type `registry`, the same as official Zed.

## Release and Debug Build {#launch}

| Build | Adapter |
|---|---|
| Release (`task install`) | `Zed.app/Contents/MacOS/claude-agent-acp`, compiled by `task` in `sidecar/` |
| Debug (`task run`) | `bun sidecar/src/index.ts` of the checkout it was built from; a change applies to the next thread |

The debug build reads the adapter directory from `ZED_FORK_SIDECAR_DIR`. If the adapter file is missing, Zed starts the registry adapter without message edit and logs a warning.

## Source {#source}

`sidecar/` is a copy of `agentclientprotocol/claude-agent-acp` `v0.117.1` with the changes of the fork. It is part of this repo, thus one commit can change Zed and the adapter together. The agent id stays `claude-acp`, because `settings.json` and the ACP registry use it.

To update it to a new upstream tag, run these commands in the root of the repo:

```sh
git fetch --no-tags https://github.com/agentclientprotocol/claude-agent-acp.git 'refs/tags/<old tag>:refs/sidecar/<old tag>' 'refs/tags/<new tag>:refs/sidecar/<new tag>'
git diff --binary refs/sidecar/<old tag> refs/sidecar/<new tag> | git apply --3way --directory=sidecar
```

The tags go into `refs/sidecar/`, because Zed has tags with the same names. Resolve the conflicts, run `task` and `task check` in `sidecar/`, and write the new tag into this file and into `CLAUDE.md`.

## Remote Control Notice {#remote-control}

When Claude Code starts Remote Control with the session, the fork adapter does not show the notice "Remote Control connected". The notice would come in every new thread. A failed start still shows a warning. `/remote-control` shows the session URL.

## ACP Log Lines {#log}

The window `dev: open acp logs` shows fork lines with the prefix `[zed-fork]`: the protocol version, the adapter decision, each step of a rewind, and the duration or error of each extension request.

## Code {#code}

- `crates/agent_servers/src/fork_adapter.rs`: the `Launch` choice.
- `crates/agent_servers/src/acp/fork_log.rs`: the log lines.
- `script/bundle-mac`: copies `FORK_ADAPTER_BINARIES` into `Contents/MacOS` before the signature.
- Hooks: `git grep -n "fork: adapter with the ACP extension\|fork: Claude adapter\|fork: ACP log lines\|fork: ACP extension requests"`.

## Tests {#tests}

`cargo test -p agent_servers fork_adapter` checks the launch for a release and a debug build.

`task` in `sidecar/` runs the adapter tests in `sandbox-exec`, which blocks reads of `/Library/Application Support/ClaudeCode`. The SDK reads the machine's managed settings always from disk, and a managed `defaultMode` or `model` changes the results of the tests. The tests then see no managed settings, as in the upstream CI.
