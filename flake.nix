{
  description = "pinax — runtime-agnostic standoff annotation, reference-web, and selective-study protocol for curated personal libraries";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Has Rust's standard library for Android, which nixpkgs builds only for the host.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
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

          cargoLock = {
            lockFile = ./Cargo.lock;
            # Goes with the patch in Cargo.toml.
            outputHashes."tiny_http-0.12.0" = "sha256-fiSf9KYqZC/DydelHn8ovAftHFuW8rsQ4UqGN/MrAzQ=";
          };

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

        # For `cargo tauri dev` and `cargo tauri build` in app/.
        desktop = pkgs.mkShell {
          packages = [
            pkgs.rustc
            pkgs.cargo
            pkgs.clippy
            pkgs.bun
            pkgs.cargo-tauri
          ]
          ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
            pkgs.pkg-config
            pkgs.wrapGAppsHook3
          ];
          buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
            pkgs.webkitgtk_4_1
            pkgs.librsvg
            pkgs.glib-networking
          ];
          # GTK's file dialog ends the app when it does not find its settings.
          shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            export XDG_DATA_DIRS="$GSETTINGS_SCHEMAS_PATH''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
          '';
        };

        # For `cargo tauri android build` in app/.
        android =
          let
            androidPkgs = import nixpkgs {
              inherit (pkgs.stdenv.hostPlatform) system;
              config = {
                allowUnfree = true;
                # https://developer.android.com/studio/terms
                android_sdk.accept_license = true;
              };
            };
            # Gradle cannot install what is missing here, so these have to be the versions it asks
            # for: `compileSdk` in app/gen/android (37) and in Tauri's own Android library (36), and
            # the build tools that the Android plugin for Gradle defaults to.
            sdk = androidPkgs.androidenv.composeAndroidPackages {
              platformVersions = [
                "36"
                "37.0"
              ];
              buildToolsVersions = [ "36.0.0" ];
              includeNDK = true;
            };
            sdkRoot = "${sdk.androidsdk}/libexec/android-sdk";
            rust = (rust-overlay.lib.mkRustBin { } pkgs).stable.latest.minimal.override {
              targets = [ "aarch64-linux-android" ];
            };
          in
          pkgs.mkShell {
            packages = [
              rust
              pkgs.bun
              pkgs.cargo-tauri
              pkgs.jdk17
              sdk.androidsdk
            ];
            env = {
              ANDROID_HOME = sdkRoot;
              NDK_HOME = "${sdkRoot}/ndk-bundle";
              JAVA_HOME = pkgs.jdk17.home;
            };
            # The older name of ANDROID_HOME. Gradle stops if it points to another SDK.
            shellHook = "unset ANDROID_SDK_ROOT";
          };
      });
    };
}
