# Tern, the terminal and multiplexer: its settings, its theme, the plugin behind the binds
# it has no command for, and tern-sessions, which gives each session a Tern of its own.
{
  pkgs,
  lib,
  config,
  ...
}:
let
  commands = import ../commands.nix { inherit pkgs lib config; };
  colors = config.lib.stylix.colors.withHashtag;
  swatch = name: color: { inherit name color; };
  # The theme's hues, then hues it lacks (blues, violets) at its chroma, and darker
  # or lighter shades of its own. Each at least ΔE 0.065 (OKLab) from every other;
  # aqua stays out, 0.051 from green. New sessions get them in this order.
  palette = [
    (swatch "red" colors.base08)
    (swatch "yellow" colors.base0A)
    (swatch "green" colors.base0B)
    (swatch "blue" colors.base0D)
    (swatch "purple" colors.base0E)
    (swatch "sky" "#6aa3dd")
    (swatch "violet" "#8e7fc9")
    (swatch "ice" "#82cfe1")
    (swatch "forest" "#579766")
    (swatch "magenta" "#b5689d")
    (swatch "lilac" "#ccb5e8")
    (swatch "orange" colors.base09)
    (swatch "bronze" "#9e824c")
    (swatch "sand" colors.base05)
    (swatch "rust" colors.base0F)
    (swatch "rose" "#e2b3b5")
  ];

  plugin = pkgs.runCommand "tern-plugin-dotfiles" { } ''
    cp -r ${./plugin} $out
    chmod -R +w $out
    substituteInPlace $out/window.luau \
      --replace-fail '@launcher@' ${pkgs.writeShellScript "toggle-launcher" ''exec ${commands.quickshellIpc} launcher toggle "$1"''} \
      --replace-fail '@muxName@' ${lib.getExe pkgs.mux-name} \
      --replace-fail '@xdgOpen@' ${pkgs.xdg-utils}/bin/xdg-open
  '';

  # stylix's ANSI order for terminals.
  ansi = with colors; [
    base00
    base08
    base0B
    base0A
    base0D
    base0E
    base0C
    base05
    base03
    base08
    base0B
    base0A
    base0D
    base0E
    base0C
    base07
  ];
in
{
  _class = "homeManager";

  home.packages = [
    pkgs.tern-terminal
    pkgs.tern-sessions
    pkgs.mux-name
  ];

  xdg.configFile = {
    "tern-sessions/config.json".text = builtins.toJSON {
      tern = lib.getExe pkgs.tern-terminal;
      inherit palette;
    };
    # Out of the store: Tern's settings page writes it.
    "tern/settings.json".source =
      config.lib.file.mkOutOfStoreSymlink "${config.home.homeDirectory}/dotfiles/modules/desktop/tern/settings.json";
    "tern/plugins/dotfiles".source = plugin;
    # tern-sessions adds each session's colour as the accent.
    "tern/themes/dark-session.css".text = ''
      @import "dark-gruvbox";

      :root {
        color-scheme: dark;
        --tv-bg: ${colors.base00};
        --tv-fg: ${colors.base05};
        --tv-cur: ${colors.base05};
        --tv-cur-ink: ${colors.base00};
        --accent: ${colors.base0D};
      ${lib.concatStrings (lib.imap0 (i: color: "  --ansi${toString i}: ${color};\n") ansi)}}
    '';
  };

  # The bar only watches the registry if it exists when it starts. Colours picked under
  # zellij carry over.
  home.activation.ternSessionsRegistry =
    lib.hm.dag.entryBetween [ "reloadSystemd" ] [ "writeBoundary" ]
      ''
        registry=${lib.escapeShellArg config.xdg.stateHome}/tern-sessions/sessions.json
        old=${lib.escapeShellArg config.xdg.stateHome}/zellij-sessions/sessions.json
        if [[ ! -e $registry ]]; then
          run mkdir -p "$(dirname "$registry")"
          if [[ -e $old ]]; then
            run cp "$old" "$registry"
          else
            run ${pkgs.writeShellScript "empty-registry" ''echo '{"sessions":[]}' > "$1"''} "$registry"
          fi
        fi
      '';

  # What asks for a terminal gets a plain one.
  xdg.desktopEntries.tern-terminal = {
    name = "Terminal";
    icon = "so.stencil.tern";
    exec = "${lib.getExe pkgs.tern-sessions} terminal";
    categories = [
      "System"
      "TerminalEmulator"
    ];
    settings.X-TerminalArgExec = "-e";
  };
  xdg.terminal-exec = {
    enable = true;
    settings.default = [ "tern-terminal.desktop" ];
  };
}
