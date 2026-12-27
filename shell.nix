{ pkgs ? import <nixpkgs> { } }:
let
  # Loaded at runtime by the GUI (rustytrack-gui).
  guiLibs = with pkgs; [
    libxkbcommon
    wayland
    libGL
    libx11
    libxcursor
    libxi
    libxrandr
  ];
in
pkgs.mkShell {
  packages = with pkgs; [ cargo rustc rustfmt clippy pkg-config llvmPackages.libclang linuxHeaders ];
  buildInputs = guiLibs;
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath guiLibs;
  LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
  BINDGEN_EXTRA_CLANG_ARGS = "-I${pkgs.glibc.dev}/include -I${pkgs.linuxHeaders}/include";
}
