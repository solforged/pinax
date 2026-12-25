{
  description = "pinax, a reader and annotation protocol for curated personal libraries";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Rust for Android, which nixpkgs' rustc has no standard library for.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      inherit (nixpkgs) lib;
      systems = [
        "aarch64-darwin"
        "x86_64-linux"
        "aarch64-linux"
      ];

      default =
        pkgs:
        pkgs.mkShell {
          packages = [
            pkgs.rustc
            pkgs.cargo
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.bun
            pkgs.uv
            pkgs.cargo-tauri
          ]
          # What Tauri's desktop app links on Linux.
          ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [
            pkgs.pkg-config
            pkgs.webkitgtk_4_1
            pkgs.librsvg
            pkgs.glib-networking
          ];

          env.RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };

      # Builds the Android app. Apart from the default shell because the SDK is large, and because entering it
      # accepts Google's license: https://developer.android.com/studio/terms
      android =
        system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
            config = {
              allowUnfree = true;
              android_sdk.accept_license = true;
            };
          };
          buildTools = "36.0.0";
          sdk = pkgs.androidenv.composeAndroidPackages {
            platformVersions = [
              "36"
              "37.0"
            ];
            buildToolsVersions = [ buildTools ];
            includeNDK = true;
          };
          sdkRoot = "${sdk.androidsdk}/libexec/android-sdk";
        in
        pkgs.mkShell {
          packages = [
            (pkgs.rust-bin.stable.latest.default.override { targets = [ "aarch64-linux-android" ]; })
            pkgs.bun
            pkgs.cargo-tauri
            pkgs.jdk17
            sdk.androidsdk
          ];

          env = {
            ANDROID_HOME = sdkRoot;
            NDK_HOME = "${sdkRoot}/ndk-bundle";
            JAVA_HOME = pkgs.jdk17.home;
          }
          // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            # The aapt2 that Gradle downloads does not run on NixOS.
            GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdkRoot}/build-tools/${buildTools}/aapt2";
          };
        };
    in
    {
      devShells = lib.genAttrs systems (
        system:
        {
          default = default nixpkgs.legacyPackages.${system};
        }
        # Google has no SDK for Linux on ARM.
        // lib.optionalAttrs (system != "aarch64-linux") {
          android = android system;
        }
      );
    };
}
