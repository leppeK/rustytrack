{
  description = "rustytrack — lightweight 6DoF head tracking";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs:
        let
          guiLibs = with pkgs; [ libxkbcommon wayland libGL libx11 libxcursor libxi libxrandr ];
          rustytrack = pkgs.rustPlatform.buildRustPackage {
            pname = "rustytrack";
            version = "0.1.2";
            src = self;
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "rustytrack" "-p" "rustytrack-gui" "-p" "rt-linuxtrack" ];
            # Hardware/network tests run in CI; the sandbox has neither.
            doCheck = false;
            nativeBuildInputs = with pkgs; [ pkg-config makeWrapper rustPlatform.bindgenHook ];
            buildInputs = guiLibs;
            postInstall = ''
              install -Dm644 contrib/rustytrack.desktop $out/share/applications/rustytrack.desktop
              install -Dm644 contrib/icons/rustytrack.svg $out/share/icons/hicolor/scalable/apps/rustytrack.svg
            '';
            postFixup = ''
              wrapProgram $out/bin/rustytrack-gui \
                --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath guiLibs}
            '';
            meta = {
              description = "Lightweight 6DoF head tracking for flight and racing sims";
              license = with pkgs.lib.licenses; [ mit asl20 ];
              mainProgram = "rustytrack";
              platforms = pkgs.lib.platforms.linux;
            };
          };
        in
        {
          inherit rustytrack;
          default = rustytrack;
        });

      apps = forAll (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.rustytrack}/bin/rustytrack";
        };
        gui = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.rustytrack}/bin/rustytrack-gui";
        };
      });

      devShells = forAll (pkgs: { default = import ./shell.nix { inherit pkgs; }; });
    };
}
