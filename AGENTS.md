# Guillaume's Dotfiles Repository

This is a comprehensive NixOS/Home Manager configuration repository for Guillaume's personal systems.

## IMPORTANT: Applying config

- Do not proactively run the Home Manager / NixOS config switch (e.g. `home-manager switch`, `sudo nixos-rebuild switch`). After making edits, just tell the user to rebuild. Only run the switch yourself if the user explicitly asks you to.

## IMPORTANT: Patching third-party software

- Ask before patching the source of software I did not write (niri, quickshell, any nixpkgs package or flake
  input), and say what the patch would be for. Prefer a solution through the program's existing interfaces,
  even a less clean one; I decide whether a patch is worth carrying.

## IMPORTANT: Visual tests of terminal rendering

- Never open a window on my desktop for a test (a `kitty` launched from a tool lands on niri and takes the
  focus). Run it in `scripts/headless-kitty` instead: `start [WxH] -- <command>`, then `shot <png>`,
  `resize <WxH>` (to test resizes), `scale <N> [WxH]` (another screen's scale) and `stop`; drive a zellij inside it with `zellij -s <session> action …`.

## IMPORTANT: Testing scripts that run under systemd / a daemon

Many things here (the quickshell bar, services) launch scripts from a **systemd unit** or a
long-running **daemon**, which run with a **minimal, locked-down `PATH`** — only the
binaries the module explicitly put there. Your interactive shell has a huge `PATH`, so a
script that works when you run it by hand can still fail in production with
`<tool>: command not found` (this has bitten `sh`, `sed`, and others repeatedly, and with
`set -euo pipefail` the script dies mid-output → the widget silently shows nothing).

**Never validate such a script using your own shell's PATH.** Test it the way the daemon
actually launches it:

1. **Reproduce under the real environment, not your shell.** Prefer running the _installed
   wrapper_ (which exports its own `PATH` internally) rather than the raw `.sh`:

   ```bash
   # Build the config's package set and run the wrapper as installed:
   HP=$(nix build --no-link --print-out-paths \
     '.#nixosConfigurations.badlands.config.home-manager.users.guillaume.home.path')
   "$HP/bin/<wrapper>"        # runs with the module's PATH, like the daemon
   ```

   To catch a _missing_ dependency, strip your PATH so only the wrapper's own PATH counts:

   ```bash
   env -i HOME="$HOME" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" \
     WAYLAND_DISPLAY="$WAYLAND_DISPLAY" NIRI_SOCKET="$NIRI_SOCKET" \
     PATH=/run/current-system/sw/bin "$HP/bin/<wrapper>"
   ```

2. **Test a daemon by launching a throwaway instance with the config's env**, not your
   shell's. For the bar, stop the unit and run the installed binary in the foreground with
   only the session variables it needs:

   ```bash
   systemctl --user stop quickshell
   env -i HOME="$HOME" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" WAYLAND_DISPLAY="$WAYLAND_DISPLAY" \
     NIRI_SOCKET="$NIRI_SOCKET" PATH=/run/current-system/sw/bin \
     "$HP/bin/qs" -c bar
   ```

3. **Always read the daemon's own logs after a change** — the failure surfaces there, not in
   your test:

   ```bash
   journalctl --user -u quickshell -e   # QML errors, script-not-found, crashes
   ```

4. **Rule of thumb:** any new external command used in a bar/service script MUST be reached
   by absolute store path or added to that script wrapper's `PATH` (e.g. the `claudeUsage`
   wrapper in `modules/desktop/quickshell/default.nix`). If you add a `sed`/`jq`/`awk`/etc. call,
   add the package in the same change.

5. **A nested compositor hijacks the session's systemd environment.** Running a headless
   `sway`/`wayland` instance to render a widget is fine, but sway imports its own
   `WAYLAND_DISPLAY` into the systemd user manager on start. Once it exits, every user
   service that restarts — `quickshell` among them — dies, because the display it is told
   to use no longer exists. Put the session's values back afterwards:

   ```bash
   systemctl --user set-environment WAYLAND_DISPLAY=wayland-1 DISPLAY=:0
   dbus-update-activation-environment --systemd WAYLAND_DISPLAY DISPLAY
   systemctl --user restart quickshell
   ```

   Recover the right values from a process the real compositor spawned
   (`tr '\0' '\n' < /proc/$(pgrep -f kitty | head -1)/environ`), not from your shell.

## Repository Structure

### Root files

- **flake.nix**: inputs, and the list of every file that defines something (see below)
- **README.md**: the machines, how to rebuild, how the repo is laid out, for humans
- **Justfile**: `just check` runs every linter and test suite in the repo (`just lint`, `just test`); `just format` rewrites every file with its language's formatter. The crates are every directory with a tracked `Cargo.lock`. `just test` is the local loop, incremental in each crate's `target/`. `just ci` is what CI's test step runs, and runs the same anywhere: `nix flake check`, where each package of `pkgs/` runs its tests in its build, with the programs they drive as `nativeCheckInputs` (a test without its program fails, never skips), and the `quickshell` check (defined by the desktop group, on granary's bar) the bar's; a check is only rebuilt, so its tests only rerun, when what it is built from changed. Plus `ai/omp`'s npm tests, the one suite that is no nix build yet, in the devshell
- **devshell.nix**: `devShells.default`, the one shell for working here and for CI, entered by `.envrc` (`use flake`) and by the workflow, force-added like the hooks' config. It holds the tools the Justfile and the hooks call (formatters, prek, nextest, nix-update), Rust (cargo, rustc, clippy, rustfmt and rust-analyzer of nixpkgs-unstable, the same `unstable.rustPlatform` the crates of `pkgs/` build with, `rust` in `pkgs/default.nix`, so tests, clippy and packages share one rustc that moves with the unstable input), and every program the tests drive: the locked zellij, `script`, jq, git, direnv, node, sway, wl-clipboard and dbus, the same the packages' builds get as `nativeCheckInputs`. A program a test needs goes in both. Also pkg-config and libxkbcommon, which guipane links
- **.pre-commit-config.yaml**: pre-commit hooks run by prek (`just hooks` installs them): each language's formatter on the staged files, then `cargo fmt` and clippy for each crate the commit touches. A hook that rewrites a file fails the commit; stage the result. Force-added: the global gitignore excludes the file name

