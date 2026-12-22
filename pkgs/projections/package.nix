# GitHub Next's Projections CLI, which draws the diagrams of CodSpeed specs. Its release binary is
# static. Bump: change the version, then the hash to what `nix store prefetch-file` prints for the
# asset, after checking the release's attestation as its docs/agents/install.md says.
{ stdenvNoCC, fetchurl }:

stdenvNoCC.mkDerivation (finalAttrs: {
  pname = "projections";
  version = "0.11.0";
  src = fetchurl {
    url = "https://github.com/githubnext/projections/releases/download/v${finalAttrs.version}/gh-projections-linux-amd64";
    hash = "sha256-Usn+qa2wBLCdJhowtBmaxgCZSK5qCGBLmhVxRBJQTws=";
  };
  dontUnpack = true;
  installPhase = ''
    install -Dm755 $src $out/bin/projections
  '';
  meta = {
    mainProgram = "projections";
    platforms = [ "x86_64-linux" ];
  };
})
