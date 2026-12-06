# sway-auto-vrr

Enable variable refresh rate (VRR) on one Sway output while a fullscreen window is visible. The default output is `eDP-1`, a common name for an internal laptop panel. Switching away from a fullscreen workspace, leaving fullscreen, or closing the fullscreen window turns VRR off. A browser video counts when Sway reports its window as fullscreen.

The daemon listens to Sway IPC events and works with Sway and SwayFX. The output must support adaptive sync.

## Install

Build and install from this checkout with a current Rust toolchain and Cargo.

```sh
cargo install --locked --path .
```

Run it from a terminal inside Sway to see actions as they happen.

```sh
SWAY_AUTO_VRR_LOG=1 "$HOME/.cargo/bin/sway-auto-vrr"
```

Set `SWAY_AUTO_VRR_OUTPUT` to a different connector name if needed. Use `swaymsg -t get_outputs` to find the connector and check its `adaptive_sync_status` field. Action logs report when Sway accepts a command. The output status shows whether Sway applied it.

## Start with Sway

Add these lines to your Sway config. Use the same connector in both places if you change the default.

```text
output eDP-1 adaptive_sync off
exec env SWAY_AUTO_VRR_OUTPUT=eDP-1 ~/.cargo/bin/sway-auto-vrr
```

The program starts with the next Sway session. If you stop the foreground process while VRR is on, run `swaymsg output eDP-1 adaptive_sync off` to reset it.

## NixOS

If your Sway session starts `sway-session.target`, you can use a systemd user service instead of the `exec` line. Point `callPackage` to this checkout and include the `output` line above in your Sway config.

```nix
{ config, pkgs, ... }:

let
  autoVrr = pkgs.callPackage ./sway-auto-vrr/package.nix { };
  output = "eDP-1";
in
{
  systemd.user.services.sway-auto-vrr = {
    description = "Enable adaptive sync for fullscreen windows";
    wantedBy = [ "sway-session.target" ];
    partOf = [ "sway-session.target" ];
    environment = {
      SWAY_AUTO_VRR_OUTPUT = output;
      SWAY_AUTO_VRR_LOG = "1";
    };
    serviceConfig = {
      ExecStart = "${autoVrr}/bin/sway-auto-vrr";
      ExecStopPost = "-${config.programs.sway.package}/bin/swaymsg -q output ${output} adaptive_sync off";
      Restart = "on-failure";
      RestartSec = 5;
    };
  };
}
```

Follow the service log with `journalctl --user -fu sway-auto-vrr.service`.

## License

[WTFPL version 2](LICENSE).
