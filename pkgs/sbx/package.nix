# Throwaway Incus VMs to check out and run untrusted code in.
{ writeShellApplication, incus-lts }:

writeShellApplication {
  name = "sbx";
  runtimeInputs = [ incus-lts.client ];
  text = ''
    TOOLCHAINS=${./toolchains}
  ''
  + builtins.readFile ./sbx.sh;
}
