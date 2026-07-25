{
  pkgs,
  rustPlatform ? pkgs.rustPlatform,
  gitShortSha ? "",
}:
let
  cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
in
rustPlatform.buildRustPackage {
  pname = cargoToml.package.name;
  version = cargoToml.package.version;
  src = pkgs.lib.cleanSource ./.;
  cargoLock = {
    lockFile = ./Cargo.lock;
  };
  GIT_SHORT_SHA = gitShortSha;
  nativeBuildInputs = [
    pkgs.pkg-config
  ];
  meta = with pkgs.lib; {
    description = "Diceware passphrase generator with selectable entropy sources";
    homepage = "https://github.com/trevorbernard/tumbler";
    license = licenses.mit;
    platforms = platforms.unix;
    maintainers = [
      {
        github = "trevorbernard";
        name = "Trevor Bernard";
        email = "trevor.bernard@pm.me";
      }
    ];
  };
}
