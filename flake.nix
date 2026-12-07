{
  description = "Learn and repeat file copies to local and network destinations";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      supportedSystems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "ferricp";
            version = self.dirtyShortRev or self.shortRev or "dirty";
            src = ./.;

            cargoLock.lockFile = ./Cargo.lock;

            meta = {
              description = "Learn and repeat file copies to local and network destinations";
              homepage = "https://github.com/algono/ferricp";
              mainProgram = "ferricp";
            };
          };
        });
    };
}