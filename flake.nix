{
  description = "gitea-buildkite-bridge: Buildkite builds for Gitea and Forgejo repositories";

  # nixpkgs is pinned to one commit here and by its hash in flake.lock.
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/a349d4b3ce421fa2a68b233bf13609665ebf0884";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      # Only what mise can't bring: mkShell's C compiler, the linker driver. Rust, mold
      # and the other tools come from mise.toml, so the tasks run the same with and
      # without Nix:
      #   nix develop -c mise run check
      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell { };
      });
    };
}
