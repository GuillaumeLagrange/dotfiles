{
  config,
  lib,
  pkgs,
  ...
}:
let
  aiDir = "${config.home.homeDirectory}/dotfiles/ai";
  ompAgentDir = "${config.home.homeDirectory}/.omp/agent";

  ompFixit = pkgs.writeShellApplication {
    name = "omp-fixit";
    runtimeInputs = [
      pkgs.tern-sessions
      pkgs.unstable.zellij
      pkgs.jq
      pkgs.gawk
      pkgs.coreutils
      pkgs.util-linux
    ];
    text = builtins.readFile ./omp-fixit.sh;
  };
in
{
  _class = "homeManager";

  # config.yml is read through PI_CONFIG_FILES, not linked: omp writes its own
  # ~/.omp/agent/config.yml. mcp.json holds work servers, linked by the work group.
  home.activation.aiLinks = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
    run mkdir -p "${ompAgentDir}"
    if [ -L "${ompAgentDir}/mcp.json" ]; then
      run rm "${ompAgentDir}/mcp.json"
    fi
    for d in rules extensions skills; do
      run ln -sfn "${aiDir}/omp/$d" "${ompAgentDir}/$d"
    done
  '';

  home.packages = [ ompFixit ];

  home.sessionVariables.PI_CONFIG_FILES = "${aiDir}/omp/config.yml";
}
