# desktop: a machine with a screen.
{
  inputs,
  self,
  lib,
  ...
}:
{
  # The tests of the bar, on granary's (see quickshell/AGENTS.md), and of nvim's markdown page.
  perSystem =
    { pkgs, ... }:
    {
      checks.quickshell = pkgs.callPackage ./quickshell/tests/check.nix {
        inherit (pkgs.unstable) rustPlatform;
        testEnv = self.nixosConfigurations.granary.config.home-manager.users.guillaume.quickshellTestEnv;
      };
      # nvim's markdown page, drawn by tspane.
      checks.mdview = pkgs.callPackage ../../nvim/tests/check.nix {
        inherit (pkgs.unstable) neovim-unwrapped zellij;
      };
    };

  # The graphical session: the greeter, niri, pipewire, bluetooth, printing, locale
  # and keyboard layout, plus what every such machine runs (steam, distrobox, zram),
  # and gullywash's binary cache.
  flake.modules.nixos.desktop = {
    imports = [
      inputs.stylix.nixosModules.stylix
      ./greeter.nix
      ./nixos.nix
      ./nix-cache.nix
    ];

    options.greeter.wallpaper = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "Image behind the login prompt, on every screen.";
    };
  };

  # The session's config and apps: niri, the quickshell bar and its launcher, lock and idle,
  # browsers, terminals.
  flake.modules.homeManager.desktop = {
    imports = [
      ./apps.nix
      ./audio.nix
      ./easyeffects.nix
      ./firefox.nix
      ./gibus.nix
      ./launcher.nix
      ./lock.nix
      ./niri.nix
      ./quickshell
      ./tspane.nix
      ./zellij-sessions.nix
    ];

    # Set by `work-desktop`. niri's and the bar's configs are generated text, so
    # their work bits are switched on from here rather than added from outside.
    options.work.enable = lib.mkEnableOption "the work bits of niri and the bar";
    options.niri.spawnAtStartup = lib.mkOption {
      type = lib.types.listOf (lib.types.listOf lib.types.str);
      default = [ ];
      description = "Extra commands niri runs at startup, as argument lists.";
    };
    options.niri.assignWorkspace = lib.mkOption {
      type = lib.types.attrsOf lib.types.ints.positive;
      default = { };
      description = "Numbered workspace that new windows go to, by app id regex (`niri-workspaces watch --assign`).";
    };
  };
}
