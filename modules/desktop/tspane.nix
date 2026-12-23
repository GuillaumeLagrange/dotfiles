# tspane (pkgs/tspane) in the desktop's colours and fonts: the markdown page of nvim/lua/mdview.lua,
# and omp, which the shell runs through it (omp.zsh).
{
  config,
  lib,
  pkgs,
  ...
}:
let
  c = config.lib.stylix.colors.withHashtag;
  mono = config.stylix.fonts.monospace.name;
  # The text colour, seen through: `name` at each opacity (two hex digits).
  veils =
    name: lib.concatImapStringsSep "\n" (i: alpha: "  --${name}${toString i}: ${c.base05}${alpha};");
in
{
  _class = "homeManager";

  home.packages = [ pkgs.tspane ];

  programs.zsh.initContent = builtins.readFile ./omp.zsh;

  xdg.configFile."tspane/style.css".text = ''
    :root {
      --bg-1: ${c.base00};
      --bg-2: ${c.base00};
      --bg-3: ${c.base00};
      --bg-4: ${c.base01};
      --bg-5: ${c.base02};
      --bg-6: ${c.base01};
    ${veils "fill-" [
      "0a"
      "14"
      "1f"
      "2e"
    ]}
    ${veils "l" [
      "1a"
      "24"
      "33"
      "4d"
    ]}
      --t1: ${c.base05};
      --t2: ${c.base04};
      --t3: ${c.base04};
      --t4: ${c.base03};
      --a1: ${c.base0C};
      --a2: ${c.base0D};
      --accent: ${c.base0D};
      --accent-ink: ${c.base0D};
      --live: ${c.base0E};
      --ok: ${c.base0B};
      --ok-ink: ${c.base0B};
      --warn: ${c.base0A};
      --warn-ink: ${c.base0A};
      --bad: ${c.base08};
      --mono: "${mono}", monospace;
      --tv-font: "${mono}", monospace;
      /* Diagrams: lines that show on this background. */
      --fig-border: ${c.base04};
      --fig-muted: ${c.base04};
    }

    /* nvim's markdown page, sized as one rather than as a terminal. */
    .sf-region[data-surface="mdview"].sf-region.sf-region .sf-md .md {
      line-height: 20px;
      h1 { font-size: 22px; line-height: 28px; font-weight: 650; margin: 18px 0 2px; }
      h2 { font-size: 19px; line-height: 25px; font-weight: 650; margin: 16px 0 2px; }
      h3 { font-size: 16px; line-height: 22px; font-weight: 650; margin: 10px 0 0; }
      h4 { font-size: 14px; line-height: 20px; font-weight: 650; margin: 6px 0 0; color: var(--t2); }
    }
    .sf-region[data-surface="mdview"].sf-region.sf-region .sf-section-head .sf-md .md :is(h1, h2, h3, h4, p) {
      font-size: 14px;
      line-height: 20px;
      margin: 0;
      color: var(--t1);
    }
  '';
}
