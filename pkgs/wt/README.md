# wt

Feature-scoped workspaces spanning several repos: a set of worktrees inside a
mirror of the whole checkout, so every sibling path keeps resolving.

```
wt                 open a session, picking one when none is named
wt <id>            the same, by name or unique prefix; a running session keeps the
                   tabs it has, gaining only the ones its members lack
wt new <name>      pick members, mirror the workspace, check them out detached
wt add <repo>      turn a mirror symlink into a worktree, and open a tab for it
wt promote <repo>  the swap backwards: the main checkout takes the branch
wt recreate [<id>] throw the gibus session away and open a new one
wt mv <id> <name>  rename (alias `rename`); moves the directory when it sits at the
                   default path and repairs its worktrees; refused while it runs
wt rm [<id>]       guarded teardown (dirty tree / unpushed / stashes; --force)
wt ls [--json]     sessions, members, branches
wt path [<id>]     a session root, for shell use; --exact, for a name from elsewhere
wt main [--path]   the main checkout's gibus session, or with --path its root (the workspace)
wt tabs [<id>]     have a session run with its members' tabs, without opening its window
wt sync [--fix]    drift report / repair
```

## Layout

```
crates/core/     registry, mirror, hydration, git, branch, drift, gibus
crates/cli/      the `wt` binary
crates/cli/tests/  the end-to-end suite
```

## Build

The CLI is packaged (`package.nix`, installed by the `work` group of the dotfiles), so
a rebuild is enough. For the dev loop:

```sh
cargo build            # or: nix shell nixpkgs#cargo nixpkgs#rustc --command cargo build
cargo nextest run      # unit tests and the end-to-end suite
```

The suite in `crates/cli/tests/` drives the built binary against a throwaway
workspace: real git repos, real worktrees, its own `HOME` and XDG directories, so a
test can neither read nor damage the machine's own sessions. `common::Fixture` builds
one per test, and drops it on the way out. The gibus tests (`tests/gibus.rs`) run a real
one, isolated by the fixture's directories: `GIBUS_BIN`, else the build in
`~/projects/gibus`. gibus is no package yet, so the package's build runs every test
but those; git and direnv are its check inputs, and a test without its program fails
rather than skips.

## Configuration

`~/.config/wt/config.toml`, written by hand — naming the repos wt may touch
describes a codebase, which is not something to commit to a dotfiles repo. Nothing
about a particular workspace is compiled in either, so `workspace` is required;
every other key has a default:

```toml
workspace = "~/work"                 # the multi-repo checkout to mirror; else $WT_WORKSPACE
default_root = "~/work/sessions"     # default: <workspace>/sessions
main_session = "work-main"           # the gibus session in the workspace itself; default: <workspace name>-main
repos = ["app", "docs", "lib"]       # the picker's pre-approved list, and the tabs' order; default: every repo
hydrate = [".envrc", ".env*"]        # git-ignored paths a worktree needs; see below
```

Members' tabs sit in `repos` order, unlisted ones after by name; a tab wt opens
mid-session is moved into place, and tabs that are nobody's are left where they
are. Tabs are named by `mux-name`, or
after the bare repo where it is not on PATH.

Unknown keys are an error rather than a shrug, so a typo says so.

`WORKSPACE_ROOT` is deliberately *not* read: inside a session it points at the
mirror, not at the checkout the mirror was built from.

Repo names and branch names are never hardcoded. Members come from `repos`, and
each one is checked out **detached** at its own main branch — `origin/HEAD`, else a
`GIT_MAIN_BRANCH` that resolves there, else whichever of `main`/`master`/`staging`/
`trunk`/`develop` exists. Naming a branch is left to whoever does the work.

Hydration copies the paths `hydrate` names, as they stand, and runs `direnv allow`.
Which git-ignored files a worktree is unusable without is a property of a codebase,
so the list is configuration; the default is `.envrc`, `.env*`, `.nvim.lua`,
`.taplo.toml`, `.claude/settings.local.json`. A pattern with no `/` matches a name
at any depth, one with a `/` matches the path from the repo root, and `*` stands for
any run of characters within a single name. An empty list is taken at its word.

Keep it to *environment*. Anything heavier — installed dependencies, generated code
— belongs in the repo's own `post-checkout` hook, and state does not travel at all:
a `Session.vim` records a cwd and absolute paths, so a copy restores the checkout it
was written in. For the same reason the mirror leaves out the workspace's own.

## The session root

`WORKSPACE_ROOT` points at the session, so anything resolving paths against it
lands in the session's own repos. It is a property of the **session**, not of a
directory: `cd ~` inside one must not send `cdr` back to the workspace, which rules
out direnv.

It is a variable of the gibus session (`gibus set-env`): every pane the session starts
inherits it, whatever window shows it, and it comes back with the session after a
reboot. `wt <id>` sets it as it makes the session. `gibus-open`, which the launcher
and niri's keybinds run, asks `wt tabs` for a session wt knows, so one opened that way
has its root and its members' tabs as well.

## Rebuilding a session

`wt recreate` ends the gibus session and opens it as a first `wt <id>` would. From one of
its own panes, which end with it, a `wt` that is in none of them does it.

## State

| what             | where                               |
| ---------------- | ----------------------------------- |
| session registry | `$XDG_STATE_HOME/wt/sessions.json` |
| session marker   | `<session>/.wt/session.json`       |

The registry stores only what nothing else knows: path, title, extra ticket keys.
Members and branches are read from the filesystem and git on every call, so they
cannot go stale.

The marker is what an ancestor walk finds: it is how `cdr` and wt itself answer
"which session is this?" from inside a member — including a symlinked one, whose
resolved path leads back out to the workspace.