### How the Nix code is organised

flake-parts, without import-tree: `flake.nix` imports every file that defines a flake output or a
named module, so the name of a module leads to its file. Four kinds of file, told apart by where
they sit and by their first lines:

| kind  | where                                                 | what it holds                                                                                                                                          |
| ----- | ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| host  | `hosts/<name>/default.nix`, `hosts/installer.nix`     | `flake.nixosConfigurations.<name>`: the groups, the host's own parts, and the home its user gets                                                      |
| home  | `homes/<name>.nix`                                    | `flake.modules.homeManager.<name>`: groups plus identity lines (username, prompt, zellij accent); `flake.homeConfigurations.<x>` when built standalone |
| group | `modules/<name>.nix` or `modules/<name>/default.nix` | `flake.modules.nixos.<name>` and/or `flake.modules.homeManager.<name>`: the imports of its parts, what needs `inputs`/`self`, and the group's options  |
| part  | any other `.nix` under `hosts/<x>/` or `modules/<x>/` | a plain NixOS or home-manager module, starting with `_class = "nixos";` or `_class = "homeManager";`                                                   |

Rules:

- `self.modules.<class>.<name>` is defined in `modules/<name>` or `homes/<name>.nix` and nowhere else:
  flake-parts merges every definition of a name without complaint.
- Imports point down only: host → home → group → part → `pkgs/`. Groups do not import other groups.
- Only hosts, homes and groups see `self`/`inputs`. Parts get everything through module args; whatever
  comes from an input is imported by the part's group.
- A program I wrote is a package in `pkgs/`, `pkgs.<name>` everywhere through the overlay; modules only
  configure.

| host         | NixOS groups                                            | home                                       |
| ------------ | ------------------------------------------------------- | ------------------------------------------ |
| `badlands`   | core desktop laptop secure-boot work                    | `work-laptop`                              |
| `granary`    | core desktop laptop encrypted-disk secure-boot work     | `work-laptop` + `hosts/granary/easyeffects.nix` |
| `snakewater` | core desktop encrypted-disk secure-boot                 | `personal-desktop` + `hosts/snakewater/easyeffects.nix` |
| `gullywash`  | core                                                    | `server` + blue zellij accent              |

| home               | home-manager groups                   | standalone output |
| ------------------ | ------------------------------------- | ----------------- |
| `work-laptop`      | core shell desktop work work-desktop | —                 |
| `personal-desktop` | core shell desktop                    | —                 |
| `server`           | core shell                            | `.#guillaume`     |
| `codspeed-mac`     | core shell work                       | `.#codspeed`      |
| `cloud`            | core shell work                       | `.#headless` (impure: user and system from the environment, see `scripts/bootstrap-headless.sh`) |

### Hosts (`hosts/`)

