# niri's of the system: this one runs from services too.
PATH="$PATH:/run/current-system/sw/bin"

new=""
if [[ "${1:-}" == --new ]]; then
  new=1
  shift
fi
session="${1:-main}"

if [[ -z "$new" ]]; then
  window=$(niri msg -j windows | jq -r --arg s "$session | " \
    'first(.[] | select(.app_id == "eu.glagrange.gibus" and (.title | startswith($s))) | .id) // empty') || window=""
  if [[ -n "$window" ]]; then
    exec niri msg action focus-window --id "$window"
  fi
fi

# One of another machine, HOST/SESSION: neither wt nor zellij-sessions knows it.
if [[ "$session" == */* ]]; then
  exec gibus attach "$session"
fi

# A session wt knows runs in its workspace, with a tab for each member.
if command -v wt >/dev/null && wt path --exact "$session" >/dev/null 2>&1; then
  wt tabs "$session" >/dev/null
fi
cd "$HOME"

zellij-sessions ensure "$session"
color=$(zellij-sessions list | jq -r --arg s "$session" 'first(.[] | select(.name == $s) | .hex) // empty')
gibus new "$session"
if [[ -n "$color" ]]; then
  gibus --session "$session" accent "$color"
fi
exec gibus attach "$session"
