{
  pkgs,
  lib,
  config,
  ...
}:
let
  commands = import ./commands.nix { inherit pkgs lib config; };
  workspaces = pkgs.niri-workspaces;
  # Floating windows that follow the focused workspace and are in the scratchpad.
  sticky = [ "--sticky=firefox$=^Picture-in-Picture$" ];
  scratchpad =
    cmd:
    lib.concatMapStringsSep " " builtins.toJSON (
      [
        "${workspaces}/bin/niri-workspaces"
        cmd
      ]
      ++ sticky
    );
  displays = pkgs.niri-displays;
  # The wrapped one: home-manager's policies (the TabCtl extension) and native hosts are on it.
  firefox = "${config.programs.firefox.finalPackage}/bin/firefox";

  wpctl = "${pkgs.wireplumber}/bin/wpctl";
  volumeNotification = "${pkgs.pulseaudio}/bin/paplay --property=media.role=event ${pkgs.sound-theme-freedesktop}/share/sounds/freedesktop/stereo/audio-volume-change.oga";
  volumeUp = "${wpctl} set-mute @DEFAULT_AUDIO_SINK@ 0 && ${wpctl} set-volume @DEFAULT_AUDIO_SINK@ 5%+ --limit 1.0 && ${volumeNotification}";
  volumeDown = "${wpctl} set-mute @DEFAULT_AUDIO_SINK@ 0 && ${wpctl} set-volume @DEFAULT_AUDIO_SINK@ 5%- && ${volumeNotification}";
  volumeMute = "${wpctl} set-mute @DEFAULT_AUDIO_SINK@ toggle && ${volumeNotification}";

  brightnessctl = "${pkgs.brightnessctl}/bin/brightnessctl";
  backlightStep = "10";

  lidClose = pkgs.writeShellScript "niri-lid-close" ''
    ${pkgs.systemd}/bin/systemctl is-active --quiet caffeine.service || exit 0
    ${pkgs.procps}/bin/pgrep hyprlock >/dev/null || { ${commands.lock} & ${pkgs.coreutils}/bin/sleep 1; }
    ${pkgs.niri}/bin/niri msg action power-off-monitors
  '';

  stutterMark = pkgs.writeShellScript "stutter-mark" ''
    avg10() { read -r _ avg _ <"$1"; echo "''${avg#avg10=}"; }
    ${pkgs.util-linux}/bin/logger -t stutter \
      "mark, psi some avg10: memory $(avg10 /proc/pressure/memory) io $(avg10 /proc/pressure/io) cpu $(avg10 /proc/pressure/cpu)"
    ${pkgs.libnotify}/bin/notify-send -t 2000 "Stutter marked"
  '';
