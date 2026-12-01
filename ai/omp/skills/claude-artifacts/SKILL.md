---
name: claude-artifacts
description: >-
  Read, edit, publish and comment on claude.ai artifacts (pages, Claude Design
  projects with project/*.dc.html, canvas.json, tokens) from omp. Use whenever
  the user gives a claude.ai/artifact or claude.ai/code/artifact link, or asks
  to create, update, or read comments on an artifact. Plain fetches only return
  an empty "Loading…" shell.
---

# Claude artifacts

`~/.omp/agent/skills/claude-artifacts/artifact` drives Claude Code's built-in
`Artifact` tools through headless `claude -p` (signed-in claude.ai account,
`CLAUDE_CODE_ARTIFACT=1`). Each call is one Claude Code session: 10–60 s, billed
to the user's plan limits. Batch work; never call it in a loop over files.

## Sync model

The user does not manage sync; you do, invisibly:

- Local copies live in `~/.cache/claude-artifacts/<id>/` (`<id>` = last URL
  segment), never in the worktree. Copy files into the repo only when the user
  explicitly asks.
- Before reading or editing, run `artifact pull <url>`. It prints the local dir.
  It refuses when local edits are unpushed: push them first, or `--force` only
  if the user wants them discarded.
- After editing files in that dir, run `artifact push <url>`. It publishes every
  changed file and exits non-zero on failure (no edit access, artifact changed
  upstream). On "changed upstream": `pull --force` would lose the edits, so save
  them aside, pull, reapply, push.
- `#…` URL fragments (`#page-…`, `#artboard-…`) are browser-only; strip them.

## Commands

```sh
A=~/.omp/agent/skills/claude-artifacts/artifact
$A pull <url> [--all] [--force]   # --all adds artifact-type/** (13 MB design runtime; rarely needed)
$A push <url> [path...]           # default: all files changed since pull
$A status <url>                   # unpushed local changes
$A dir <url>                      # local dir, no network
$A do [<url>] "<instruction>"     # anything else, in plain words
```

`do` hands the instruction to Claude Code with the Artifact, ArtifactComments,
ArtifactData, Read, Write, Edit, Glob and Grep tools, cwd = the artifact's cache
dir (or `~/.cache/claude-artifacts/_scratch` without a URL). Use it for:
creating a new artifact (write the HTML there first, ask for the URL back),
listing the user's artifacts, reading or replying to comments, artifact data,
sharing state. Ask for a parseable last line when you need a value back.
Deleting an artifact needs interactive confirmation: tell the user to run
`/artifacts` in `claude` and press `d`, or delete it from claude.ai/code/artifacts.

## Claude Design projects

- `project/canvas.json`: `pages[]` (`id`, `name`) and `boards` keyed by file
  (`page`, `title`, `x`, `y`, `w`, `h`).
- `project/*.dc.html`: one board each. Tokens under `project/tokens/` and
  `project/ds/`.
- `SKILL.md`, `index.html` and `artifact-type/**` belong to the Design type, not
  the user's content.

## Failure handling

Session logs (stream-json) are in `<dir>/.sync/{pull,push,do}.jsonl`. Common:

- `Artifacts need a claude.ai login` / auth errors: user runs `claude auth login`.
- `read-back HTTP 403` on push: user has view-only access.
- Overrides: `CLAUDE_ARTIFACTS_MODEL` (default `sonnet`), `CLAUDE_ARTIFACTS_TIMEOUT`
  (s, default 600), `CLAUDE_ARTIFACTS_CACHE`.
