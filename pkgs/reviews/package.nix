# The PR picker, and `reviews open`, which opens a PR in gibus. The bar reads it
# through `reviews --json`.
{
  lib,
  rustPlatform,
  makeWrapper,
  gh,
  curl,
  cargoTools,
  gibus,
  mux-name,
  git,
  wt,
  util-linux,
  libnotify,
}:

rustPlatform.buildRustPackage {
  pname = "reviews";
  version = "0.1.0";
  # wt-core is a path dependency.
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ./src
      ./tests
      ./Cargo.toml
      ./Cargo.lock
      ./.config
      ../wt/crates
      ../wt/Cargo.toml
    ];
  };
  cargoRoot = "pkgs/reviews";
  buildAndTestSubdir = "pkgs/reviews";
  cargoLock.lockFile = ./Cargo.lock;

  # Not tests/review.rs, which drives `reviews open` with a real gibus: that is no package yet.
  useNextest = true;
  cargoTestFlags = [
    "-E"
    "!binary(review)"
  ];

  nativeBuildInputs = [ makeWrapper ];

  postInstall = ''
    wrapProgram $out/bin/reviews --prefix PATH : ${
      lib.makeBinPath [
        gh
        curl
        cargoTools.linear
        gibus
        mux-name
        git
        wt
        util-linux # setsid
        libnotify
      ]
    }
  '';

  meta.mainProgram = "reviews";
}
