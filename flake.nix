{
  description = "Moltis - Personal AI gateway inspired by OpenClaw";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
  };

  outputs = {
    self,
    nixpkgs,
    flake-utils,
    rust-overlay,
    crane,
  }:
    flake-utils.lib.eachDefaultSystem (
      system: let
        overlays = [(import rust-overlay)];
        pkgs = import nixpkgs {
          inherit system overlays;
        };
        nightly = "2025-11-30";
        wasmCraneLib =
          (crane.mkLib pkgs).overrideToolchain
          (
            p:
              p.rust-bin.nightly.${nightly}.default.override {
                targets = ["wasm32-wasip2"];
              }
          );

        # Pinned nightly to avoid recursion limit overflow in matrix-sdk
        # Latest nightly (2026-04) has query depth changes that break matrix-sdk 0.16
        rustToolchain = pkgs.rust-bin.nightly.${nightly}.default;

        rustPlatform = pkgs.makeRustPlatform {
          cargo = rustToolchain;
          rustc = rustToolchain;
        };

        # Create a clean source that includes necessary files and the wit directory
        src = pkgs.lib.cleanSourceWith {
          src = ./.;
          filter = path: type:
            (pkgs.lib.cleanSourceFilter path type)
            || (builtins.match ".*/wit.*" path != null);
        };

        moltis-wasm-tools = wasmCraneLib.buildPackage {
          inherit src;
          pname = "moltis-wasm-tools";
          doCheck = false;
          cargoExtraArgs = "--target wasm32-wasip2 -p moltis-wasm-calc -p moltis-wasm-web-fetch -p moltis-wasm-web-search ";
          nativeBuildInputs = with pkgs;
            [
              rustPlatform.bindgenHook
              cmake
              perl
              pkg-config
            ]
            ++ pkgs.lib.optionals pkgs.stdenv.isDarwin [
              pkgs.libiconv
            ];
        };

        moltis-web-assets = pkgs.buildNpmPackage {
          pname = "moltis-web-assets";
          version = "0.1.0";
          src = pkgs.lib.fileset.toSource {
            root = ./crates/web;
            fileset = pkgs.lib.fileset.unions [
              ./crates/web/ui
              ./crates/web/src/assets
            ];
          };
          npmRoot = "ui";
          npmDeps = pkgs.importNpmLock {
            npmRoot = ./crates/web/ui;
          };
          npmConfigHook = pkgs.importNpmLock.npmConfigHook;
          npmFlags = ["--ignore-scripts"];
          nativeBuildInputs =
            [pkgs.tailwindcss_4]
            ++ pkgs.lib.optionals pkgs.stdenv.isLinux [pkgs.autoPatchelfHook];
          buildInputs = pkgs.lib.optionals pkgs.stdenv.isLinux [pkgs.stdenv.cc.cc.lib];
          dontAutoPatchelf = true;
          buildPhase = ''
            runHook preBuild
            ${pkgs.lib.optionalString pkgs.stdenv.isLinux ''
              autoPatchelf ui/node_modules
            ''}
            pushd ui
            npm run build
            "${pkgs.tailwindcss_4}/bin/tailwindcss" -i input.css -o ../src/assets/css/style.css
            cp ../src/assets/css/style.css ../src/assets/style.css
            npm run build:sw
            popd
            runHook postBuild
          '';
          installPhase = ''
            runHook preInstall
            mkdir -p "$out/css"
            cp -r src/assets/dist "$out/dist"
            cp src/assets/css/style.css "$out/css/style.css"
            cp src/assets/style.css "$out/style.css"
            cp src/assets/sw.js "$out/sw.js"
            runHook postInstall
          '';
        };
      in {
        packages.web-assets = moltis-web-assets;

        packages.default = rustPlatform.buildRustPackage {
          pname = "moltis";
          version = "0.1.0";
          inherit src;
          doCheck = false;

          buildFeatures = [
            "embedded-assets"
            "embedded-wasm"
          ];
          preBuild = ''
            mkdir -p target/wasm32-wasip2/release/
            ln -s ${moltis-wasm-tools}/lib/* target/wasm32-wasip2/release/
            mkdir -p crates/web/src/assets/css
            rm -rf crates/web/src/assets/dist
            cp -r ${moltis-web-assets}/dist crates/web/src/assets/dist
            cp ${moltis-web-assets}/css/style.css crates/web/src/assets/css/style.css
            cp ${moltis-web-assets}/style.css crates/web/src/assets/style.css
            cp ${moltis-web-assets}/sw.js crates/web/src/assets/sw.js
          '';
          cargoLock = {
            lockFile = ./Cargo.lock;
            outputHashes = {
              "moonkit-schedule-0.1.0" = "sha256-zH4mXfyMdREDrGIEXVAAeRYyhLKsfiy/6u91VvZAIRU=";
              "sheprd-machine-protocol-0.1.0" = "sha256-w6yc6YSWTn932fkBB3rbvo11qh2oyMjr0oNkxHv2Tfk=";
              "sqlx-core-0.8.6" = "sha256-iZZlJ8YGlM1YUEGitK4aZH68tmg3y+gAVysXS8B+DW8=";
              "wacore-0.6.0" = "sha256-gjb3Lt0hMF5unxT8xTYX282wxi4aik7Vx0blxYzGF4w=";
              "zvec-rust-0.6.0" = "sha256-10JztaOrXQ7yPABMf5rYB3gTelWsYtclnLBW3O29Gns=";
            };
          };
          nativeBuildInputs = with pkgs; [
            rustPlatform.bindgenHook
            cmake
            perl
            pkg-config
          ];
          cargoBuildFlags = ["--bin" "moltis"];
          MOLTIS_VERSION = toString (self.shortRev or self.dirtyShortRev or self.lastModified or "nix");

          meta = with pkgs.lib; {
            description = "Personal AI gateway inspired by OpenClaw";
            homepage = "https://www.moltis.org/";
            license = licenses.mit;
            mainProgram = "moltis";
          };
        };

        devShells.default = pkgs.mkShell {
          buildInputs = with pkgs; [
            rustPlatform.bindgenHook
            pkgs.rust-bin.nightly.${nightly}.default
            rust-analyzer
            cmake
            perl
            pkg-config
            nodejs
            tailwindcss_4
          ];
        };
      }
    );
}
