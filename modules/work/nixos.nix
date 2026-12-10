{
  _class = "nixos";

  imports = [ ./oneleet.nix ];

  programs._1password.enable = true;
  programs._1password-gui = {
    enable = true;
    polkitPolicyOwners = [ "guillaume" ];
  };

  programs.oneleet.enable = true;

  # nix-built OpenSSL (devshell Pythons, e.g. prek's clang-format hook) finds no CA bundle without it.
  environment.variables.SSL_CERT_FILE = "/etc/ssl/certs/ca-certificates.crt";
}
