let
  sources = import ./npins;
  chewing-nix = import sources.chewing-nix { inherit pkgs; };
  crane = import sources.crane { inherit pkgs; };
  llvmMingw = chewing-nix.llvmMingw;
  rust-overlay = import sources.rust-overlay;
  pkgs = import sources.nixpkgs { overlays = [ rust-overlay ]; } // {
    inherit llvmMingw crane;
  };
in
{
  exe = pkgs.lib.callPackageWith pkgs ./package.nix { };
}
