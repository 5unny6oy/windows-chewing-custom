{
  buildNpmPackage,
  cargo-tauri,
  crane,
  lib,
  llvmMingw,
  writeText,
}:
let
  fs = lib.fileset;
  version = (builtins.fromJSON (builtins.readFile ./package.json)).version;
  craneWithToolchain = crane.overrideToolchain (
    p:
    p.rust-bin.stable.latest.default.override {
      targets = [
        "x86_64-pc-windows-gnullvm"
      ];
    }
  );
  craneLib = craneWithToolchain.overrideScope (
    final: prev: {
      stdenvSelector = p: p.clangStdenv;
    }
  );
  frontend = buildNpmPackage {
    pname = "prefs-frontend";
    inherit version;
    src = fs.toSource {
      root = ./.;
      fileset = fs.unions [
        ./index.html
        ./package.json
        ./package-lock.json
        ./tsconfig.json
        ./tsconfig.node.json
        ./vite.config.ts
        ./public
        ./src
      ];
    };
    npmDepsHash = "sha256-rnpKDYdhHwgJ/4gLFhyeIDYsvSo6a1gWCQLj9dqqGCM=";
    installPhase = ''
      runHook preInstall
      mkdir -p $out
      cp -r dist/. $out/
      runHook postInstall
    '';
  };
  cargoLock = ./src-tauri/Cargo.lock;
  cargoVendorDir = craneLib.vendorCargoDeps { inherit cargoLock; };
  common = {
    inherit cargoLock cargoVendorDir version;
    strictDeps = true;
    RUSTFLAGS = "-Ctarget-feature=+crt-static";
    CARGO_BUILD_TARGET = "x86_64-pc-windows-gnullvm";
    nativeBuildInputs = [
      llvmMingw
      cargo-tauri
    ];
  };
  cargoArtifacts = craneLib.buildDepsOnly (
    common
    // {
      pname = "prefs-deps";
      src = ./src-tauri;
    }
  );
  tauriConfig = writeText "tauri-override.json" (
    builtins.toJSON {
      build = {
        frontendDist = "${frontend}";
        beforeBuildCommand = "";
      };
    }
  );
in
craneLib.buildPackage (
  common
  // {
    inherit cargoArtifacts;
    pname = "windows-chewing-preferences";
    src = fs.toSource {
      root = ./.;
      fileset = fs.unions [
        ./src-tauri
      ];
    };

    buildPhaseCargoCommand = ''
      cargo tauri build -c ${tauriConfig}
    '';
    installPhaseCommand = ''
      mkdir $out
      cp src-tauri/target/x86_64-pc-windows-gnullvm/release/*.exe $out/
      cp src-tauri/target/x86_64-pc-windows-gnullvm/release/*.dll $out/
    '';
    doNotPostBuildInstallCargoBinaries = true;
    doCheck = false;
  }
)
