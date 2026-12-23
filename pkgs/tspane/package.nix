# Draws the Tern Surface Protocol with kitty graphics: over a program's zellij pane, or for a host
# such as nvim (nvim/lua/surface.lua). A crate of Tern's workspace, whose libraries lay the documents
# out and draw them, so it builds from Tern's source and with the nightly that pins.
{
  lib,
  makeRustPlatform,
  rust-bin,
  tern-src,
  pkg-config,
  cmake,
  python3,
  fontconfig,
  freetype,
  zstd,
  oniguruma,
  libglvnd,
  mesa,
  hack-font,
  makeFontsConf,
  util-linux,
}:

let
  toolchain = rust-bin.fromRustupToolchain {
    channel = (lib.importTOML "${tern-src}/rust-toolchain.toml").toolchain.channel;
    profile = "minimal";
  };
  rustPlatform = makeRustPlatform {
    cargo = toolchain;
    rustc = toolchain;
  };
in
rustPlatform.buildRustPackage {
  pname = "tspane";
  version = "0.1.0";
  src = tern-src;
  # `Renderer::render_damage`, which reads back what a frame changed, and the crate in the lockfile.
  cargoPatches = [ ./tern.patch ];
  postPatch = ''
    cp -r ${
      lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./src
          ./tests
          ./Cargo.toml
        ];
      }
    } app/tspane
    chmod -R u+w app/tspane
  '';
  cargoHash = "sha256-ItI45RP+SCW4ExCdHtoR3QemdhlImCTh+1un2Kom560=";
  buildAndTestSubdir = "app/tspane";

  nativeBuildInputs = [
    pkg-config
    cmake
    python3
  ];
  # script, which gives a test a terminal
  nativeCheckInputs = [ util-linux ];
  dontUseCmakeConfigure = true;
  buildInputs = [
    fontconfig
    freetype
    zstd
    oniguruma
  ];

  # The tests look at the pixels, which mesa's software driver draws here.
  preCheck = ''
    export TSPANE_SOFTWARE=1 HOME=$TMPDIR
    export LD_LIBRARY_PATH=${
      lib.makeLibraryPath [
        libglvnd
        fontconfig
      ]
    }
    export __EGL_VENDOR_LIBRARY_DIRS=${mesa}/share/glvnd/egl_vendor.d
    export LIBGL_DRIVERS_PATH=${mesa}/lib/dri LIBGL_ALWAYS_SOFTWARE=1
    export FONTCONFIG_FILE=${makeFontsConf { fontDirectories = [ hack-font ]; }}
  '';

  # Opened by name at run time.
  postFixup = ''
    patchelf --add-rpath ${
      lib.makeLibraryPath [
        libglvnd
        fontconfig
      ]
    } $out/bin/tspane
  '';

  meta.mainProgram = "tspane";
}
