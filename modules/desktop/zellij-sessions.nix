# Each zellij session gets a colour of the theme (pkgs/zellij-sessions): its zellij
# accent, its terminals' border in niri, its dot in the bar and in omp-panel. The
# palette is here; which session has which colour is set from omp-panel.
{
  pkgs,
  lib,
  config,
  ...
}:
let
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
  stylixTheme = config.programs.zellij.themes.stylix.themes.default;
in
{
  _class = "homeManager";

  home.packages = [ pkgs.zellij-sessions ];

  xdg.configFile."zellij-sessions/palette.json".text = builtins.toJSON palette;

  # stylix's theme with the accent of `self.lib.zellijAccent` in the session's colour.
  programs.zellij.themes = lib.listToAttrs (
    map (
      swatch:
      lib.nameValuePair "session-${swatch.name}" {
        themes."session-${swatch.name}" = lib.recursiveUpdate stylixTheme {
          ribbon_selected.background = swatch.color;
          frame_selected.base = swatch.color;
          table_title.base = swatch.color;
        };
      }
    ) palette
  );
}
