{
  description = "pinax — runtime-agnostic standoff annotation, reference-web, and selective-study protocol for curated personal libraries";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      cargoToml = nixpkgs.lib.importTOML ./Cargo.toml;
    in
    {
      packages = forAllSystems (pkgs: rec {
        pinax = pkgs.rustPlatform.buildRustPackage {
          pname = "pinax";
          inherit (cargoToml.workspace.package) version;

          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates
              ./fixtures
            ];
          };

          cargoLock.lockFile = ./Cargo.lock;

          # nixpkgs builds aws-lc-sys, the TLS library behind `validate --wikidata`, against this.
          nativeBuildInputs = [ pkgs.pkg-config ];
          buildInputs = [ pkgs.aws-lc ];

          meta = {
            description = "Standoff annotation, reference-web, and selective-study protocol for curated personal libraries";
            license = pkgs.lib.licenses.mit;
            mainProgram = "pinax";
            platforms = pkgs.lib.platforms.unix;
          };
        };
        default = pinax;
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = [
            pkgs.rustc
            pkgs.cargo
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.bun
          ];

          env.RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });
    };
}
