{
  description = "Learn and repeat file copies to local and network destinations";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      # x86_64-darwin is omitted: nixos-unstable no longer supports it.
      supportedSystems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;

      # Updated automatically by .github/workflows/release.yml
      # An empty hash (no release asset yet) disables that binary package.
      releaseVersion = "0.3.1";
      binaryAssets = {
        x86_64-linux = {
          url = "https://github.com/algono/ferricp/releases/download/v${releaseVersion}/ferricp-${releaseVersion}-linux-x86_64.tar.gz";
          hash = "sha256-6sv39SDvwfpqX+AxQbB4t5og5QMvA+LbgejXw4kKaCo=";
        };
        aarch64-linux = {
          url = "https://github.com/algono/ferricp/releases/download/v${releaseVersion}/ferricp-${releaseVersion}-linux-aarch64.tar.gz";
          hash = "sha256-oyPvVvmuH8uSjEM91PeYrcSj+Ho2zQIrOGc/QWUoKZY=";
        };
      };
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          meta = {
            description = "Learn and repeat file copies to local and network destinations";
            homepage = "https://github.com/algono/ferricp";
            mainProgram = "ferricp";
          };

          source = pkgs.rustPlatform.buildRustPackage {
            pname = "ferricp";
            version = self.dirtyShortRev or self.shortRev or "dirty";
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;
            inherit meta;
          };

          binaryPackages = pkgs.lib.optionalAttrs (builtins.hasAttr system binaryAssets && binaryAssets.${system}.hash != "") {
            binary = pkgs.stdenvNoCC.mkDerivation {
              pname = "ferricp";
              version = releaseVersion;
              src = pkgs.fetchurl {
                inherit (binaryAssets.${system}) url hash;
              };
              sourceRoot = ".";
              dontConfigure = true;
              dontBuild = true;
              dontStrip = true;
              installPhase = ''
                runHook preInstall
                install -Dm755 ferricp "$out/bin/ferricp"
                install -Dm755 fcp "$out/bin/fcp"
                runHook postInstall
              '';
              meta = meta // {
                platforms = [ system ];
              };
            };
          };
        in
        {
          inherit source;
          default = binaryPackages.binary or source;
        }
        // binaryPackages);
    };
}
