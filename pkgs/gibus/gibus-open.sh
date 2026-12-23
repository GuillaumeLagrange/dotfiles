new=""
if [[ "${1:-}" == --new ]]; then
  new=1
  shift
fi
session="${1:-main}"

if [[ -z "$new" ]]; then
  window=$(niri msg -j windows | jq -r --arg s "$session | " \
    'first(.[] | select(.app_id == "eu.glagrange.gibus" and (.title | startswith($s))) | .id) // empty')
  if [[ -n "$window" ]]; then
    exec niri msg action focus-window --id "$window"
  fi
fi

# A session wt knows starts in its workspace.
root=""
if command -v wt >/dev/null; then
  root=$(wt path --exact "$session" 2>/dev/null) || root=""
fi
if [[ -n "$root" ]]; then
  export WORKSPACE_ROOT="$root"
fi
cd "${root:-$HOME}"

zellij-sessions ensure "$session"
color=$(zellij-sessions list | jq -r --arg s "$session" 'first(.[] | select(.name == $s) | .hex) // empty')

gibus attach "$session" &
if [[ -n "$color" ]]; then
  # Once the session is there, unless the window could not open.
  until gibus --session "$session" accent "$color" 2>/dev/null; do
    kill -0 $! 2>/dev/null || break
    sleep 0.05
  done
fi
wait $!
