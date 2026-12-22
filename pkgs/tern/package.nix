# Tern, the terminal (stencil-hq/tern), from its release build: building it needs a pinned
# nightly and its assets fetched apart. `pkgs.tern` is nixpkgs' PostgreSQL migration tool.
{
  lib,
  stdenv,
  fetchurl,
  autoPatchelfHook,
  copyDesktopItems,
  makeDesktopItem,
  libGL,
  libpulseaudio,
  libxcb,
  libxkbcommon,
  pam,
  vulkan-loader,
  wayland,
  webkitgtk_4_1,
}:

let
  icon = fetchurl {
    url = "https://raw.githubusercontent.com/stencil-hq/tern/5803524/app/tern/assets/icon/png/tern-512.png";
    hash = "sha256-vTXF31CyMA9br2yNALaonrxTClJWZBXXdPZwXt+3Cp8=";
  };
in
stdenv.mkDerivation (finalAttrs: {
  pname = "tern-terminal";
  version = "1.0.1";

  # The hash is the one in the release's signed tern-build-manifest.txt.
  src = fetchurl {
    url = "https://dl.stencil.so/builds/tern/20261220-234644-5803524/Tern-${finalAttrs.version}-linux-x86_64.tar.gz";
    sha256 = "a9f4557a71b31d804125197492a7bf7c884b9b7b59ec417e95fae371815fdb71";
  };

  nativeBuildInputs = [
    autoPatchelfHook
    copyDesktopItems
  ];
  buildInputs = [ stdenv.cc.cc.lib ];
  # Opened at run time. In the rpath rather than LD_LIBRARY_PATH, which panes would inherit.
  runtimeDependencies = [
    libGL
    libpulseaudio
    libxcb
    libxkbcommon
    pam
    vulkan-loader
    wayland
    webkitgtk_4_1
  ];
  dontStrip = true;

  installPhase = ''
    runHook preInstall
    install -Dm755 tern $out/bin/tern
    install -Dm644 LICENSE THIRD-PARTY-NOTICES.txt -t $out/share/doc/tern
    install -Dm644 ${icon} $out/share/icons/hicolor/512x512/apps/so.stencil.tern.png
    runHook postInstall
  '';

  desktopItems = [
    (makeDesktopItem {
      name = "so.stencil.tern";
      desktopName = "Tern";
      genericName = "Terminal";
      icon = "so.stencil.tern";
      exec = "tern";
      categories = [
        "System"
        "TerminalEmulator"
      ];
      startupWMClass = "so.stencil.tern";
    })
  ];

  meta = {
    description = "Multiplexing terminal with a native UI";
    homepage = "https://stencil.so/tern";
    license = lib.licenses.mit;
    platforms = [ "x86_64-linux" ];
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
    mainProgram = "tern";
  };
})
