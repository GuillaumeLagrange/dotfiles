{
  lib,
  rustPlatform,
  installShellFiles,
  makeWrapper,
  coreutils,
  direnv,
  fzf,
  git,
  gibus,
  mux-name,
  util-linux,
}:

let
  # wt also runs from non-interactive contexts: everything it calls goes on its PATH.
  runtimeInputs = [
    coreutils # cp --reflink, df
    direnv
    fzf
    git
    gibus
    mux-name
    util-linux # setsid
  ];
in
rustPlatform.buildRustPackage {
  pname = "wt";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./crates
      ./Cargo.toml
      ./Cargo.lock
      ./.config
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [
    installShellFiles
    makeWrapper
  ];

  # Everything the tests drive, which fail rather than skip without it. Not gibus, which is no
  # package yet: its tests (tests/gibus.rs) only run from the checkout.
  useNextest = true;
  cargoTestFlags = [
    "-E"
    "!binary(gibus)"
  ];
  nativeCheckInputs = [
    git
    direnv
  ];
  postInstall = ''
    wrapProgram $out/bin/wt --prefix PATH : ${lib.makeBinPath runtimeInputs}
    installShellCompletion --cmd wt --zsh <(COMPLETE=zsh $out/bin/wt)
  '';

  meta = {
    description = "Feature-scoped multi-repo workspaces";
    mainProgram = "wt";
  };
}
