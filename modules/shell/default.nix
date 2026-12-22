# shell: the terminal environment, on any machine, with or without a screen.
{
  # zsh and tmux, git, editors and language servers, CLI tools, omp's config.
  flake.modules.homeManager.shell = {
    imports = [
      ./tools.nix
      ./zsh.nix
      ./tmux.nix
      ./ai.nix
    ];
  };
}
