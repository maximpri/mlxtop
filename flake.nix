{
  description = "mlxtop terminal monitor for local inference servers";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
    in {
      packages = nixpkgs.lib.genAttrs systems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          mlxtop = pkgs.rustPlatform.buildRustPackage {
            pname = "mlxtop";
            version = manifest.package.version;
            src = self;
            cargoLock.lockFile = ./Cargo.lock;
            postPatch = ''
              substituteInPlace src/tests/host.rs \
                --replace-fail /usr/bin/printf "${pkgs.coreutils}/bin/printf"
            '';
            postInstall = ''
              install -Dm644 scripts/record_usage.py "$out/share/mlxtop/record_usage.py"
            '';
            meta = {
              inherit (manifest.package) description;
              homepage = manifest.package.repository;
              license = pkgs.lib.licenses.mit;
              mainProgram = "mlxtop";
              platforms = systems;
            };
          };
        in { inherit mlxtop; default = mlxtop; });
    };
}