in
{
  _class = "homeManager";

  niri.assignWorkspace = {
    signal = 5;
    "^spotify$" = 5;
  };

  home.packages = with pkgs; [
    niri
    xwayland-satellite
    workspaces
    displays
    libsecret
  ];

  # The kitty windows the binds below open under their own app id: hidden
  # entries, there only so the bar's strip finds kitty's icon for them.
  xdg.desktopEntries = lib.genAttrs [ "zellij-session" "omp-panel" ] (class: {
    name = class;
    icon = "kitty";
    exec = "${commands.terminal} --class ${class}";
    noDisplay = true;
    settings.StartupWMClass = class;
  });

  systemd.user.services.niri-workspaces = {
    Unit = {
      Description = "Keep niri's numbered workspaces sway-like";
      PartOf = [ "graphical-session.target" ];
      After = [ "graphical-session.target" ];
    };
    Service = {
      ExecStart = lib.escapeShellArgs (
        [
          "${workspaces}/bin/niri-workspaces"
          "watch"
        ]
        ++ sticky
        ++ lib.mapAttrsToList (app: n: "--assign=${app}=${toString n}") config.niri.assignWorkspace
      );
      Environment = [ "PYTHONUNBUFFERED=1" ];
      Restart = "on-failure";
      RestartSec = 2;
    };
    Install.WantedBy = [ "graphical-session.target" ];
  };

  systemd.user.services.niri-displays = {
    Unit = {
      Description = "Apply the saved display setup of the connected monitors";
      PartOf = [ "graphical-session.target" ];
      After = [ "graphical-session.target" ];
    };
    Service = {
      ExecStart = "${displays}/bin/niri-displays watch";
      Environment = [ "PYTHONUNBUFFERED=1" ];
      Restart = "on-failure";
      RestartSec = 2;
    };
    Install.WantedBy = [ "graphical-session.target" ];
  };

  xdg.configFile."niri/config.kdl".text =
    let
      numbers = map toString (lib.range 1 9);
      quoteArgs = str: lib.concatMapStringsSep " " (arg: ''"${arg}"'') (lib.splitString " " str);
    in
    # kdl
    ''
      // Display modes and positions are saved setups (niri-displays), not config.
      output "Shenzhen KTC Technology Group OLED G27P6 Unknown" {
          layout { struts { left 4; right 4; }; }
      }

      input {
          focus-follows-mouse max-scroll-amount="10%"
          // logind's HandlePowerKey (suspend-then-hibernate) instead of niri's plain suspend
          disable-power-key-handling

          keyboard {
              xkb {
                  layout "qwerty-fr"
                  options "ctrl:nocaps"
              }
              repeat-delay 300
              repeat-rate 30
          }

          touchpad {
              tap
              natural-scroll
              click-method "clickfinger"
          }
      }

      ${lib.optionalString config.work.enable ''spawn-at-startup "${pkgs._1password-gui}/bin/1password" "--silent"''}
      spawn-at-startup "${pkgs.hyprpolkitagent}/libexec/hyprpolkitagent"
      ${lib.concatMapStringsSep "\n" (
        argv: "spawn-at-startup ${lib.concatMapStringsSep " " builtins.toJSON argv}"
      ) config.niri.spawnAtStartup}

      switch-events {
          lid-close { spawn "${lidClose}"; }
          lid-open { spawn "${pkgs.niri}/bin/niri" "msg" "action" "power-on-monitors"; }
      }

      prefer-no-csd

      hotkey-overlay {
          skip-at-startup
      }

      layout {
          gaps 2
          default-column-width { proportion 0.5; }

          focus-ring {
              width 2
              active-color "#ad530d"
              inactive-color "#505050"
          }

          border {
            off
          }
      }

      // Niri does not support $XDG_PICTURES_DIR: https://github.com/niri-wm/niri/issues/3346
      screenshot-path "~/pictures/Screenshots/Screenshot from %Y-%m-%d %H-%M-%S.png"

      binds {
          Mod+Shift+Slash { show-hotkey-overlay; }

          Mod+Return { spawn ${quoteArgs commands.terminal}; }
          Mod+D { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle apps"}; }
          Mod+S { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle windows"}; }
          Mod+Shift+D { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle windows"}; }
          Mod+V { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle clipboard"}; }
          Mod+E { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle emoji"}; }
          Mod+O { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle browser"}; }
          Mod+Shift+O { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle files"}; }
          Mod+G { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle passwords"}; }
          Super+Alt+L { spawn "${commands.lock}"; }
          Mod+Backslash { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle sessions"}; }
          Mod+Escape { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle power"}; }
          ${lib.optionalString config.work.enable "Mod+Shift+Backslash { spawn ${quoteArgs "${commands.quickshellIpc} launcher toggle reviews"}; }"}
          Mod+A { spawn ${quoteArgs commands.terminal} "--class" "omp-panel" "-e" "omp-panel"; }
          Mod+BackSpace { spawn ${quoteArgs commands.terminal} "--class" "omp-panel" "-e" "omp-panel"; }

          Mod+W { spawn ${
            quoteArgs (
              if config.firefox.mainProfile == null then
                firefox
              else
                "${firefox} -P ${config.firefox.mainProfile}"
            )
          }; }
          Mod+Shift+W { spawn ${
            quoteArgs (
              if config.firefox.altProfile == null then
                "${firefox} --new-instance"
              else
                "${firefox} -P ${config.firefox.altProfile}"
            )
          }; }
          Mod+Ctrl+W { spawn "${config.programs.chromium.package}/bin/chromium"; }

          Mod+N { spawn ${quoteArgs "${commands.quickshellIpc} notifs center"}; }
          Mod+Shift+N { spawn ${quoteArgs "${commands.quickshellIpc} notifs clear"}; }
          Mod+Ctrl+N { spawn ${quoteArgs "${commands.quickshellIpc} notifs dnd"}; }
          Mod+P { spawn ${quoteArgs "${commands.quickshellIpc} media panel"}; }
          Mod+B { spawn ${quoteArgs "${commands.quickshellIpc} bt panel"}; }
          ${lib.optionalString config.work.enable "Mod+Shift+Apostrophe { spawn ${quoteArgs "${commands.quickshellIpc} reviews panel"}; }"}

          XF86AudioRaiseVolume allow-when-locked=true { spawn "sh" "-c" "${volumeUp}"; }
          XF86AudioLowerVolume allow-when-locked=true { spawn "sh" "-c" "${volumeDown}"; }
          XF86AudioMute allow-when-locked=true { spawn "sh" "-c" "${volumeMute}"; }

          XF86AudioPlay allow-when-locked=true { spawn "${pkgs.playerctl}/bin/playerctl" "play-pause"; }
          XF86AudioPause allow-when-locked=true { spawn "${pkgs.playerctl}/bin/playerctl" "pause"; }
          XF86AudioStop allow-when-locked=true { spawn "${pkgs.playerctl}/bin/playerctl" "stop"; }
          XF86AudioPrev allow-when-locked=true { spawn "${pkgs.playerctl}/bin/playerctl" "previous"; }
          XF86AudioNext allow-when-locked=true { spawn "${pkgs.playerctl}/bin/playerctl" "next"; }
          XF86AudioMedia { spawn "${commands.lock}"; }

          XF86MonBrightnessUp allow-when-locked=true { spawn "sh" "-c" "exec ${brightnessctl} set ${backlightStep}%+"; }
          Shift+XF86MonBrightnessUp allow-when-locked=true { spawn "sh" "-c" "exec ${brightnessctl} set 100%"; }
          XF86MonBrightnessDown allow-when-locked=true { spawn "sh" "-c" "exec ${brightnessctl} set ${backlightStep}%- -n 1"; }
          Shift+XF86MonBrightnessDown allow-when-locked=true { spawn "sh" "-c" "exec ${brightnessctl} set 1"; }

          Print { screenshot; }
          Shift+Print { spawn "sh" "-c" "${commands.screenshot}"; }
          Ctrl+Print { screenshot-screen; }
          Alt+Print { screenshot-window; }

          Mod+Print hotkey-overlay-title="Toggle Screen Recording" { spawn "sh" "-c" "${commands.screenrecordScreen}"; }
          Mod+Shift+Print hotkey-overlay-title="Toggle Region Recording" { spawn "sh" "-c" "${commands.screenrecordRegion}"; }

          Mod+Tab repeat=false { toggle-overview; }
          Mod+Q repeat=false { close-window; }

          Mod+Left  { focus-column-or-monitor-left; }
          Mod+Down  { focus-window-down; }
          Mod+Up    { focus-window-up; }
          Mod+Right { focus-column-or-monitor-right; }
          Mod+H     { focus-column-left; }
          Mod+U     { focus-window-down; }
          Mod+I     { focus-window-up; }
          Mod+L     { focus-column-right; }

          Mod+Shift+Left  { move-column-left; }
          Mod+Shift+Right { move-column-right; }
          Mod+Shift+H     { move-column-left; }
          Mod+Shift+L     { move-column-right; }

          Mod+Home { focus-column-first; }
          Mod+End  { focus-column-last; }
          Mod+Ctrl+Home { move-column-to-first; }
          Mod+Ctrl+End  { move-column-to-last; }

          Mod+Shift+Down  { focus-monitor-down; }
          Mod+Shift+Up    { focus-monitor-up; }

          Mod+Shift+Ctrl+Left  { move-column-to-monitor-left; }
          Mod+Shift+Ctrl+Down  { move-column-to-monitor-down; }
          Mod+Shift+Ctrl+Up    { move-column-to-monitor-up; }
          Mod+Shift+Ctrl+Right { move-column-to-monitor-right; }
          Mod+Shift+Ctrl+H     { move-column-to-monitor-left; }
          Mod+Shift+Ctrl+J     { move-column-to-monitor-down; }
          Mod+Shift+Ctrl+K     { move-column-to-monitor-up; }
          Mod+Shift+Ctrl+L     { move-column-to-monitor-right; }

          Mod+Page_Down      { focus-workspace-down; }
          Mod+Page_Up        { focus-workspace-up; }
          Mod+J              { focus-workspace-down; }
          Mod+K              { focus-workspace-up; }
          Mod+Shift+Page_Down { move-column-to-workspace-down; }
          Mod+Shift+Page_Up   { move-column-to-workspace-up; }
          Mod+Shift+J         { move-column-to-workspace-down; }
          Mod+Shift+K         { move-column-to-workspace-up; }

          Mod+X { move-workspace-to-monitor-next; }

          Mod+Ctrl+S hotkey-overlay-title="Mark a Stutter in the Journal" { spawn "${stutterMark}"; }

          Mod+WheelScrollDown      { focus-column-right; }
          Mod+WheelScrollUp        { focus-column-left; }
          Mod+Ctrl+WheelScrollDown { move-column-right; }
          Mod+Ctrl+WheelScrollUp   { move-column-left; }

          Mod+WheelScrollRight      { focus-column-right; }
          Mod+WheelScrollLeft       { focus-column-left; }
          Mod+Ctrl+WheelScrollRight { move-column-right; }
          Mod+Ctrl+WheelScrollLeft  { move-column-left; }

          Mod+Shift+WheelScrollDown      cooldown-ms=150 { focus-workspace-down; }
          Mod+Shift+WheelScrollUp        cooldown-ms=150 { focus-workspace-up; }
          Mod+Ctrl+Shift+WheelScrollDown cooldown-ms=150 { move-column-to-workspace-down; }
          Mod+Ctrl+Shift+WheelScrollUp   cooldown-ms=150 { move-column-to-workspace-up; }

          ${lib.concatMapStrings (n: ''
            Mod+${n} { spawn "${workspaces}/bin/niri-workspaces" "focus" "${n}"; }
            Mod+Shift+${n} { spawn "${workspaces}/bin/niri-workspaces" "move" "${n}"; }
          '') numbers}

          Mod+BracketLeft  { consume-or-expel-window-left; }
          Mod+BracketRight { consume-or-expel-window-right; }
          Mod+Comma  { consume-window-into-column; }
          Mod+Period { spawn ${scratchpad "show"}; }
          Mod+Shift+Period { spawn ${scratchpad "scratch"}; }
          Mod+Grave { spawn ${scratchpad "show"}; }
          Mod+Shift+Grave { spawn ${scratchpad "scratch"}; }

          Mod+R { switch-preset-column-width; }
          Mod+Shift+R { switch-preset-window-height; }
          Mod+Ctrl+R { reset-window-height; }
          Mod+F { maximize-column; }
          Mod+Shift+F { fullscreen-window; }
          Mod+Ctrl+F { expand-column-to-available-width; }
          Mod+C { center-column; }
          Mod+Ctrl+C { center-visible-columns; }

          Mod+Minus { set-column-width "-10%"; }
          Mod+Equal { set-column-width "+10%"; }
          Mod+Shift+Minus { set-window-height "-10%"; }
          Mod+Shift+Equal { set-window-height "+10%"; }

          Mod+Space { switch-focus-between-floating-and-tiling; }
          Mod+Shift+Space       { toggle-window-floating; }

          Mod+Shift+Escape allow-inhibiting=false { toggle-keyboard-shortcuts-inhibit; }
          Mod+Shift+E { quit; }
          Ctrl+Alt+Delete { quit; }
          Mod+Shift+P { power-off-monitors; }
          Mod+M hotkey-overlay-title="Next Display Setup" { spawn ${quoteArgs "${commands.quickshellIpc} displays next"}; }
          Mod+Shift+M hotkey-overlay-title="Previous Display Setup" { spawn ${quoteArgs "${commands.quickshellIpc} displays prev"}; }
      }

      window-rule {
          geometry-corner-radius 4
          clip-to-geometry true
      }

      window-rule {
          match app-id="^zellij-session$"
          match app-id="^firefox$"
          exclude title="^Picture-in-Picture$"

          open-maximized true
      }

      window-rule {
          match app-id="^omp-panel$"

          open-floating true
          default-column-width { proportion 0.8; }
          default-window-height { proportion 0.7; }
      }

      window-rule {
          match app-id="firefox$" title="^Picture-in-Picture$"

          open-floating true
          // No size: Firefox opens it at the video's aspect ratio, which niri-workspaces keeps.
          default-floating-position x=32 y=32 relative-to="bottom-right"
      }

      window-rule {
          match app-id="^steam$"
          exclude app-id="^steam$" title="^(Steam|Special Offers|Steam Big Picture Mode)$"

          default-column-width { proportion 0.25; }
      }

      window-rule {
          match app-id="^steam$" title="^(Steam Settings|Sign in to Steam|Steam Guard.*|Screenshot Manager|Install - .*|Uninstall - .*|.* - Properties)$"

          open-floating true
      }

      window-rule {
          match app-id="^steam$" title=r#"^notificationtoasts_\d+_desktop$"#

          default-floating-position x=10 y=10 relative-to="bottom-right"
          open-focused false
      }

      window-rule {
          match app-id="^xdg-desktop-portal-gtk$"

          open-floating true
      }

      recent-windows {
        off
      }

      gestures {
        hot-corners {
          top-left
          // delay-ms, barrier and barrier-corners come from pkgs/niri/hot-corner-{delay,barrier}.patch.
          delay-ms 150
          barrier 50
          barrier-corners {
            bottom-left
          }
        }
      }

      debug {
        honor-xdg-activation-with-invalid-serial
      }

      // Each zellij session's terminals bordered in its colour, written by zellij-sessions.
      include optional=true "${config.xdg.stateHome}/zellij-sessions/niri.kdl"
    '';
}
