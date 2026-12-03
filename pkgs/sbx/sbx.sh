# sbx: throwaway Incus VMs for untrusted code. The `sandbox` NixOS group sets up the
# `sbx` profile and network they run on.
# TOOLCHAINS (the bundled toolchain scripts) is set by package.nix.

IMAGE=${SBX_IMAGE:-images:ubuntu/24.04}
USER_TOOLCHAINS=${XDG_CONFIG_HOME:-$HOME/.config}/sbx/toolchains

usage() {
  cat >&2 <<EOF
usage:
  sbx [-t tool,...] pr <owner/repo> <number> [-- cmd...]
  sbx [-t tool,...] pr <https://github.com/owner/repo/pull/N> [-- cmd...]
  sbx [-t tool,...] repo <git-url> [ref] [-- cmd...]
  sbx [-t tool,...] new [-- cmd...]
  sbx ls | sh <vm> | get <vm> <path> [dest] | rm <vm>... | rm -a
  sbx toolchains

Clones into /work of a new VM, then opens a shell there or runs cmd.
SBX_TOKEN: GitHub token for private repos, sent per git command, never stored in the VM.
SBX_IMAGE: base image (default: $IMAGE).
EOF
  exit 2
}

toolchain() {
  local f
  for f in "$USER_TOOLCHAINS/$1.sh" "$TOOLCHAINS/$1.sh"; do
    [[ -f $f ]] && {
      echo "$f"
      return
    }
  done
  echo "sbx: no toolchain '$1' (see 'sbx toolchains')" >&2
  exit 1
}

launch() { # launch <vm> <tools>
  local name=$1 t scripts=()
  for t in ${2//,/ }; do scripts+=("$(toolchain "$t")"); done

  echo "sbx: starting $name" >&2
  incus launch "$IMAGE" "$name" --vm --ephemeral --profile sbx >/dev/null
  until incus exec "$name" -- true 2>/dev/null; do sleep 1; done
  incus exec "$name" -- systemctl is-system-running --wait >/dev/null || true
  incus exec "$name" -- sh -c '
    export DEBIAN_FRONTEND=noninteractive
    apt-get -o DPkg::Lock::Timeout=300 update -qq &&
      apt-get -o DPkg::Lock::Timeout=300 install -y -qq git curl build-essential ca-certificates >/dev/null'
  for t in "${scripts[@]}"; do
    echo "sbx: installing $(basename "$t" .sh)" >&2
    incus exec "$name" -- bash -s <"$t"
  done
}

checkout() { # checkout <vm> <url> <ref>
  incus exec "$1" --env GH_TOKEN="${SBX_TOKEN:-}" --env GIT_TERMINAL_PROMPT=0 -- bash -s -- "$2" "$3" <<'EOF'
set -e
auth=()
if [ -n "$GH_TOKEN" ]; then
  auth=(-c "http.extraHeader=Authorization: Basic $(printf 'x-access-token:%s' "$GH_TOKEN" | base64 -w0)")
fi
git "${auth[@]}" clone -q "$1" /work
cd /work
if [ -n "$2" ]; then git "${auth[@]}" fetch -q origin "$2" && git checkout -q FETCH_HEAD; fi
git log -1 --format='%h %an: %s'
EOF
}

run() { # run <vm> [cmd...]
  local name=$1
  shift
  if (($#)); then
    incus exec "$name" --cwd /work -- bash -lc 'exec "$@"' _ "$@"
  else
    incus exec "$name" --cwd /work -- bash -l
  fi
}

vm_name() { # vm_name <hint>: a valid instance name, unique enough
  printf 'sbx-%s-%s' "$1" "$RANDOM" | tr -c 'a-zA-Z0-9-' '-' | cut -c1-63
}

tools=''
if [[ ${1:-} == -t ]]; then
  (($# >= 2)) || usage
  tools=$2
  shift 2
fi
(($#)) || usage
cmd=$1
shift

case $cmd in
  pr | repo | new)
    url='' ref=''
    case $cmd in
      pr)
        if [[ ${1:-} =~ ^https://github\.com/([^/]+/[^/]+)/pull/([0-9]+) ]]; then
          repo=${BASH_REMATCH[1]} number=${BASH_REMATCH[2]}
          shift
        else
          (($# >= 2)) || usage
          repo=$1 number=$2
          shift 2
        fi
        url=https://github.com/$repo.git ref=pull/$number/head
        name=$(vm_name "${repo#*/}-pr$number")
        ;;
      repo)
        (($# >= 1)) || usage
        url=$1
        shift
        if [[ $# -gt 0 && $1 != -- ]]; then
          ref=$1
          shift
        fi
        name=$(vm_name "$(basename "$url" .git)")
        ;;
      new) name=$(vm_name vm) ;;
    esac
    if (($#)); then
      [[ $1 == -- ]] || usage
      shift
    fi

    launch "$name" "$tools"
    if [[ -n $url ]]; then
      checkout "$name" "$url" "$ref"
    else
      incus exec "$name" -- mkdir -p /work
    fi
    echo "sbx: $name ready; 'sbx sh $name' to come back, 'sbx rm $name' deletes it" >&2
    run "$name" "$@"
    ;;
  ls) incus list sbx- -c ns4tS ;;
  sh)
    (($# == 1)) || usage
    run "$1"
    ;;
  get)
    (($# >= 2)) || usage
    incus file pull -r "$1/${2#/}" "${3:-.}"
    ;;
  rm)
    (($#)) || usage
    if [[ $1 == -a ]]; then
      mapfile -t vms < <(incus list sbx- -c n -f csv)
      ((${#vms[@]})) || exit 0
      set -- "${vms[@]}"
    fi
    incus delete -f "$@"
    ;;
  toolchains)
    for d in "$USER_TOOLCHAINS" "$TOOLCHAINS"; do
      [[ -d $d ]] && find "$d" -name '*.sh' -printf '%f\n'
    done | sed 's/\.sh$//' | sort -u
    ;;
  *) usage ;;
esac
