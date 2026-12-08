# granary: work laptop.
{ self, inputs, ... }:
{
  flake.nixosConfigurations.granary = inputs.nixpkgs.lib.nixosSystem {
    modules = [
      self.modules.nixos.core
      self.modules.nixos.desktop
      self.modules.nixos.laptop
      self.modules.nixos.encrypted-disk
      self.modules.nixos.secure-boot
      self.modules.nixos.work
      inputs.nixos-hardware.nixosModules.framework-intel-core-ultra-series3
      ./hardware.nix
      ./configuration.nix
      ./caffeine.nix
      # Resting out removing this as probable buggy behavior cause
      # ./fingerprint-led.nix
      ./keylightd.nix
      ./ttm-reclaim.nix
      {
        greeter.wallpaper = ./greeter-wallpaper.jpg;
        home-manager.users.guillaume.imports = [
          self.modules.homeManager.work-laptop
          ./easyeffects.nix
          {
            firefox.mainProfile = "Work";
            firefox.altProfile = "Perso";
          }
        ];
      }
    ];
  };
}
