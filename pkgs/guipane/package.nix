# Runs a GUI app inside a zellij pane: drawn by niri over the pane (embed-window.patch), else in
# its own headless cage drawn with the kitty graphics protocol. See src/main.rs.
{
  lib,
  rustPlatform,
  pkg-config,
  makeWrapper,
  libxkbcommon,
  cage,
  zellij,
}:

rustPlatform.buildRustPackage {
  pname = "guipane";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./src
      ./Cargo.toml
      ./Cargo.lock
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;
  useNextest = true;

  nativeBuildInputs = [
    pkg-config
    makeWrapper
  ];
  buildInputs = [ libxkbcommon ];
  postInstall = ''
    wrapProgram $out/bin/guipane --prefix PATH : ${
      lib.makeBinPath [
        cage
        zellij
      ]
    }
  '';

  meta.mainProgram = "guipane";
}
