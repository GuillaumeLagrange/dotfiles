# The markdown page's tests as a check: its logic, then the whole chain in a headless sway, drawn by
# mesa's software driver. Not a module: the desktop group calls it.
{
  lib,
  runCommand,
  neovim-unwrapped,
  zellij,
  tspane,
  kitty,
  sway-unwrapped,
  grim,
  imagemagick,
  util-linux,
  libglvnd,
  mesa,
  hack-font,
  makeFontsConf,
}:

let
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ./.
      ../lua/mdview.lua
      ../plugin/gibus.lua
      ../lua/surface.lua
      ../lua/surface_marks.lua
      ../../scripts/headless-kitty
    ];
  };
in
runCommand "mdview-tests"
  {
    nativeBuildInputs = [
      neovim-unwrapped
      zellij
      tspane
      kitty
      sway-unwrapped
      grim
      imagemagick
      # setsid
      util-linux
    ];
    env = {
      TSPANE_SOFTWARE = 1;
      WLR_RENDERER = "pixman";
      LIBGL_ALWAYS_SOFTWARE = 1;
      LD_LIBRARY_PATH = lib.makeLibraryPath [ libglvnd ];
      LIBGL_DRIVERS_PATH = "${mesa}/lib/dri";
      __EGL_VENDOR_LIBRARY_DIRS = "${mesa}/share/glvnd/egl_vendor.d";
      FONTCONFIG_FILE = makeFontsConf { fontDirectories = [ hack-font ]; };
    };
  }
  ''
    export HOME=$TMPDIR XDG_RUNTIME_DIR=$TMPDIR/run
    mkdir -m 700 $XDG_RUNTIME_DIR
    cp -r ${src} src && chmod -R u+w src && patchShebangs src
    nvim --headless -u NONE -l src/nvim/tests/run.lua
    src/nvim/tests/screen.sh
    touch $out
  ''
