# The programs this repo builds, and the overlay that makes each `pkgs.<name>` in
# every host and home. `nix build .#<name>` builds one.
{ inputs, self, ... }:
{
  flake.overlays.default =
    final: prev:
    let
      # The Rust of the devshell, where the crates' tests and clippy run.
      rust = { inherit (final.unstable) rustPlatform; };
    in
    {
      unstable = import inputs.nixpkgs-unstable {
        inherit (final.stdenv.hostPlatform) system;
        config.allowUnfree = true;
        overlays = [
          inputs.quickshell.overlays.default
          # Virtual sinks and sources are devices too: see virtual-devices.patch. The
          # package is a wrapper copying `unwrapped`, so the copy is pointed at the patched build.
          (_: qs: {
            quickshell =
              let
                unwrapped = qs.quickshell.unwrapped.overrideAttrs (old: {
                  patches = (old.patches or [ ]) ++ [ ./quickshell/virtual-devices.patch ];
                });
              in
              qs.quickshell.overrideAttrs (old: {
                installPhase = ''
                  mkdir -p $out
                  cp -r ${unwrapped}/* $out
                '';
                passthru = old.passthru // {
                  inherit unwrapped;
                };
              });
          })
          # kitty graphics unicode placeholders (U=1), for snacks.nvim's inline images: see
          # zellij/unicode-placeholders.patch. `zellij` is a symlinkJoin of `zellij-unwrapped`.
          (_: up: {
            zellij-unwrapped = up.zellij-unwrapped.overrideAttrs (old: {
              patches = (old.patches or [ ]) ++ [ ./zellij/unicode-placeholders.patch ];
            });
          })
        ];
      };

      # niri's main (the `niri-src` input) for its spawn fix: niri 26.04 spawns through a
      # short-lived helper whose exit kills bwrap --die-with-parent apps like Steam (niri-wm/niri#2463).
      # One patch per feature, in the order they apply.
      niri = prev.niri.overrideAttrs (old: {
        version = "26.04-unstable-${builtins.substring 0 8 inputs.niri-src.lastModifiedDate}";
        src = inputs.niri-src;
        cargoHash = "sha256-al1roOd4uqpldF7vlPK9BO2KUZ7xvMpq1VMsr88cM0k=";
        env = old.env // {
          NIRI_BUILD_COMMIT = builtins.substring 0 8 inputs.niri-src.rev;
        };
        # versionCheckHook looks for `version` in `niri --version`, which says 26.04 on main.
        doInstallCheck = false;
        patches = (old.patches or [ ]) ++ [
          ./niri/hot-corner-delay.patch # hot-corners { delay-ms }
          ./niri/hot-corner-barrier.patch # hot-corners { barrier; barrier-corners }
          ./niri/overview-middle-click-close.patch # middle click closes a window in the overview
          ./niri/window-preview.patch # `WindowPreview` IPC request, for the bar's workspace map
          ./niri/overview-labels.patch # app icon and title on each tile in the overview
          ./niri/embed-window.patch # `EmbedWindow` IPC request: GUI apps drawn in terminal panes (guipane)
        ];
      });

      # Rust CLIs nixpkgs lacks. `just bump` moves them to their latest release.
      cargoTools.linear = final.callPackage ./cargo-tools/linear.nix { };

      guipane = final.callPackage ./guipane/package.nix (rust // { zellij = final.unstable.zellij; });
      mdpane = final.callPackage ./mdpane/package.nix rust;
      launcher = final.callPackage ./launcher/package.nix (rust // { zellij = final.unstable.zellij; });
      mux-name = final.callPackage ./mux-name/package.nix { };
      niri-displays = final.callPackage ./niri-displays/package.nix { };
      niri-state = final.callPackage ./niri-state/package.nix rust;
      niri-workspaces = final.callPackage ./niri-workspaces/package.nix { };
      omp-panel = final.callPackage ./omp-panel/package.nix (rust // { zellij = final.unstable.zellij; });
      projections = final.callPackage ./projections/package.nix { };
      reviews = final.callPackage ./reviews/package.nix (rust // { zellij = final.unstable.zellij; });
      # The native messaging host of the TabCtl extension, through which the launcher lists tabs.
      tabctl = final.callPackage ./tabctl/package.nix { };
      tspane = final.callPackage ./tspane/package.nix {
        inherit (inputs) tern-src;
        rust-bin = inputs.rust-overlay.lib.mkRustBin { } final;
      };
      wt = final.callPackage ./wt/package.nix (rust // { zellij = final.unstable.zellij; });
      zellij-attach = final.callPackage ./zellij-attach/package.nix { zellij = final.unstable.zellij; };
      zellij-sessions = final.callPackage ./zellij-sessions/package.nix (
        rust // { zellij = final.unstable.zellij; }
      );
    };

  perSystem =
    {
      system,
      pkgs,
      self',
      ...
    }:
    {
      _module.args.pkgs = import inputs.nixpkgs {
        inherit system;
        config.allowUnfree = true;
        overlays = [ self.overlays.default ];
      };

      packages = {
        inherit (pkgs)
          guipane
          launcher
          mdpane
          mux-name
          niri-displays
          niri-state
          niri-workspaces
          omp-panel
          projections
          reviews
          tabctl
          tspane
          wt
          zellij-attach
          zellij-sessions
          ;
        inherit (pkgs.cargoTools) linear;
      };

      # The packages run their tests in their builds.
      checks = self'.packages;
    };
}
