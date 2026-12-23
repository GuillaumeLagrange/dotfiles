#!/usr/bin/env bash
# The whole chain, off-screen: nvim with the preview, in zellij, in kitty, in a headless sway,
# checked on screenshots. Solid-colour images stand for what is looked at.
# `TSPANE` and `ZELLIJ_BIN` name other builds of the two.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
: "${TSPANE:=tspane}" "${ZELLIJ_BIN:=zellij}" "${HEADLESS_KITTY:=$here/../../scripts/headless-kitty}"
# Tenths of a second a state may take to come: only a failure waits this long.
: "${TRIES:=600}"
dir=$(mktemp -d /tmp/mdview-screen.XXXXXX)
session=mdview-test-$$
sock=$dir/nvim.sock
export XDG_CONFIG_HOME=$dir/config XDG_STATE_HOME=$dir/state XDG_DATA_HOME=$dir/data
export XDG_CACHE_HOME=$dir/cache TSPANE_LOG=$dir/tspane.log ZELLIJ_SOCKET_DIR=$dir/z
unset ZELLIJ ZELLIJ_SESSION_NAME ZELLIJ_PANE_ID
mkdir -p "$XDG_CONFIG_HOME/zellij" "$XDG_DATA_HOME/zellij" "$ZELLIJ_SOCKET_DIR"
# Keeps the first-run popup away.
echo '{"flags":["SetupNeverShow"]}' >"$XDG_DATA_HOME/zellij/desktop_integration.json"
printf 'show_startup_tips false\nshow_release_notes false\n' >"$XDG_CONFIG_HOME/zellij/config.kdl"

cleanup() {
  "$ZELLIJ_BIN" kill-session "$session" >/dev/null 2>&1 || true
  "$HEADLESS_KITTY" stop || true
  if [[ ${failed:-1} == 0 ]]; then rm -rf "$dir"; else echo "kept $dir" >&2; fi
}
trap cleanup EXIT

# With a terminal on stderr, nvim answers there.
nv() { nvim --server "$sock" --remote-expr "$1" 2>/dev/null; }
keys() { nvim --server "$sock" --remote-send "$1" 2>/dev/null; }
# The box of a colour on the screen as "W H X Y", or nothing.
box() {
  "$HEADLESS_KITTY" shot "$dir/screen.png"
  magick "$dir/screen.png" -alpha off -fill black -fuzz 4% +opaque "$1" -fill white -opaque "$1" \
    -format '%[fx:mean>0] %@' info: 2>/dev/null |
    sed -n 's/^1 \([0-9]*\)x\([0-9]*\)+\([0-9]*\)+\([0-9]*\)$/\1 \2 \3 \4/p'
}
# Waits until the colour shows (or, with "gone", does not).
await() {
  for _ in $(seq "$TRIES"); do
    got=$(box "$1")
    if [[ ${2:-shown} == gone && -z $got || ${2:-shown} == shown && -n $got ]]; then return; fi
    sleep 0.1
  done
  echo "FAIL $what: $1 not ${2:-shown}" >&2
  exit 1
}
# Waits until the image shows whole, in its shape, right of the source window.
await_whole() {
  for _ in $(seq "$TRIES"); do
    got=$(box "$1")
    if [[ -n $got ]]; then
      read -r w h x y <<<"$got"
      # Inside the rounded corners.
      edge=$((w / 30 + 4))
      filled=$(magick "$dir/screen.png" -alpha off -crop "$((w - 2 * edge))x$((h - 2 * edge))+$((x + edge))+$((y + edge))" +repage -fill black -fuzz 4% \
        +opaque "$1" -fill white -opaque "$1" -format '%[fx:mean>0.9999]' info:)
      if ((filled && w * 80 > h * 190 && w * 80 < h * 210)); then
        return
      fi
    fi
    sleep 0.1
  done
  echo "FAIL $what: $1 not whole (box: ${got:-none})" >&2
  exit 1
}
check() {
  if (($2)); then echo "ok   $1"; else echo "FAIL $1 (box: ${got:-none})" >&2 && exit 1; fi
}