- `badlands`: work laptop
- `granary`: Framework laptop (Core Ultra series 3), work. Its own parts: `caffeine.nix` (closing the lid
  locks and blanks instead of suspending, driven from the bar's control centre), `keylightd.nix` (keyboard
  backlight), `fingerprint-led.nix` (the power button's LED blinks while fprintd waits for a finger:
  alejandroqh/framework-fingerprint-led-blink, sandboxed, writing the LED through a udev-granted group),
  `ttm-reclaim.nix` (see stall tracing below), `easyeffects.nix` (Framework's Dolby speaker tuning).
  Mod+W and Mod+Shift+W open the Work and Perso firefox profiles (`firefox.mainProfile`/`altProfile`, see
  `modules/desktop/firefox.nix`); elsewhere the last used profile and a new instance
- `snakewater`: personal gaming/dev desktop: Ryzen 7800X3D, RTX 4080 (proprietary driver, open kernel module,
  LTS kernel so the out-of-tree module builds, both from nixos-unstable for a current driver), Sunshine server (KMS capture, NVENC). Same disk layout as
  granary (`encrypted-disk`): LUKS2 partition unlocked by the TPM alone (PCR 7, secure boot through
  lanzaboote), btrfs subvolumes `root`/`nix`/`log`/`home`/`swap`. No work tooling: it imports neither the
  `work` NixOS group (1Password, Oneleet) nor the home-manager ones, so no codspeed tools, `wt`, `cdr`, omp MCP
  servers of `ai/omp/mcp.json`, `reviews` with its refresh timer, bar pill and launcher mode, 1Password
  (autostart, launcher passwords) or Slack.
  Its own part: `easyeffects.nix` (Arctis Nova Pro Wireless: headphone EQ; mic RNNoise, gate and EQ).
  niri starts Steam and Discord, through the desktop
  group's `niri.spawnAtStartup` (argument lists, appended to niri's `spawn-at-startup` lines). Steam and
  Battle.net (Proton's `steam_app_default`, which every non-Steam shortcut gets) go to workspace 3, Discord to 5
- `gullywash`: home server: ZFS (`zfs.nix`: ARC limit, scrubs, mail notifications), Docker, firewall for
  HTTP/HTTPS and WireGuard, nightly config backup, the Nix binary cache `nix-cache.gullywash.glagrange.eu`
  (`nix-cache.nix`, behind the Traefik of `~/homelab_stack`) and the self-hosted GitHub runner that runs
  the checks and then builds the hosts on every push (`github-runner.nix`, `.github/workflows/build.yml`,
  roots in `/var/lib/ci-roots`),
  Dependabot's nightly flake update PR included (`.github/dependabot.yml`).
  `hosts/gullywash/README.md` has the steps no config holds (signing key, password, runner token); keep it
  current when either changes
- `installer.nix`: the installation ISO
- `guiom_ssh.pub`: my SSH key, authorized on the hosts that run sshd

### Groups (`modules/`)

#### `core`

Every host (nix settings, my user, home-manager wiring, the overlay) and every home (identity, xdg dirs,
fonts, the stylix theme). It assumes no screen: stylix's GUI targets and dconf stay off until `desktop`
turns them on.

#### `shell`

The terminal on any machine: zsh, git, fzf, atuin, editors and language servers, tmux, and zellij with its
helpers (`zsm`, `zsk`, the rename and close keybinds' scripts, `omp-fixit`). Also:

- `ai.nix`: links the omp config of `ai/omp` into `~/.omp/agent`
- clangd user config (`~/.config/clangd/config.yaml`): `*.bpf.c`/`*.bpf.h` get the flags libbpf-cargo compiles
  them with (`--target=bpf`, `__TARGET_ARCH_*`, vmlinux.h from `libbpf/vmlinux.h`, libbpf headers)
- `self.lib.zellijAccent "<base16 slot>"`: a module that recolours zellij's accent, so a session on another
  machine is told apart

#### `desktop`

A machine I sit in front of: the greeter, niri, pipewire, bluetooth, printing, steam and gullywash's binary cache
(`nix-cache.nix`, password in a hand-written `/etc/nix/netrc`, see `hosts/gullywash/README.md`) on the NixOS
side; niri's config, the bar and its launcher, firefox, kitty, hyprlock/swayidle and the apps on the home-manager
side.

- Greeter (`greeter.nix`): greetd runs Noctalia Greeter (from `pkgs.unstable`, set up by hand: unstable's
  module needs options stable lacks). Its own compositor shows the login box on every screen at its preferred
  mode and scale, over `greeter.wallpaper` (set by the host, a `greeter-wallpaper.jpg` next to it); it opens on
  my password, with the last session (kept in `/var/lib/noctalia-greeter/sync.toml`) picked. Colours are
  stylix's. The password unlocks gnome-keyring through greetd's PAM service; fingerprint is off there.
- EasyEffects (`easyeffects.nix`): `easyeffects.autoload.<preset> = { device; profile; preset = ./file.json; }`
  installs the preset and loads it on that device and profile (`hosts/granary/easyeffects.nix`,
  `hosts/snakewater/easyeffects.nix`); any other device gets the empty `Flat` preset, on input and output.
  Unset, EasyEffects does not run.
- Display setups (`pkgs/niri-displays/displays.py`, `niri-displays`): no monitor's mode, scale or position is in
  the config. Arrange them with anything (wdisplays, `niri msg output`), then save the layout under a name from
  the control centre's Displays section (+); its cards draw each setup's monitors to scale, a click applies one,
  the × on hover deletes it. A setup records the monitors it turns on ("make model serial") and fits wherever
  those are connected, whatever else is: applying it turns the others off. The section hides the setups that do
  not fit behind a "Show N for other screens" toggle (kept across opens). Mod+M / Mod+Shift+M open the control
  centre and move a keyboard preselection over the setups that fit (from the one on screen, arrows and Tab too),
  Enter applies it. The `niri-displays` user service (`watch`) applies, at login and whenever a monitor is plugged
  or unplugged, the setup last used with exactly the connected monitors, else the one turning the most of them on;
  it leaves a layout changed by hand alone otherwise. Applying a
  setup focuses the focused output again, so the cursor follows outputs that moved; at login the top-left one
  instead of niri's first by name. Saved in `~/.local/state/niri-displays/setups.json`. What the IPC cannot set
  (the KTC's side struts) stays an `output` block in the niri config. Tests:
  `modules/desktop/quickshell/tests/tests/displays.rs`.
- sway-like numbered workspaces (`pkgs/niri-workspaces/workspaces.py`, `niri-workspaces`): none is declared in
  the config; Mod+N / Mod+Shift+N run `niri-workspaces focus|move N`, which names an empty workspace of the
  focused output N when N does not exist yet and puts it in place before switching (so niri slides to it), and
  unnames an empty one left behind so niri removes it. The `niri-workspaces` user service (`watch`) keeps them so
  for what niri's own actions do (Mod+J/K, opening a window on an unnamed workspace, hotplug), gives an output
  showing an unnamed workspace (at niri's start, or once its last one moved to another output) the lowest free
  number, sorts each output's numbers, and sends windows to the workspace `niri.assignWorkspace` gives their app
  id (`--assign`; Signal/Spotify to 5 everywhere, hosts add theirs), and keeps floating windows matching a
  `--sticky=APP_ID_REGEX=TITLE_REGEX` on the workspace their screen shows, there even when their workspace moves
  to another screen (only the scratchpad changes their screen), and at the aspect ratio they opened
  with (a PiP's is its video's, so its window rule sets no size), the side resized last kept; any resize (Mod+R,
  the mouse, the ratio's) keeps the distance to the screen corner they were nearest, 0.3s after events stop so
  it does not fight a drag (Firefox's
  Picture-in-Picture; niri has no sticky windows, niri#932, nor aspect ratios). An i3-like scratchpad:
  Mod+Shift+. (or Mod+Shift+`) floats the focused window and hides it on the workspace `stash` (never in the
  bar; the watcher leaves it when it gets focus), Mod+. (or Mod+`) hides the scratchpad windows on the focused
  workspace, else brings the next one there, hidden or shown on another screen, as far from the same screen
  corner as where it was last seen; sticky windows are in it too, brought without focus. Membership and where
  each window was hidden from are in `$XDG_RUNTIME_DIR/niri-scratchpad.json`. It talks to niri's socket by
  id: `niri msg` reads a name like "1" as an index. Tests: `modules/desktop/quickshell/tests/tests/workspaces.rs`.
- quickshell status bar (`modules/desktop/quickshell/`) — see `modules/desktop/quickshell/AGENTS.md`.
- launcher (`launcher.nix`, `pkgs/launcher/`, the bar's `popups/Launcher.qml`): a centered picker drawn by
  the bar over a daemon (the `launcher` user service, config in `~/.config/launcher/config.json`) that holds
  the sources, fzf-style matching (nucleo) and the clipboard history; see `pkgs/launcher/AGENTS.md`. Mod+D
  apps, Mod+S/Mod+Shift+D windows, Mod+V clipboard, Mod+E emoji, Mod+O Firefox tabs then bookmarks, Mod+G
  passwords (behind a PIN kept in the Secret Service, chosen on first use and asked again 5 minutes after the
  panel left the mode; Proton Pass through `pass-cli`, which needs one `pass-cli login`; 1Password through
  `op` on work hosts, listed only while `op` is let in without a prompt, else an "Unlock 1Password" row
  prompts), Mod+\ zellij sessions (zsm's picker: Enter focuses the session's window or opens one, Alt+Enter a
  new window, Ctrl+R restarts, Shift+Delete deletes, Alt+C picks its colour, an unknown name creates),
  Mod+Shift+O files, Mod+Escape
  power (sleep, hibernate, reboot, power off; Mod+Shift+Escape is niri's shortcut-inhibit toggle), and on work
  hosts Mod+Shift+\ PRs. In the panel, `/name ` or `/short ` switches mode, Ctrl+N/Ctrl+P move, Ctrl+K lists
  the row's actions. Firefox's tabs come from the TabCtl extension, installed in every profile by policy, and
  its native host (`pkgs/tabctl/`), over D-Bus.
- zellij session colours (`zellij-sessions.nix`, `pkgs/zellij-sessions/`): each session gets a colour of the
  palette there (16: stylix's hues but aqua, too close to green as a dot, plus blues, violets and darker or
  lighter shades it lacks), set and changed from omp-panel's side pane, never declared. It
  shows as the session's zellij accent (a `session-<colour>` theme: stylix's with `zellijAccent`'s three
  slots recoloured), as a border on its terminal windows (window rules in `~/.local/state/zellij-sessions/niri.kdl`,
  an optional `include` at the end of niri's config), and as a dot on the bar's strip blocks and workspace map.
  The registry (`~/.local/state/zellij-sessions/sessions.json`: name, colour, folded, in display order) is the
  only state; the rest is derived from it on every change. zellij only takes a theme when its server starts,
  so a session is started on a config of its own (`zellij-sessions config NAME`: zellij's config plus its
  `theme`), which `zellij-attach`, wt and `reviews open` pass with `--config`; zellij live-reloads that file, so a
  recolour reaches a running session. Sessions started before have no such config: they get theirs once
  restarted, and their windows' border and dot meanwhile.
- `commands.nix`: the commands the desktop's parts share (lock, screenshot and screen recording, the terminal,
  calls into the bar). Not a module: parts `import` it.

#### `work`

CodSpeed. `work` (any machine I work from, terminal or not): codspeed tools and aliases, `wt`, `reviews` and
its refresh timer, the `cdr`/`WORKSPACE_ROOT` zsh snippet, the omp MCP servers of `ai/omp/mcp.json`.
`work-desktop`: Slack, dbeaver, kcachegrind, the mac-mini ssh entry, and `work.enable` for niri's PR binding,
the launcher's PR mode and 1Password items, 1Password autostart and the bar's PR pill. Its NixOS side:
1Password and Oneleet.

#### `laptop`, `encrypted-disk`, `secure-boot`

Lid, battery and fingerprint reader (with the sudo PAM rules); the TPM-unlocked LUKS + btrfs swapfile layout
of granary and snakewater; lanzaboote.

#### `stall-tracing`

Imported by no host since the ttm fix below; add `self.modules.nixos.stall-tracing` to a host to record again.
For stutters with no known trigger: `niri-stall.service` runs `niri-stall.bt` (bpftrace) and logs each niri
event-loop iteration over 30 ms, split into on CPU / blocked / waiting for a CPU, with the kernel stack of the
longest block, niri's direct reclaim/compaction, who held the locks it waited on and what they did, and sampled
on-CPU stacks; every 5 s of reclaim, who woke kswapd at which order, the xe GPU buffer shrinker,
evictions/rebinds and buddyinfo (see the script's header); plus an hourly histogram of all iterations. `below`
records cgroup/process memory, swap, PSI and IO every 5s for 14 days (`below replay -t <time>`). Mod+Ctrl+S
logs a felt stutter with the PSI of the moment. `journalctl -t niri-stall -t stutter` shows both. What it found
on granary: on fragmented memory, xe's 2 MB GPU allocations wake kswapd, whose xe shrinker evicts every app's
GPU buffers; restoring them holds the buffer locks niri composites with. `hosts/granary/ttm-reclaim.nix` builds
a patched `ttm.ko` out of tree whose `max_reclaim_order` parameter, set to 0 on the kernel command line, stops
such allocations from reclaiming; writing 10 to `/sys/module/ttm/parameters/max_reclaim_order` restores
upstream behaviour live.

### Programs (`pkgs/`)

One directory each, with its `package.nix`; `pkgs/default.nix` is the overlay that makes each `pkgs.<name>`,
and exposes them as `.#<name>`. It also builds niri from its main branch, the `niri-src` input pinned to a
commit, for the spawn fix of niri-wm/niri#2463 (26.04 spawns through a short-lived helper whose exit kills
bwrap `--die-with-parent` apps such as Steam): moving the pin means rebasing the patches and refreshing the
override's `cargoHash`. It patches niri, one patch per feature in `niri/` (hot-corner delay and
barrier, middle click closing a window in the overview, the `WindowPreview` IPC request behind the bar's
workspace map, app icons and titles on the overview's tiles, the `EmbedWindow` IPC request behind guipane's
embedded panes; a new feature gets its own file) and adds `pkgs.unstable`, whose
quickshell (the bar's) is patched to take virtual sinks and sources, such as EasyEffects' source, for
devices (`quickshell/virtual-devices.patch`), and whose zellij (every consumer's, through `zellij-unwrapped`)
is patched to draw kitty graphics unicode placeholders (`U=1`, snacks.nvim's inline images) from upstream
zellij-org/zellij#5878 (`zellij/unicode-placeholders.patch`; drop it once a release ships it).

- `wt/`: feature-scoped multi-repo workspaces (see its README). Installed by the `work` group.
- `omp-panel/`: the floating picker (zellij normal-mode `a`, or niri `Mod+A`/`Mod+BackSpace` in its own
  floating kitty window, app-id `omp-panel`) over every omp in every zellij session, fed by
  `ai/omp/extensions/omp-panel.ts`. On the left, one tree: every live session (its colour dot, the rollup of
  its omps), its omps under it. `J`/`K` reorder the selected row's session, space folds it (its omps leave the
  list, Tab skips them; `h`/`l` fold, unfold and move between a session and its omps), `c`/`C` cycle its
  colour (`zellij-sessions`' registry, shared with niri and the bar). Enter on an omp jumps to it, on a
  session opens it. Per omp: state and time in it, title, tab, the running tool while working, else the start
  of its last reply. On the right, framed in the session's colour, the selected omp's conversation (on a
  session, its first omp's), read from the tail of its session file along the current branch (tool runs
  folded into one line), opened on the last question, with cwd and git branch/ahead/behind/dirty above, model,
  context % and whether a client shows it below; `^u`/`^d` scroll back. `s` switches between the tree and one
  list by priority (kept in `~/.local/state/omp-panel/sort`), Tab goes to the next blocked/done one (layout
  borrowed from herdr's sidebar). `omp-panel panes` (normal-mode `z`) lists every
  pane of every session with the command in its foreground, read from /proc (the pane's process carries
  `ZELLIJ_SESSION_NAME`/`ZELLIJ_PANE_ID`, its terminal's foreground group is what runs), filtered as you type
- `reviews/`: ratatui picker over PRs, in three tabs (Tab switches): open ones awaiting my review, those
  I reviewed updated in the last 14 days, merged/closed included, and my own open ones (three concurrent
  `gh api graphql` searches). PRs not updated in 60 days are hidden until `a` shows them; a stack shows whole
  as long as one member is fresh (`stacks::stale`).
  Each PR carries the Linear issues linked to it (`src/linear.rs`): one `linear api` request per list asks
  `attachmentsForURL` for every PR URL, the link Linear's GitHub integration records, so it holds whatever the
  branch is named. Linear failing or absent leaves them out. The picker shows their identifiers by state, the
  issues in the description pane, `i` opens them; the bar's cards show them too, and both filters match them.
  The description pane renders GitHub markdown itself (`src/markdown.rs`: tables, alerts, task lists, the
  HTML of templates) with images drawn inline; uploads are fetched through the signed URLs of the PR's
  `bodyHTML`. List, avatars and images cached in `~/.cache/reviews/`; the `reviews-refresh` user timer
  (`modules/work/review.nix`) runs `reviews --refresh` every 5 minutes while the graphical session is up, so
  the list opens fresh. The bar's PR pill (left of Claude) shows what `reviews --json` prints: every tab from
  that cache, laid out with their stacks as the picker shows them, with and without the stale ones, so the CLI
  is the bar's only source. The pill counts the requested ones; clicking it or Mod+" lists the tabs (the last
  picked one and the "Show N stale" toggle are kept across opens; typing filters, Tab cycles the tabs, Up/Down
  or Ctrl+P/Ctrl+N move, Left/Right reach the PR's Linear issues, Enter picks). It opens with no PR selected,
  unless the focused window's zellij tab (`review-tab` in `modules/desktop/quickshell/default.nix`) is a review
  tab `<repo>#<number>` one of the tabs lists: that tab and PR are selected. The panel's refresh button runs
  `reviews --refresh`, its terminal button opens the picker in a terminal, right-clicking a PR opens it on
  GitHub (the picker's Shift+Enter), clicking one of its Linear issues opens that in the browser, and clicking
  a PR runs `reviews open --pr URL` (`reviews open --mine URL BRANCH` in My PRs) without a terminal, as if it
  were picked; so does Enter in the launcher's PR mode (niri `Mod+Shift+\`). `zellij-attach --focus` (also the
  launcher's sessions Enter) focuses the window showing the session or opens one. `reviews open`
  (`src/open.rs`, also what the picker runs on a pick) opens a PR to review in a tab
  `<repo>#<number>` of the `reviews` zellij session, whose wt session I create (`wt add` the repo there when it
  is still a symlink or missing from the mirror; run without a terminal, failures are notifications), checks
  the PR out and opens diffy (closing the tab of another PR of the same repo, after the new one exists so the
  session never empties). One of mine opens on the repo's tab of the wt session whose worktree has its branch
  checked out (`wt tabs` lays out the members' tabs first); else on the repo's tab of the main checkout's
  session (`wt main`, root `wt main --path`), checking the branch out there unless it has uncommitted changes
  (a submodule merely at another commit does not count: `git submodule update` follows the checkout). Then it
  attaches to the session, focuses the window showing it, or switches to it from inside zellij. Its zellij
  actions go through wt-core's race handling (`pkgs/wt/crates/core/src/zellij.rs`).
  `tests/review.rs` drives `reviews open` headless against real git, wt and zellij, in a fixture with its own
  `XDG_RUNTIME_DIR`, stubbing `zellij-attach`, `notify-send` and `gh`, in the package's build (wt from
  `WT_BIN`, the package; locally built from `pkgs/wt/`).
- `launcher/`: the launcher's daemon (see the desktop group above and its AGENTS.md)
- `tabctl/`: TabCtl's CLI and native messaging host (slastra/tabctl), which the launcher's browser mode reads
- `guipane/`: `guipane [--cage] [--no-keyboard] [--scale S] [--fps N] COMMAND...` runs a GUI app as a zellij pane, two ways.
  **Embedded** (the default when niri answers the `EmbedWindow` request): the app is a normal niri client
  that niri draws inside the terminal window over the pane (`niri/embed-window.patch`, `src/embed.rs` in
  niri): it leaves the layout, is clipped to the pane's rectangle, moves and animates with the terminal
  window, gets pointer input over the rectangle and the keyboard while the terminal is focused and it
  has the focus within it (see the keyboard below), and is parked
  (alive, not drawn) when the terminal window closes, until guipane embeds it in the next window showing
  the session. No copies: niri composites the app's own buffers, at the screen's refresh rate. guipane
  spawns the app, holds the pane (alternate screen, focus reports) and every 200 ms sends niri, by the
  app's pid, the pane's rectangle in logical pixels (zellij's `list-panes`/`list-tabs` cells, the pane's
  cell size over the output scale, kitty's cell grid centered in the window), whether it shows (its tab
  active, not suppressed, collapsed or behind a fullscreen or floating pane) and whether zellij focuses it.
  The terminal window is the one niri titles after the session (`SESSION` or `SESSION | …`, zellij's
  title), the focused one if several. The keyboard works as over a terminal program: the app gets it when
  zellij focuses its pane (moving there, its tab shown again) or on a click inside it (zellij then focuses
  the pane), never on a resize or a move; the keys zellij binds in locked mode, read from its config
  (`src/zellij_keys.rs`: `locked`, `shared`, `shared_among`/`shared_except` naming locked, zellij's
  defaults unless `clear-defaults`), still go to zellij: niri sends them to the terminal and gives it
  the keyboard back (`parent_keys`). Keys zellij writes the pane meanwhile (it was locked and focused
  the pane, the app not yet having the keyboard) are typed into the app through a virtual keyboard once
  it has it, so none is lost after Alt+= or Alt+f. `--no-keyboard` (a preview): never the keyboard,
  clicks only send it pointer input. **Cage** (`--cage`, or another compositor): the app gets its own headless cage (`WLR_BACKENDS=headless`, XWayland included),
  whose output guipane sizes to the pane in pixels (wlr-output-management, the pane's `ws_xpixel`) at the
  scale of `--scale`, `$GUIPANE_SCALE` or niri's focused output. It captures the output (wlr-screencopy
  `copy_with_damage`, at most `--fps`, 30 by default) and draws it with the kitty graphics protocol as tiles
  of 24x6 cells, sending only the damaged ones as files in /dev/shm (`t=t`, named with zellij's
  `tty-graphics-protocol` marker so zellij reads and deletes them). The pane's input goes back through
  wlr-virtual-pointer and virtual-keyboard: SGR mouse (cell precision: zellij forwards no pixel mouse),
  kitty-protocol keys on a US keymap that gets a keycode for any character it lacks (é, emoji), and
  bracketed paste typed out. The app exits, the pane closes; closing the pane kills cage. Not bridged: the
  clipboard (cage has no data-control), the pointer's shape. A browser needs its own instance (Firefox
  `--new-instance --profile DIR`), or it opens the window in the running one. `GUIPANE_DEBUG=1` logs input, each
  frame's size and damage, and frame rates to `$XDG_RUNTIME_DIR/guipane-PID/log`. A frame not of the pane's size
  (captured before a resize reached the output) is skipped, and the first one of the right size repaints every tile.
  Unit tests cover input decoding, keymaps, tiles and the pane's placement; niri's own tests
  (`src/tests/embed.rs` in the patch) the embedding. Both paths were checked by hand in kitty + zellij
  under a headless sway, the embedded one through a nested niri (`niri -c` with an `output "winit"` at
  scale 1.6), driven by wtype and a virtual pointer inside it
- `tspane/`: draws the Tern Surface Protocol (https://docs.stencil.so/tern/protocol/index.html) with kitty
  graphics, on the GPU, through zellij. `tspane COMMAND` wraps a program that speaks it: its text passes
  through untouched. The GPU opens before the program starts, as omp waits 250 ms for an answer. On desktops
  zsh's `omp` is a function that runs it so (`modules/desktop/omp.zsh`, `command omp` for the text UI), which
  the omps nvim opens go through too; fixit's stay in text. `tspane --embed ID` draws for a host that lays the cells out itself, which
  nvim does (`nvim/lua/surface.lua`). A page is an image per row of cells, told apart by its pixels: a row
  scrolled or seen before is not sent again, so the page scrolls by whole rows; that is what keeps zellij and
  kitty able to follow in fullscreen, so check a change to it with `nvim/tests/scroll_bench.py`, which counts
  the pictures the screen shows (frames sent say nothing of that). Without a GPU it leaves the program to its
  own text UI. Style: `~/.config/tspane/style.css`, in stylix's colours (`modules/desktop/tspane.nix`).
  `TSPANE_LOG=FILE` logs events and frame times.
  It is a crate of Tern's workspace, whose libraries lay out and draw: the package copies it into the
  pinned `tern-src` input as `app/tspane`, with `tern.patch` (a `render_damage` in its renderer, and the crate
  in its lockfile), and builds with the nightly Tern pins, from the `rust-overlay` input (nixpkgs' rustc lacks
  what it uses). So it has no lockfile here and `just`'s crate loops skip it; to work on it, apply the patch to
  a Tern checkout, copy the crate there and use cargo. `tests/render.rs` checks the pixels it draws, in the
  package's build with mesa's software driver (`TSPANE_SOFTWARE=1` allows it).
- `mdpane/`: `mdpane URL`, a bare WebKitGTK 6 view (no browser around it; the page's console to stdout,
  `MDPANE_INSPECTOR=1` for the inspector), and in `share/mdpane` the page that renders the markdown nvim
  streams to it (`web/`: markdown-it and mermaid 11 pinned from npm in `package.nix`). The nvim side is
  `nvim/lua/mdpane` (see the Neovim section). The page renders Linear's syntax too (`+++ Title`/`>>> Title`
  collapsibles, `<issue …/>` and `<user …/>` mentions), replaces only the top-level blocks an edit changed
  (diagrams keep their SVG, cached by source; one that does not parse keeps its last drawing, dimmed),
  marks the block under nvim's cursor and keeps it at the cursor's height in the editor window; a click
  moves nvim's cursor to the line at that height, a click on a diagram opens it at its own size over
  the pane. Diagrams that do not parse come back to nvim as diagnostics on their line. Styled from
  `~/.config/mdpane/theme.css` when present, else gruvbox-material defaults (`web/mdpane.css`). Checked
  by hand in a headless sway (`mdpane` on a headless nvim's page, grim) and end to end in the nested niri
- `niri-state/`: the niri IPC tap the bar reads its layout model from (see its AGENTS.md)
- `niri-workspaces/`, `niri-displays/`: see the desktop group above
- `zellij-attach/`, `mux-name/`: attach to a zellij session by name, and name a tab after a directory; shared
  by the shell and work groups and by `reviews`, `wt`, `omp-panel` and the launcher. `zellij-attach --focus`
  run without a terminal (the launcher, the bar) opens the session in a new tiled `zellij-session` window
- zellij's CLI (0.46) races with itself. Every `zellij action` first probes the running sessions' sockets to
  find its target, and that check can fail on a live session (`There is no active session!` / `Session '…'
  not found`, nothing sent); `list-sessions` can leave a live session out. Whenever a pane or tab closes, the
  server tells every connected client its action is done, and the CLI takes that for its own answer: a query
  can print nothing, a mutation can return before it took effect. And the server waits a hard-coded 1s for
  an action, then exits 2 with `Action … did not complete within 1s, its outcome is unknown` (`Timeout
  listing tabs|panes` for those two): the action is not cancelled, so on a loaded machine (CI) any action can
  say so. Anything scripting zellij retries a not-found action, retries a query until its answer parses or
  for as long as it times out, takes a timed-out mutation as sent (never resends it), confirms an absence
  over several listings, and waits for a mutation's effect (`run`/`query`/`act` in
  `pkgs/wt/crates/core/src/zellij.rs` (also behind `reviews open`), `pkgs/omp-panel/src/zellij.rs`, and the
  tests' own helpers). No wait has a fixed deadline: it ends on an outcome (the state reached, the session or
  the client process gone), and in tests a state that never comes is nextest's `terminate-after`, with
  `waiting for …` as the last line of output. Counted retries are only for zellij's races, never for time.
  `zellij attach --create` on a session it wrongly thinks gone starts a second server for it (on 0.45 that
  one took the name over; 0.46 locks the socket it would bind), so `zellij-attach` only passes `--create` for
  a session no listing shows; `switch-session` reconnects that way inside zellij, out of reach: omp-panel's
  switch test runs again when `beta` was replaced or the client dropped. Every fixture SIGKILLs (zellij
  catches SIGTERM) the servers under its directory when dropped, and on creation those of fixtures whose
  `.fixture` marker is gone: an orphaned server re-creates its directories, and a test nextest killed never
  dropped its fixture
- `cargo-tools/`: Rust CLIs nixpkgs lacks, which would otherwise be `cargo install`ed: one `<name>.nix` each
  (today only `linear`, schpet's linear-cli), listed in the overlay as `pkgs.cargoTools.<name>` and exposed as
  `.#<name>`. `just bump [NAME [VERSION]]` runs nix-update on them: latest release (crates.io or GitHub) and
  both hashes. Tools nixpkgs has are taken from `pkgs.unstable` instead.

### Neovim Configuration (`nvim/`)

Standalone Neovim configuration with:

- `vim.pack` plugin manager (locked in `nvim-pack-lock.json`, `:PackClean` removes dropped plugins)
- LSP and completion setup
- Lua-based configuration
- AI integrations
- Tmux integration
- `nvim/plugin/diffy.lua`: loads diffy, the diff viewer and review plugin (replaces diffview), from its own
  private repo `GuillaumeLagrange/diffy` checked out at `~/projects/diffy`. Usage, code and tests live there.
  It adds diffy's `debug_state()` to `:Fixit` snapshots while a diffy session is open, and `:Diffy feedback`
  sends through `:Fixit`. A review submitted to GitHub (`User DiffyReviewSubmitted`) starts the
  `reviews-refresh` user service, so the bar's PR pill and the picker drop it without waiting for the timer.
- Markdown (`nvim/plugin/markdown.lua`): render-markdown, rendered in every mode, no virtual line ever
  added or removed by the cursor (`code.border = 'thin'`, no heading borders). `nvim/lua/md_reveal.lua`
  reveals markup per element, as Typora does: only the inline element under the cursor shows its
  markers (markdown_inline's highlights query conceals through a `reveal-conceal!` directive that skips
  it), a line's marker (bullet, checkbox, `##`) only while typing inside it, a code block its fences
  while the cursor is anywhere in it, inline code's backticks in place of its padding (`inline_pad = 1`)
  so they shift nothing. Tables are padded grids, wrapped to the window; outside insert mode they stay
  rendered under the cursor; on a wrapped row (drawn as virtual lines over its concealed line) the row
  is highlighted with a cursor of its own on the character under nvim's (the terminal cursor is
  hidden, since nvim draws it on the line above). A click on a wrapped row, which nvim would put on the
  line after the table, is matched against the screen and lands on the character clicked (a global
  `<LeftMouse>` mapping, plain click elsewhere). It wraps render-markdown's `Updater:hide` and
  `display` and its table's `wrapped_row`, and writes its per-buffer config, all internals, so a
  plugin update can break it.
  `nvim/lua/md_lists.lua`: Enter and `o` continue a list (open `[ ]` box, next number), Enter on an
  empty item ends it, `<leader>x` toggles the task box.
  `<leader>up` toggles the rendered pane (`nvim/lua/mdpane`): nvim serves the page and its assets on a
  free localhost port (vim.uv) and streams the current markdown buffer (on change, debounced 25 ms) and
  its cursor (line, and its height in the window) over server-sent events; it opens `guipane --no-keyboard
  mdpane URL` in a zellij pane to the right and keeps the focus on nvim. Other plugins add, through buffer
  variables: `mdpane_heading` (a title above the text), `mdpane_comments` (threads shown as cards beside
  the text they quote, or dots when the pane is narrow), `mdpane_sections` (sections the outline shows as
  missing), and `require('mdpane').headers[host]` (a header nvim adds when fetching that host's images).
  Images and mermaid blocks render in the buffer through snacks.nvim's image module (mmdc from
  `mermaid-cli`), which `plugin/snacks.lua` tells that zellij draws kitty graphics. Images are inline when
  the session's zellij answers OK to a kitty query with `U=1` (the patched one, once the session runs on
  it), else a float shows the image under the cursor. Linear's uploads are downloaded once with
  `linear auth token` into `~/.cache/nvim/linear-uploads/` (`nvim/lua/linear_uploads.lua`, snacks'
  `resolve`). A mermaid block shows its diagram in place of its source, cursor in it or not
  (`nvim/lua/md_diagrams.lua` patches snacks' inline conceal; `<leader>ug` toggles the buffer's
  diagrams and their source), rendered at 3x with the DPI
  stamped to match; `plugin/snacks.lua` reaches snacks' private `commands` table for that and fits
  images to the text width; a snacks update can break both, and it warns when the table moved.
  `nvim/lua/md_zoom.lua`: `K` or `<leader>v` shows the image or diagram nearest the cursor in a float over the
  whole editor; `+`/`-` zoom, `hjkl` pan, `0` refits, `o` opens the
  system viewer. Each view is a crop (cached in `~/.cache/nvim/md_zoom/`) stamped 1 DPI so snacks
  enlarges it, shown in a new buffer through a new hard link: snacks never reloads a path it showed.
  `nvim/lua/md_linear.lua`: Linear's `>>> Title` … `>>>` sections render as fold headers, folded at
  open, `za` on the header toggles them (it wraps the treesitter foldexpr).
  `nvim/lua/md_nav.lua`: `<leader>so` picks a section (fuzzy on the heading path, previewed in place).
  `nvim/lua/md_diagrams.lua`: saving `diagrams/<name>.after.json`
  redraws `<name>.png` with write-spec's `save-projection.sh` and `projections` (`pkgs/projections`).
  It also polls every PNG shown and, when one changes on disk, drops snacks' image and size caches,
  keyed by path.
- Markdown page (`nvim/lua/mdview.lua`, drawn by `tspane`): `<leader>mp` opens the buffer as a page beside
  the source, `<leader>mr` in place of it. The page is a float over an ordinary window on the same buffer
  (`nvim/lua/surface.lua`), which keeps the keys: in it, the block under the cursor shows its source and a caret,
  so every motion, mapping and undo works there; from the source window that block is marked. Clicks go to
  their place in the source, a drag selects and copies the page's text, a click on a diagram or image shows it
  over the editor (wheel or `+`/`-` zoom, drag or `hjkl` pan, `q` leaves). While a page is open the source is
  plain, without render-markdown or snacks' images (`vim.g.mdview_keep_source` keeps them).
  nvim has no event for a change of the cell's size in pixels (a window moved to a screen of another scale), so
  `surface.lua` polls it; drawing at a stale size makes zellij rescale every image.
  Tests in `nvim/tests/`: `run.lua` (logic), `screen.sh` (nvim, zellij and kitty in a headless sway, checked on
  screenshots); `just test-nvim` runs both, and so does the `mdview` flake check.
- Specs (`nvim/lua/spec`): a spec is the description of a Linear issue. `:Spec COD-123` writes it to
  `~/.local/state/nvim/specs/COD-123.md` (with `.base`, the version pulled), opens it with the pane, its
  unresolved review threads as diagnostics on the text they quote and cards in the pane, the issue's
  title above, Linear's uploads fetched with the API key (`linear auth token`), and the outline flagging
  the required sections of write-spec's `references/spec.md` that are missing. `:SpecPush` pushes with
  `linear issue update --description-file`, unless Linear changed since the pull: then it merges
  (`git merge-file`, conflict markers if both sides changed the same lines) and asks for another push;
  after a push the buffer takes Linear's version, which rewrites the markdown it stores (`*` bullets).
  `:SpecPull` merges Linear's changes and comments in, `:SpecWeb` opens the issue in Linear itself in a
  pane (`guipane mdpane URL`, logged in once). `<leader>fd` / `:Specs` (`spec/picker.lua`) lists the
  spec folders of every work session (`~/codspeed/sessions/*/specs/<slug>/`, laid out as the omp skill
  `spec-desk` says) by the title of their `spec.md` front matter, with desk.md's open `## ❓` and `## ⚠️`
  counts; Enter opens desk.md, Ctrl+E spec.md, Ctrl+O notes.md (zellij takes most Alt keys), all three
  loaded as buffers. Spec keymaps stay lowercase.
- `:Fixit [text]` (`nvim/lua/fixit/`): hands what should change to an omp, with a snapshot of the nvim taken
  when it ran (keys typed, cmdline history, messages, windows, config and cwd repo state, `add_context`
  providers under `extra`) written to `~/.local/state/nvim/fixit/`. Without text, a float takes it. The omp
  side is editor-agnostic: `omp-fixit [-s SESSION] [-c FILE] NAME DIR PROMPT` (`modules/shell/omp-fixit.sh`)
  starts `omp --auto-approve` in its own tab of the background zellij session `fixit` (attach to watch, or
  pick it in omp-panel); `ai/omp/extensions/fixit.ts` titles the omp session after NAME, and makes fixit
  omps in the same git repo take turns: tools only run while the omp holds the repo's flock
  (`~/.local/state/omp-fixit/locks/`), taken on its turn's first tool call and released when the turn ends; a
  blocked omp calls `fixit_lock` to wait.

## Commands Reference

```bash
# Apply the NixOS configuration of this machine
nh os switch                 # or: sudo nixos-rebuild switch --flake .#<hostname>

# Apply a standalone home (guillaume, codspeed, headless)
home-manager switch --flake .#<name>

# Build installation ISO
nix build .#nixosConfigurations.guiom-nixos-installation.config.system.build.isoImage
```

### ZFS Operations

ZFS tools are installed system-wide on gullywash. Common commands:

```bash
# Check pool status
zpool status

# List snapshots
zfs list -t snapshot

# Create snapshot
zfs snapshot <dataset>@<snapshot-name>

# Destroy snapshot
zfs destroy <dataset>@<snapshot-name>
```

## Security Features

- SSH key-based authentication only
- Fail2ban intrusion detection
- Firewall configuration
- GPG agent enabled
- No root password authentication

## Development Environment

- Docker containerization
- Nix development shells
- Comprehensive editor setup (Neovim)
- Git configuration and tools
