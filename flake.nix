{
  description = "CADCraft: open-source computer-aided design app in Rust";

  inputs = {
    # CADCraft needs edition 2024 and rustc ≥ 1.95 (workspace `rust-version`), so the flake tracks unstable. Consumers on a
    # release channel that ships rustc ≥ 1.95 can retarget it: `inputs.cadcraft.inputs.nixpkgs.follows = "nixpkgs";`
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

    # Optional build input of the repository: the fonts that the build embeds when `CRAFT_FONTS_DIR`
    # is set. Official releases always build with them; without them everything works but some
    # scripts have no glyphs. Pinned to `craft-fonts-ref` in
    # .github/workflows/release.yml: when that moves, change the URL here and run
    # `nix flake update craft-fonts`.
    craft-fonts = {
      url = "github:storytold/craft-fonts/c1db6d1a8ed772191241c3d185e2104be84d8691";
      flake = false;
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      craft-fonts,
    }:
    let
      inherit (nixpkgs) lib;

      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];

      # The AppStream metadata carries a release date. The flake source's own commit date is
      # reproducible, unlike "now"; a tarball or dirty tree without one falls back to the epoch.
      buildDate =
        let
          d = self.lastModifiedDate or "";
        in
        if builtins.stringLength d >= 8 then
          "${builtins.substring 0 4 d}-${builtins.substring 4 2 d}-${builtins.substring 6 2 d}"
        else
          "1970-01-01";

      # The translations the build embeds, at the revision the release workflow uses: `craft-i18n.rev`
      # is the only pin, so there is nothing to bump here.
      craft-i18n = builtins.fetchGit {
        url = "https://github.com/storytold/craft-i18n";
        rev = lib.trim (builtins.readFile ./craft-i18n.rev);
        shallow = true;
      };

      packageArgs = {
        inherit craft-fonts craft-i18n buildDate;
      };

      forAllSystems = f: lib.genAttrs systems (system: f (import nixpkgs { inherit system; }) system);
    in
    {
      packages = forAllSystems (
        pkgs: _:
        let
          cadcraft = pkgs.callPackage ./nix/package.nix packageArgs;
        in
        {
          inherit cadcraft;
          default = cadcraft;
        }
      );

      # `nixpkgs.overlays = [ inputs.cadcraft.overlays.default ]` → `pkgs.cadcraft` everywhere.
      overlays.default = final: _prev: {
        cadcraft = final.callPackage ./nix/package.nix packageArgs;
      };

      apps = forAllSystems (
        _: system: {
          default = {
            type = "app";
            program = lib.getExe self.packages.${system}.cadcraft;
            meta.description = self.packages.${system}.cadcraft.meta.description;
          };
        }
      );

      devShells = forAllSystems (
        pkgs: system:
        let
          cadcraft = self.packages.${system}.cadcraft;
        in
        {
          default = pkgs.mkShell (
            {
              # The package's own native inputs, so `cargo build` in the shell needs no extra setup.
              inputsFrom = [ cadcraft ];
              packages = with pkgs; [
                cargo
                rustc
                clippy
                rustfmt
                rust-analyzer
              ];
              # `cargo run` dlopens the Vulkan loader, libwayland and libxkbcommon like the packaged binary.
              LD_LIBRARY_PATH = lib.makeLibraryPath cadcraft.passthru.runtimeLibs;
              RUST_BACKTRACE = "1";
            }
            // lib.optionalAttrs (craft-fonts != null) {
              # Embedded fonts in `cargo run` too; build.rs reads this as CRAFT_FONTS_DIR.
              CRAFT_FONTS_DIR = toString craft-fonts;
            }
            // {
              # Embedded translations in `cargo run` too; build.rs reads these.
              CRAFT_I18N_DIR = toString craft-i18n;
            }
          );
        }
      );

      checks = forAllSystems (
        pkgs: system: {
          cadcraft = self.packages.${system}.cadcraft;

          # `nix fmt` formats the tree; this keeps the Nix files formatted.
          formatting = pkgs.runCommand "cadcraft-nix-formatting" { nativeBuildInputs = [ pkgs.nixfmt ]; } ''
            nixfmt --check ${./flake.nix} ${./nix}
            touch $out
          '';
        }
      );

      # `nix fmt` formats the whole tree (treefmt-based, nixfmt for *.nix); explicit paths also work.
      formatter = forAllSystems (pkgs: _: pkgs.nixfmt-tree);
    };
}
