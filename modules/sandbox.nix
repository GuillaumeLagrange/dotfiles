# sandbox: Incus VMs for untrusted code, driven by `sbx`.
{
  flake.modules.nixos.sandbox =
    { pkgs, ... }:
    {
      virtualisation.incus = {
        enable = true;
        # Re-applied on every change, never removes what it no longer lists.
        preseed = {
          storage_pools = [
            {
              name = "default";
              driver = "dir";
            }
          ];
          networks = [
            {
              name = "sbxbr0";
              type = "bridge";
              config = {
                "ipv4.address" = "10.231.42.1/24";
                "ipv4.nat" = "true";
                # Only IPv4 to filter below.
                "ipv6.address" = "none";
              };
            }
          ];
          profiles = [
            {
              name = "sbx";
              description = "Throwaway VM for untrusted code";
              config = {
                "limits.cpu" = "4";
                "limits.memory" = "8GiB";
              };
              devices = {
                eth0 = {
                  type = "nic";
                  network = "sbxbr0";
                  name = "eth0";
                  # VMs on the bridge cannot reach each other.
                  "security.port_isolation" = "true";
                };
                root = {
                  type = "disk";
                  path = "/";
                  pool = "default";
                  size = "30GiB";
                };
              };
            }
          ];
        };
      };

      # Root-equivalent, like the docker group.
      users.users.guillaume.extraGroups = [ "incus-admin" ];
      # Incus requires the nftables firewall.
      networking.nftables.enable = true;

      # From the VMs, the host answers DHCP and DNS only: none of its services.
      networking.firewall.interfaces.sbxbr0 = {
        allowedUDPPorts = [
          53
          67
        ];
        allowedTCPPorts = [ 53 ];
      };
      # Internet only: no LAN, VPN, Tailscale or link-local (cloud metadata) address.
      networking.nftables.tables.sbx = {
        family = "inet";
        content = ''
          chain forward {
            type filter hook forward priority filter; policy accept;
            iifname "sbxbr0" ip daddr { 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10, 169.254.0.0/16 } reject with icmpx admin-prohibited
            iifname "sbxbr0" meta nfproto ipv6 reject with icmpx admin-prohibited
          }
        '';
      };
      # Docker otherwise sets the FORWARD policy to drop, which cuts the VMs off.
      virtualisation.docker.daemon.settings.ip-forward-no-drop = true;

      environment.systemPackages = [ pkgs.sbx ];
    };
}
