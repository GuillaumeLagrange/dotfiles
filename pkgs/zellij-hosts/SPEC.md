# zellij-hosts: zellij sessions on other machines

## Goal

Open, list and reattach zellij sessions on any machine reachable over SSH as easily
as local ones, from the same entry points (`zellij-attach`, the launcher's sessions
mode). A remote host needs neither these dotfiles nor zellij installed beforehand.

## Non-goals (v1)

- One zellij client showing several hosts: zellij renders on the server, so each
  remote session gets its own terminal window, as local ones already do.
- Remote omps in omp-panel, session colours inside remote zellij, moving a session
  between hosts (see Later).
- Declaring hosts in the Nix config.

## Hosts are registered at runtime

```
zellij-hosts add NAME [-- CMD...]   register; CMD defaults to `ssh NAME`
zellij-hosts rm NAME                forget (the remote sessions keep running)
zellij-hosts ls [--json]            hosts, connection state, their sessions
zellij-hosts connect NAME           open the shared connection, set the host up if needed
zellij-hosts setup NAME             (re)install zellij and push the config
```

A host is a name and a **connect command**: an argv that opens an SSH connection to
it and passes any further arguments on to `ssh`, options and remote command alike.

```
zellij-hosts add gullywash                 # ssh gullywash
zellij-hosts add x86 -- ec2-ssh x86        # ~/codspeed's ec2-ssh: resolves the IP, starts the instance
```

`ec2-ssh` already forwards everything after the instance name to `ssh`, and OpenSSH
parses options given after the destination, so both forms take the same extra
arguments. Hosts are kept in `~/.config/zellij-hosts/hosts.json` (name, argv), not
managed by home-manager.

## Connection

- **One shared connection per host.** zellij-hosts appends
  `-o ControlMaster=auto -o ControlPath=$XDG_RUNTIME_DIR/zellij-hosts/NAME.sock
  -o ControlPersist=1h -o ServerAliveInterval=15` to the connect command. The control
  path is named after the host, not derived from the address, so an EC2 instance
  whose IP changes keeps the same socket.
- **Only explicit actions connect.** `connect`, `setup` and attaching run the
  connect command: they may prompt, start a stopped instance, ask AWS for its IP.
- **Background calls never do.** Listing (the launcher, `ls`) only talks through an
  existing master (`ssh -S NAME.sock -o ControlMaster=no _ CMD`), so it never
  prompts, never starts an instance and never hangs on a dead host. A host without a
  live master shows as disconnected with the last listing it returned, kept in
  `~/.cache/zellij-hosts/NAME.json`.

## Setup on the remote host (herdr-style)

Run by `connect` when needed, by `setup` on demand, over one `/bin/sh -s` call per
step, asking before installing anything:

1. **Platform**: `uname -sm` → one of zellij's release targets (x86_64/aarch64
   Linux musl, macOS).
2. **zellij**: if the remote login shell's `zellij --version` equals the local
   version, use it with the remote's own config (gullywash, which runs these
   dotfiles). Otherwise use a managed copy: the official release tarball of the
   local version, downloaded and checked against its `.sha256sum` locally (cached in
   `~/.cache/zellij-hosts/`), streamed over SSH to
   `~/.local/share/zellij-hosts/zellij-VERSION/zellij`. Nothing on the remote
   `PATH` and none of the remote user's own config is touched.
3. **Config** (managed copy only): the local `~/.config/zellij` (config, themes,
   layouts) is streamed as a tarball to `~/.local/share/zellij-hosts/config/` and
   used with `--config-dir`; it is pushed again when its hash changes, checked on
   each connect. Keybinds that `Run` local helpers (`omp-panel`,
   `zellij-rename-current`, …) fail on such hosts in v1.

The result (platform, zellij path, config dir) is recorded per host so later calls
skip discovery; a call that finds it stale runs discovery again.

## Sessions

- A remote session is `HOST:SESSION`; a bare name stays local, so nothing existing
  changes.
- `zellij-attach HOST:SESSION` (and `--focus`) opens a terminal window titled
  `HOST:SESSION`, so niri's title matching cannot confuse two hosts' `main`, and runs
  the attach on the host through the shared connection with `-t`. The
  only-`--create`-when-no-listing-shows-it guard of `zellij-attach` runs remotely, in
  the same `/bin/sh -s` script.
- **Reconnect**: when ssh exits 255 (connection lost), the window retries with
  backoff instead of closing; the session kept running on the host, so it comes
  back where it was. Any other exit (detach, session ended) closes the window.
- Restart and delete run the same zellij commands as locally, on the host.

## Launcher

The sessions mode (Mod+\\) lists `zellij-hosts ls --json` next to the local
sessions, grouped by host; disconnected hosts show their cached sessions dimmed,
and picking one connects first. Typing `HOST:NAME` offers to create it there.

## Later

- **omp-panel**: the host's omp state files read through the shared connection;
  needs omp-panel's extension on the host.
- **Colours**: push the `session-<colour>` theme with the config, pass it at start.
- **Moving a session** (`wt ship ID HOST`): each member's branch plus a WIP commit
  of its dirty and untracked files pushed over SSH into the target's checkout,
  `wt new` there from those refs, hydrated from the target's own files, then the
  local one removed. Both directions.