magick -size 200x80 xc:'#ff00ff' "$dir/magenta.png"
magick -size 200x80 xc:'#00ffff' "$dir/cyan.png"
{
  printf -- '---\ntitle: Screen\n---\n\n![m](magenta.png)\n\n'
  for i in $(seq 80); do printf 'paragraph %d\n\n' "$i"; done
  printf '![c](cyan.png)\n'
} >"$dir/doc.md"

cat >"$dir/layout.kdl" <<KDL
layout {
  pane command="nvim" {
    args "-u" "NONE" "-i" "NONE" "-n" "--listen" "$sock" "--cmd" "set rtp^=$here/.. termguicolors mouse=a" "--cmd" "let g:tspane='$TSPANE'" "$dir/doc.md"
  }
}
KDL
"$HEADLESS_KITTY" start 1600x1000 -- "$ZELLIJ_BIN" -s "$session" -n "$dir/layout.kdl"
for _ in $(seq "$TRIES"); do
  nv 1 >/dev/null 2>&1 && break
  sleep 0.1
done
if ! nv 1 >/dev/null; then
  "$HEADLESS_KITTY" shot "$dir/screen.png"
  echo 'FAIL nvim did not start' >&2
  exit 1
fi

# zellij tells it the size in pixels a moment later.
for _ in $(seq "$TRIES"); do
  [[ $(nv "luaeval(\"require('surface').cell_size() ~= nil\")") == v:true ]] && break
  sleep 0.1
done

what='the preview opens on the right'
nv 'execute("lua require(\"mdview\").toggle()")' >/dev/null
await '#ff00ff'
read -r w h x _ <<<"$got"
check "$what" $((x >= 800))
check 'the image keeps its shape' $((w * 80 > h * 200 * 95 / 100 && w * 80 < h * 200 * 105 / 100))

what='it follows the cursor down'
keys 'G'
await '#00ffff'
check "$what" $((1))
await '#ff00ff' gone

what='and back up'
keys 'gg'
await '#ff00ff'
check "$what" $((1))

what='an edit shows'
keys ':5s/magenta/cyan/<CR>'
await '#00ffff'
await '#ff00ff' gone
check "$what" $((1))
keys 'u'
await '#ff00ff'

# Waits until nvim has less (-lt) or more (-gt) columns than before.
await_columns() {
  for _ in $(seq "$TRIES"); do
    if [ "$(nv '&columns')" "$1" "$2" ]; then return; fi
    sleep 0.1
  done
  echo "FAIL $what: nvim kept its size" >&2
  exit 1
}

# The mouse at a cell of the page.
mouse() { nv "nvim_input_mouse('$1', '$2', '', 0, $3, win_screenpos(2)[1] - 1 + $4)" >/dev/null; }
click() { mouse left press "$1" "$2" && mouse left release "$1" "$2"; }
# Waits until an expression of nvim is so.
await_nv() {
  for _ in $(seq "$TRIES"); do
    got=$(nv "$1")
    if [[ $got == "$2" ]]; then return; fi
    sleep 0.1
  done
  echo "FAIL $what: $1 is $got, not $2" >&2
  exit 1
}
# Waits until the image is at least that wide, or less with "-lt".
await_width() {
  for _ in $(seq "$TRIES"); do
    got=$(box "$1")
    read -r w _ <<<"$got"
    if [ "${w:-0}" "$2" "$3" ]; then return; fi
    sleep 0.1
  done
  echo "FAIL $what: box ${got:-none}, not $2 $3" >&2
  exit 1
}

what='a click on the title edits it in the page'
nv 'win_gotoid(win_getid(1))' >/dev/null
keys '9G'
click 2 8
await_nv 'winnr() .. ":" .. line(".")' 2:2
keys 'A![c](cyan.png)<Esc>'
await_nv 'getline(2)[-14:]' '![c](cyan.png)'
keys 'u'
check "$what" $((1))
nv 'win_gotoid(win_getid(1))' >/dev/null

what='a drag over the page leaves nvim alone'
mouse left press 14 6
mouse left drag 16 9
mouse left release 16 9
await_nv 'mode() .. winnr()' n1
check "$what" $((1))

what='a click on a picture shows it over the editor, q leaves'
await_whole '#ff00ff'
read -r w _ <<<"$got"
small=$w
click 7 10
await_width '#ff00ff' -gt 1400
await_whole '#ff00ff'
keys 'q'
await_width '#ff00ff' -lt $((small + 20))
await_whole '#ff00ff'
check "$what" $(($(nv 'winnr()') == 1))

