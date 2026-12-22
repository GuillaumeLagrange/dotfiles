{
  lib,
  stdenv,
  rustPlatform,
  installShellFiles,
  makeWrapper,
  coreutils,
  direnv,
  fzf,
  git,
  zellij,
  mux-name,
  zellij-sessions,
  util-linux,
  tern-terminal,
}:

let
  # wt also runs from non-interactive contexts: everything it calls goes on its PATH.
  runtimeInputs = [
    coreutils # cp --reflink, df
    direnv
    fzf
    git
    zellij
    mux-name
    zellij-sessions
  ];
in
rustPlatform.buildRustPackage {
  pname = "wt";
  version = "0.1.0";

  # With pkgs/tern-sessions, a path dependency.
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ./crates
      ./Cargo.toml
      ./Cargo.lock
      ./.config
      ../tern-sessions/src
      ../tern-sessions/Cargo.toml
    ];
  };
  cargoRoot = "wt";
  buildAndTestSubdir = "wt";
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [
    installShellFiles
    makeWrapper
  ];

  # Everything the tests drive, which fail rather than skip without it. `script`
  # gives zellij the terminal it insists on.
  useNextest = true;
  nativeCheckInputs = [
    git
    zellij
    direnv
    util-linux
  ]
  ++ lib.optionals (stdenv.hostPlatform.system == "x86_64-linux") [ tern-terminal ];
  postInstall = ''
    wrapProgram $out/bin/wt --prefix PATH : ${lib.makeBinPath runtimeInputs}
    installShellCompletion --cmd wt --zsh <(COMPLETE=zsh $out/bin/wt)
  '';

  meta = {
    description = "Feature-scoped multi-repo workspaces";
    mainProgram = "wt";
  };
}
