# gibus (private repo GuillaumeLagrange/gibus), run from its checkout for now: `cargo build
# --release` there is all an update takes. With `gibus-open [--new] [SESSION]`, which focuses the
# window showing a session or opens one, in the session's colour (zellij-sessions).
{
  symlinkJoin,
  writeShellApplication,
  coreutils,
  jq,
  niri,
  zellij-sessions,
}:

let
  gibus = writeShellApplication {
    name = "gibus";
    text = ''
      gibus="$HOME/projects/gibus/target/release/gibus"
      if [[ ! -x "$gibus" ]]; then
        echo "gibus: not built, run cargo build --release in ~/projects/gibus" >&2
        exit 1
      fi
      exec "$gibus" "$@"
    '';
  };
  gibus-open = writeShellApplication {
    name = "gibus-open";
    runtimeInputs = [
      coreutils
      gibus
      jq
      niri
      zellij-sessions
    ];
    text = builtins.readFile ./gibus-open.sh;
  };
in
symlinkJoin {
  name = "gibus";
  paths = [
    gibus
    gibus-open
  ];
  meta.mainProgram = "gibus";
}