what='drawn in place of the source'
nv 'execute("lua require(\"mdview\").toggle()")' >/dev/null
await_nv 'winnr("$")' 1
nv 'execute("lua require(\"mdview\").toggle_here()")' >/dev/null
await_whole '#ff00ff'
keys '5G'
keys ':s/magenta/cyan/<CR>'
await_whole '#00ffff'
keys 'u'
await_whole '#ff00ff'
nv 'execute("lua require(\"mdview\").toggle_here()")' >/dev/null
await '#ff00ff' gone
check "$what" $((1))
nv 'execute("lua require(\"mdview\").toggle()")' >/dev/null
await_whole '#ff00ff'

what='a zellij pane beside it narrows it whole'
columns=$(nv '&columns')
"$ZELLIJ_BIN" -s "$session" action new-pane -d right -- sleep 1000 >/dev/null
await_columns -lt "$columns"
nv 'execute("wincmd =")' >/dev/null
await_whole '#ff00ff'
check "$what" $((1))

what='fullscreen in zellij, scrolling sends the rows that come in only'
"$ZELLIJ_BIN" -s "$session" action move-focus left
"$ZELLIJ_BIN" -s "$session" action toggle-fullscreen
await_columns -eq "$columns"
nv 'execute("wincmd =")' >/dev/null
await_whole '#ff00ff'
rows_sent() { awk '$2 == "send" { n += $3 } END { print n + 0 }' "$TSPANE_LOG"; }
draws() { grep -c ' send ' "$TSPANE_LOG"; }
# Scrolls by a notch, and waits for its picture.
notch() {
  local before
  before=$(draws)
  mouse wheel "$1" 14 6
  for _ in $(seq "$TRIES"); do
    (($(draws) > before)) && return
    sleep 0.05
  done
}
# The hover the mouse brings is drawn first.
notch down
notch up
start=$(rows_sent)
for _ in 1 2 3 4 5; do notch down; done
down=$(($(rows_sent) - start))
await '#ff00ff' gone
for _ in 1 2 3 4 5; do notch up; done
await_whole '#ff00ff'
back=$(($(rows_sent) - start - down))
got="$down rows down, $back back"
check "$what" $((down > 0 && down <= 20 && back <= 3))
"$ZELLIJ_BIN" -s "$session" action toggle-fullscreen
await_columns -lt "$columns"
"$ZELLIJ_BIN" -s "$session" action move-focus right
"$ZELLIJ_BIN" -s "$session" action close-pane
await_columns -eq "$columns"

what='a smaller terminal keeps it whole'
"$HEADLESS_KITTY" resize 1200x800
await_columns -lt "$columns"
nv 'execute("wincmd =")' >/dev/null
await_whole '#ff00ff'
check "$what" $((1))

what='a screen of another scale draws it anew'
# Twice the scale and the pixels: as many rows and columns, so nvim hears of nothing.
columns=$(nv '&columns')
cell() { awk -F'"h":' '/"ev":"resize"/ { h = $2 + 0 } END { print h + 0 }' "$TSPANE_LOG"; }
before=$(cell)
"$HEADLESS_KITTY" scale 2 2400x1600
for _ in $(seq "$TRIES"); do
  (($(cell) > before)) && break
  sleep 0.1
done
await_whole '#ff00ff'
got="cell $before then $(cell), $(nv '&columns') columns"
terminal=$(nv "luaeval(\"select(2, require('surface').cell_size())\")")
check "$what" $((before > 0 && $(cell) > before && $(cell) == terminal && $(nv '&columns') == columns))
"$HEADLESS_KITTY" scale 1 1200x800
for _ in $(seq "$TRIES"); do
  (($(cell) == before)) && break
  sleep 0.1
done
await_whole '#ff00ff'

what='another tab hides it, coming back shows it'
keys ':tabnew<CR>'
await '#ff00ff' gone
keys ':tabclose<CR>'
await '#ff00ff'
check "$what" $((1))

what='closing leaves nothing on the screen'
nv 'execute("lua require(\"mdview\").toggle()")' >/dev/null
await '#ff00ff' gone
check "$what" $(($(nv 'winnr("$")') == 1))
failed=0
echo 'screen: all passed'
