self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.omamic;
  package = self.packages.${pkgs.stdenv.hostPlatform.system}.omamic;
in
{
  options.services.omamic.enable = lib.mkEnableOption "the per-user omamic microphone service";
  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ package ];
    systemd.packages = [ package ];
    systemd.user.services.omamic.wantedBy = [ "default.target" ];
    networking.firewall.allowedUDPPorts = [
      47165
      5353
    ];
  };
}
