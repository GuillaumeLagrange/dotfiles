# Node LTS through fnm, with corepack for pnpm and yarn.
curl -fsSL https://fnm.vercel.app/install | bash -s -- --skip-shell
export PATH=$HOME/.local/share/fnm:$PATH
fnm install --lts
echo 'eval "$(~/.local/share/fnm/fnm env)"' >>~/.profile
eval "$(fnm env)"
corepack enable
