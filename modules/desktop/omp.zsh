# omp drawn by tspane. Plain where no page can show: piped, printing, a subcommand, over ssh
# (the images are files kitty reads) or in tmux. `command omp` is always plain.
omp() {
  local arg plain=
  [[ -t 0 && -t 1 && -n $ZELLIJ$KITTY_WINDOW_ID && -z $SSH_CONNECTION && -z $TMUX ]] || plain=1
  # A lone word is a subcommand, words with spaces are a prompt.
  [[ $1 == [a-z]* && $1 != *[[:space:]]* ]] && plain=1
  for arg; do
    case $arg in
      -p | --print | -h | --help | -v | --version | --mode | --mode=* | --export | --export=* | --alias | --alias=*) plain=1 ;;
    esac
  done
  if [[ -n $plain ]]; then
    command omp "$@"
  else
    tspane omp "$@"
  fi
}
