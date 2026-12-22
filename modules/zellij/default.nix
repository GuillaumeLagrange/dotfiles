# zellij: the multiplexer of a machine without a screen, reached over ssh. Where there is a
# screen, Tern takes its place (modules/desktop/tern).
{ lib, ... }:
{
  # zellij's config, its session scripts (`zsm`, `zsk`) and omp-panel.
  flake.modules.homeManager.zellij = {
    imports = [ ./zellij.nix ];
  };

  # A module recolouring zellij's accent to a stylix base16 colour, so a session on
  # another machine stands out: `self.lib.zellijAccent "base0D"`.
  flake.lib.zellijAccent =
    base:
    { config, ... }:
    let
      accent = config.lib.stylix.colors.withHashtag.${base};
    in
    {
      programs.zellij.themes.stylix.themes.default = {
        ribbon_selected.background = lib.mkForce accent;
        frame_selected.base = lib.mkForce accent;
        table_title.base = lib.mkForce accent;
      };
    };
}
