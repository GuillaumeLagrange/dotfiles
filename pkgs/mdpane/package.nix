# A bare web view, plus the page that renders the markdown nvim streams to it (nvim/lua/mdpane).
{
  lib,
  rustPlatform,
  fetchurl,
  pkg-config,
  wrapGAppsHook4,
  gtk4,
  glib-networking,
  webkitgtk_6_0,
}:

let
  npm =
    name: version: hash:
    fetchurl {
      url = "https://registry.npmjs.org/${name}/-/${name}-${version}.tgz";
      inherit hash;
    };
  markdown-it = npm "markdown-it" "15.1.0" "sha256-eIQ9XenLj5bVfFRP5zfsmwvejdk4nHwZZr3WH9fPrcM=";
  mermaid = npm "mermaid" "11.12.2" "sha256-xKsYQGOLFzUTUJDGZzguicw1O0a1Z2FRSj0KioCWODI=";
in
rustPlatform.buildRustPackage {
  pname = "mdpane";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./src
      ./web
      ./Cargo.toml
      ./Cargo.lock
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    wrapGAppsHook4
  ];
  buildInputs = [
    gtk4
    glib-networking
    webkitgtk_6_0
  ];

  postInstall = ''
    share=$out/share/mdpane
    mkdir -p $share/vendor
    cp web/* $share/
    tar -xzf ${markdown-it} -O package/dist/browser/markdown-it.umd.min.js > $share/vendor/markdown-it.umd.min.js
    tar -xzf ${mermaid} -O package/dist/mermaid.min.js > $share/vendor/mermaid.min.js
  '';

  meta.mainProgram = "mdpane";
}
