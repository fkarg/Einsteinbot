{ nixpkgs ? <nixpkgs> }:

let
  pkgs = import nixpkgs { };
  runtimeLibraries = pkgs.lib.makeLibraryPath [ pkgs.stdenv.cc.cc.lib pkgs.zlib ];
in
pkgs.mkShell {
  packages = [ pkgs.python3 pkgs.uv ];
  shellHook = ''
    export LD_LIBRARY_PATH="/run/opengl-driver/lib:${runtimeLibraries}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export EINSTEINBOT_TRAINING_VENV="$HOME/.cache/einsteinbot/torch-2.15.0-cu132-py${pkgs.python3.pythonVersion}"
    if [ -f "$EINSTEINBOT_TRAINING_VENV/bin/activate" ]; then
      source "$EINSTEINBOT_TRAINING_VENV/bin/activate"
    fi
  '';
}
