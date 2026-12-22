# Named Tern sessions, each a Tern of its own, with their colours. See src/lib.rs.
{
  lib,
  stdenv,
  rustPlatform,
  makeWrapper,
  mux-name,
  tern-terminal,
  zsh,
}:

rustPlatform.buildRustPackage {
  pname = "tern-sessions";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./src
      ./tests
      ./Cargo.toml
      ./Cargo.lock
      ./.config
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ makeWrapper ];
  # tests/sessions.rs drives a real Tern, where there is one (its `cfg`).
  useNextest = true;
  nativeCheckInputs = lib.optionals (stdenv.hostPlatform.system == "x86_64-linux") [
    tern-terminal
    zsh
  ];

  # Tern itself comes from config.json. wt and niri are the session's.
  postInstall = ''
    wrapProgram $out/bin/tern-sessions --prefix PATH : ${lib.makeBinPath [ mux-name ]}
  '';

  meta.mainProgram = "tern-sessions";
}
