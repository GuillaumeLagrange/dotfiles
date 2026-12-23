# gibus (pkgs/gibus) and its config: zellij's keybinds, in the terminal's colours and font.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  c = config.lib.stylix.colors.withHashtag;
  inherit (config.stylix) fonts opacity;
in
{
  _class = "homeManager";

  home.packages = [ pkgs.gibus ];

  # Its app id, for the launcher and the bar's icon.
  xdg.desktopEntries."eu.glagrange.gibus" = {
    name = "gibus";
    icon = "kitty";
    exec = lib.getExe' pkgs.gibus "gibus-open";
    categories = [ "TerminalEmulator" ];
  };

  xdg.configFile."gibus/config.kdl".text = ''
    font "${fonts.monospace.name}"
    font-size ${toString fonts.sizes.terminal}
    opacity ${toString opacity.terminal}
    colors {
        foreground "${c.base05}"
        background "${c.base00}"
        cursor "${c.base05}"
        selection "${c.base03}"
        accent "${c.base0E}"
        palette ${
          builtins.concatStringsSep " " (
            map (slot: ''"${slot}"'') (
              with c;
              [
                base00
                base08
                base0B
                base0A
                base0D
                base0E
                base0C
                base05
                base02
                base08
                base0B
                base0A
                base0D
                base0E
                base0C
                base07
              ]
            )
          )
        }
    }

    ${builtins.readFile ./gibus.kdl}
  '';
}
