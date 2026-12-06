{ lib, rustPlatform }:

rustPlatform.buildRustPackage {
  pname = "sway-auto-vrr";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./LICENSE ./README.md ./src ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  meta = {
    description = "Enable variable refresh rate on a Sway output while fullscreen";
    homepage = "https://github.com/p4block/sway-auto-vrr";
    license = lib.licenses.wtfpl;
    mainProgram = "sway-auto-vrr";
    platforms = lib.platforms.linux;
  };
}
