{
  pkgs,
  config,
  lib,
  ...
}:
let
  commands = import ../commands.nix { inherit pkgs lib config; };
  quickshell = pkgs.unstable.quickshell;

  # Glyphs are built from codepoints so the QML sources stay ASCII.
  hex4 = n: lib.fixedWidthString 4 "0" (lib.toHexString n);
  glyph =
    hexcp:
    let
      cp = lib.fromHexString hexcp;
      c = cp - 65536;
    in
    if cp < 65536 then
      builtins.fromJSON ''"\u${hex4 cp}"''
    else
      builtins.fromJSON ''"\u${hex4 (55296 + c / 1024)}\u${hex4 (56320 + lib.mod c 1024)}"'';

  niriState = pkgs.niri-state;
  niriWorkspaces = pkgs.niri-workspaces;
  niriDisplays = pkgs.niri-displays;
  reviews = pkgs.reviews;

  claudeUsage = pkgs.writeShellScriptBin "claude-usage-qs" ''
    export PATH="${lib.makeBinPath [ pkgs.jq ]}:$PATH"
    exec ${pkgs.bash}/bin/bash ${../bar-scripts/claude-usage.sh} "$@"
  '';

  reviewTab = pkgs.writeShellScript "review-tab" ''
    title=$(${pkgs.niri}/bin/niri msg --json focused-window |
      ${pkgs.jq}/bin/jq -r 'select(.app_id == "eu.glagrange.gibus") | .title')
    session=''${title%% | *}
    [ -n "$session" ] || exit 0
    ${pkgs.gibus}/bin/gibus list --json 2>/dev/null |
      ${pkgs.jq}/bin/jq -r --arg s "$session" '.[] | select(.name == $s) | .tabs[] | select(.shown) | .name'
  '';

  btPair = pkgs.writers.writePython3Bin "bt-pair" {
    libraries = [ pkgs.python3Packages.dbus-fast ];
    flakeIgnore = [
      "E501"
      "F722"
      "F821"
    ];
  } (builtins.readFile ./bt-pair.py);

  trayContextMenu = pkgs.writeShellApplication {
    name = "tray-context-menu";
    runtimeInputs = [
      pkgs.systemd
      pkgs.jq
    ];
    text = ''
      id=$1 x=$2 y=$3
      items=$(busctl --user --json=short get-property org.kde.StatusNotifierWatcher /StatusNotifierWatcher \
        org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems | jq -r '.data[]')
      while IFS= read -r item; do
        service=''${item%%/*} path=/''${item#*/}
        got=$(busctl --user --json=short get-property "$service" "$path" org.kde.StatusNotifierItem Id 2>/dev/null | jq -r .data) || continue
        if [ "$got" = "$id" ]; then
          exec busctl --user call "$service" "$path" org.kde.StatusNotifierItem ContextMenu ii "$x" "$y"
        fi
      done <<<"$items"
      echo "tray-context-menu: no tray item $id" >&2
      exit 1
    '';
  };

  # The ink boxes Qt's tightBoundingRect gets wrong, in em fractions.
  inkTable =
    pkgs.runCommand "glyph-ink.json" { nativeBuildInputs = [ pkgs.python3Packages.fonttools ]; }
      ''
        python3 - <<'EOF' > $out
        import json
        from fontTools.ttLib import TTFont
        from fontTools.pens.boundsPen import BoundsPen

        font = TTFont("${pkgs.nerd-fonts.hack}/share/fonts/truetype/NerdFonts/Hack/HackNerdFontPropo-Regular.ttf")
        upem = font["head"].unitsPerEm
        glyphs = font.getGlyphSet()
        ink = {}
        for cp, name in font.getBestCmap().items():
            pen = BoundsPen(glyphs)
            glyphs[name].draw(pen)
            if not pen.bounds:
                continue
            _, y0, _, y1 = pen.bounds
            if y0 > 0 or y1 < 0:
                ink["%x" % cp] = [round(y0 / upem, 4), round(y1 / upem, 4)]
        print(json.dumps(ink, separators=(",", ":")))
        EOF
      '';

  glyphs = {
    calendar = glyph "F00F0";
    clockAlt = glyph "F0954";
    disk = glyph "F02CA";
    cpu = glyph "F035B";
    ram = glyph "F061A";
    claude = glyph "F0721";
    pullRequest = glyph "F04C2";
    refresh = glyph "F0450";
    terminal = glyph "F018D";
    stack = glyph "F0328";
    controls = glyph "F1542";
    volLow = glyph "F027";
    volHigh = glyph "F028";
    volMuted = glyph "EEE8";
    mic = glyph "F036C";
    micMuted = glyph "F036D";
    batHigh = glyph "F12A3";
    batMedium = glyph "F12A2";
    batLow = glyph "F12A1";
    batCharging = glyph "F0084";
    wifi1 = glyph "F091F";
    wifi2 = glyph "F0922";
    wifi3 = glyph "F0925";
    wifi4 = glyph "F0928";
    wifiNone = glyph "F092F";
    wifiOff = glyph "F092D";
    ethernet = glyph "F0200";
    ethernetOff = glyph "F0202";
    vpn = glyph "F0582";
    lock = glyph "F033E";
    search = glyph "F0349";
    down = glyph "F0045";
    up = glyph "F005D";
    expandUp = glyph "F0143";
    bluetooth = glyph "F00AF";
    bluetoothOff = glyph "F00B2";
    bluetoothOn = glyph "F00B1";
    headphones = glyph "F02CB";
    headphonesBt = glyph "F0970";
    headset = glyph "F02CE";
    earbuds = glyph "F184F";
    speaker = glyph "F04C3";
    speakerBt = glyph "F09A2";
    mouse = glyph "F037D";
    keyboard = glyph "F030C";
    phone = glyph "F011C";
    watch = glyph "F0589";
    gamepad = glyph "F0297";
    device = glyph "F0625";
    idle = glyph "F06E";
    caffeine = glyph "F0176";
    bell = glyph "F009A";
    dnd = glyph "F1F6";
    saver = glyph "F0F86";
    balanced = glyph "F0F85";
    performance = glyph "F04C5";
    play = glyph "F04B";
    pause = glyph "F04C";
    prev = glyph "F048";
    next = glyph "F051";
    spotify = glyph "F1BC";
    firefox = glyph "F269";
    chrome = glyph "F268";
    movie = glyph "F0381";
    music = glyph "F001";
    check = glyph "F00C";
    dot = glyph "F111";
    submenu = glyph "F0DA";
    more = glyph "F01D8";
    pin = glyph "F0403";
    apps = glyph "F003B";
    plus = glyph "F0415";
    close = glyph "F0156";
    # The launcher's modes (`glyph` in the daemon's hello) and its status line.
    windows = glyph "F05B2";
    emoji = glyph "F01F5";
    clipboard = glyph "F014C";
    browser = glyph "F059F";
    passwords = glyph "F0306";
    sessions = glyph "F04E9";
    reviews = glyph "F04C2";
    files = glyph "F024B";
    power = glyph "F0425";
    sleep = glyph "F04B2";
    hibernate = glyph "F0717";
    logout = glyph "F0343";
    restart = glyph "F0709";
    loading = glyph "F0772";
    info = glyph "F02FD";
    alert = glyph "F05D6";
    larrow = builtins.fromJSON ''"\u2039"'';
    rarrow = builtins.fromJSON ''"\u203a"'';
  };

  configQml = pkgs.writeText "Config.qml" ''
    pragma Singleton
    // Generated by modules/desktop/quickshell/default.nix.
    import Quickshell

    Singleton {
        readonly property string niriState: "${niriState}/bin/niri-state"
        readonly property string niri: "${pkgs.niri}/bin/niri"
        readonly property string niriWorkspaces: "${niriWorkspaces}/bin/niri-workspaces"
        readonly property string niriDisplays: "${niriDisplays}/bin/niri-displays"
        // Arranges the monitors a display setup is saved from.
        readonly property var wdisplays: ["${pkgs.niri}/bin/niri", "msg", "action", "spawn", "--", "${pkgs.wdisplays}/bin/wdisplays"]
        readonly property string claudeUsage: "${claudeUsage}/bin/claude-usage-qs"
        readonly property string btPair: "${btPair}/bin/bt-pair"
        readonly property string trayContextMenu: "${trayContextMenu}/bin/tray-context-menu"
        readonly property string screenrecord: ${builtins.toJSON commands.screenrecordScreen}
        // The reviews picker in a terminal, spawned through niri so it runs in the session's
        // environment; a pick opens in that window.
        readonly property var review: ${
          builtins.toJSON (
            [
              "${pkgs.niri}/bin/niri"
              "msg"
              "action"
              "spawn"
              "--"
            ]
            ++ lib.splitString " " commands.terminal
            ++ [
              "-e"
              "zsh"
              "-i"
              "-c"
              "reviews"
            ]
          )
        }
        // A PR's URL is appended: no picker, so no terminal; `reviews open` opens or focuses the view.
        readonly property var reviewPr: ["${pkgs.niri}/bin/niri", "msg", "action", "spawn", "--", "reviews", "open", "--pr"]
        // One of my PRs: its URL and branch are appended; it opens in the session holding the branch.
        readonly property var reviewMine: ["${pkgs.niri}/bin/niri", "msg", "action", "spawn", "--", "reviews", "open", "--mine"]
        // A URL is appended; through niri so the browser gets the session's environment.
        readonly property var openUrl: ["${pkgs.niri}/bin/niri", "msg", "action", "spawn", "--", "${pkgs.xdg-utils}/bin/xdg-open"]
        // An app from the start menu: its command is appended. Through niri, like the
        // bindings, so it gets the session's environment and not the bar's.
        readonly property var launch: ["${pkgs.niri}/bin/niri", "msg", "action", "spawn", "--"]
        // Prefixes an app that asks for a terminal, then one with a working directory.
        readonly property var termExec: ["xdg-terminal-exec"]
        readonly property var chdir: ["${pkgs.coreutils}/bin/env", "-C"]
        // The pill's data (`--json`) and its refresh, from the picker's own binary.
        readonly property string reviews: "${lib.getExe reviews}"
        // The name of the zellij tab in the focused window, if it shows one.
        readonly property string reviewTab: "${reviewTab}"
        readonly property bool reviewsEnabled: ${lib.boolToString config.work.enable}
        readonly property string systemdInhibit: "${pkgs.systemd}/bin/systemd-inhibit"
        readonly property string sleepBin: "${pkgs.coreutils}/bin/sleep"
        readonly property string df: "${pkgs.coreutils}/bin/df"
        // VPN profiles are invisible to Quickshell.Networking, which models
        // wifi and wired devices only, so WireGuard goes through nmcli.
        readonly property string nmcli: "${pkgs.networkmanager}/bin/nmcli"
        // The volume keys' feedback sound (niri.nix), tagged as an event
        // so Audio.streams does not list it.
        readonly property var volumeChime: ["${pkgs.pulseaudio}/bin/paplay", "--property=media.role=event", "${pkgs.sound-theme-freedesktop}/share/sounds/freedesktop/stereo/audio-volume-change.oga"]

        readonly property var glyph: ${builtins.toJSON glyphs}
        // The glyphs a bluetooth device's icon can be set to from its panel row.
        readonly property var btDeviceGlyphs: ["headphones", "headphonesBt", "headset", "earbuds", "speaker", "speakerBt", "mouse", "keyboard", "phone", "watch", "gamepad", "device", "bluetooth"]

        // Outline bounds, in em fractions, for the glyphs Qt measures wrong;
        // keyed by codepoint in lowercase hex. See `inkTable` above.
        readonly property var glyphInk: @glyphInk@
    }
  '';

  shellDir = pkgs.runCommandLocal "quickshell-bar" { } ''
    cp -r ${./qml} $out
    chmod -R u+w $out
    cp ${configQml} $out/Config.qml
    chmod u+w $out/Config.qml
    substituteInPlace $out/Config.qml --replace-fail '@glyphInk@' "$(cat ${inkTable})"
  '';

  # What tests/ runs the bar against: see "Tests" in AGENTS.md.
  testEnv = pkgs.symlinkJoin {
    name = "quickshell-test-env";
    paths = [
      (pkgs.niri.overrideAttrs (old: {
        patches = (old.patches or [ ]) ++ [ ./tests/niri-headless.patch ];
        doCheck = false;
      }))
      quickshell
      pkgs.wtype
      pkgs.wlrctl
      pkgs.dbus
      # The stubs' cat and printf: tests see no PATH but this one.
      pkgs.coreutils
      niriWorkspaces
      niriDisplays
    ];
    postBuild = "ln -s ${shellDir} $out/shell";
  };
in
{
  _class = "homeManager";

  options.quickshellTestEnv = lib.mkOption {
    type = lib.types.package;
    default = testEnv;
    readOnly = true;
    description = "Headless niri, quickshell, input injectors and the shell, for tests/.";
  };

  config = {
    home.packages = [ quickshell ];

    xdg.configFile."quickshell/bar".source = shellDir;

    systemd.user.services.quickshell = {
      Unit = {
        Description = "quickshell bar";
        PartOf = [ "graphical-session.target" ];
        After = [ "graphical-session.target" ];
        # Puts the shell's hash in the unit, so a QML change restarts the bar.
        X-Restart-Triggers = [ "${shellDir}" ];
      };
      Service = {
        ExecStart = "${quickshell}/bin/qs -c bar";
        Restart = "on-failure";
      };
      Install.WantedBy = [ "graphical-session.target" ];
    };
  };
}
