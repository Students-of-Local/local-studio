{
  description = "Local Studio for Linux: GTK4 + libadwaita development shell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      rust-overlay,
      ...
    }:
    let
      inherit (nixpkgs) lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems =
        f:
        lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );
      perSystem = forAllSystems (
        pkgs:
        let
          rust = pkgs.rust-bin.stable."1.98.1".minimal.override {
            extensions = [
              "rustfmt"
              "clippy"
            ];
          };
          fonts = pkgs.makeFontsConf {
            fontDirectories = [
              pkgs.adwaita-fonts
              pkgs.cantarell-fonts
              pkgs.dejavu_fonts
              pkgs.noto-fonts-color-emoji
            ];
          };
          schemas = [
            pkgs.gtk4
            pkgs.gsettings-desktop-schemas
          ];
          data = "${
            lib.concatMapStringsSep ":" (pkg: "${pkg}/share/gsettings-schemas/${pkg.name}") schemas
          }:${pkgs.adwaita-icon-theme}/share:${pkgs.hicolor-icon-theme}/share";
          modules = "${pkgs.glib-networking}/lib/gio/modules";
          bundled = path: "$here${path}";
        in
        {
          launcher = pkgs.writeScript "local-studio" ''
            #!/bin/sh
            here=$(dirname "$(readlink -f "$0")")
            loader="${bundled pkgs.stdenv.cc.bintools.dynamicLinker}"
            if [ "$1" = --allow-on-ubuntu ]; then
              printf 'abi <abi/4.0>,\ninclude <tunables/global>\nprofile local-studio "%s/nix/store/*/lib/%s" flags=(unconfined) {\n  userns,\n}\n' "$here" "''${loader##*/}" > /etc/apparmor.d/local-studio || exit 1
              exec apparmor_parser -r /etc/apparmor.d/local-studio
            fi
            export XDG_DATA_DIRS="${data}:''${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
            export GIO_EXTRA_MODULES="${modules}"
            export FONTCONFIG_FILE="${fonts}"
            export GST_PLUGIN_SYSTEM_PATH_1_0="${
              lib.makeSearchPathOutput "out" "lib/gstreamer-1.0" [
                pkgs.gst_all_1.gstreamer
                pkgs.gst_all_1.gst-plugins-base
                pkgs.gst_all_1.gst-plugins-good
              ]
            }"
            set -- "$here/bundle/local-studio" "$@"
            if [ -d /nix/store ]; then
              set -- --overlay-src /nix/store --overlay-src "$here/nix/store" --ro-overlay /nix/store "$@"
            else
              set -- --ro-bind "$here/nix" /nix "$@"
            fi
            for entry in /*; do
              set -- --dev-bind-try "$entry" "$entry" "$@"
            done
            libraries="${
              lib.concatMapStringsSep ":" (pkg: bundled "${lib.getLib pkg}/lib") [
                pkgs.libselinux
                pkgs.libcap
                pkgs.pcre2
                pkgs.stdenv.cc.cc.libgcc
                pkgs.glibc
              ]
            }"
            bwrap="${bundled "${pkgs.bubblewrap}/bin/bwrap"}"
            if grep -qs 1 /proc/sys/kernel/apparmor_restrict_unprivileged_userns &&
              ! "$loader" --library-path "$libraries" "$bwrap" --dev-bind / / true 2> /dev/null &&
              { [ -t 2 ] || [ -z "$DISPLAY$WAYLAND_DISPLAY" ] || ! pkexec "$here/local-studio" --allow-on-ubuntu; }; then
              echo "Ubuntu does not let Local Studio start its own sandbox yet. Allow it once, then start it again:" >&2
              echo "  sudo '$here/local-studio' --allow-on-ubuntu" >&2
              exit 1
            fi
            "$loader" --library-path "$libraries" "$bwrap" "$@"
            status=$?
            [ "$status" = 75 ] && exec "$here/local-studio"
            exit "$status"
          '';
          shell = pkgs.mkShell {
            packages = [
              rust
              pkgs.pkg-config
              pkgs.clang
              pkgs.git
              pkgs.zig_0_15
              pkgs.xvfb-run
              pkgs.xvfb
              pkgs.dbus
              pkgs.at-spi2-core
              pkgs.xwd
              pkgs.rsync
              pkgs.bun
              pkgs.patchelf
            ];
            buildInputs = [
              pkgs.gtk4
              pkgs.libadwaita
              pkgs.glib
              pkgs.webkitgtk_6_0
              pkgs.glib-networking
              pkgs.gst_all_1.gstreamer
              pkgs.gst_all_1.gst-plugins-base
              pkgs.gst_all_1.gst-plugins-good
              pkgs.adwaita-icon-theme
              pkgs.hicolor-icon-theme
              pkgs.gsettings-desktop-schemas
            ];
            env.FONTCONFIG_FILE = "${fonts}";
            env.GIO_EXTRA_MODULES = modules;
            env.CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-Clinker-features=-lld";
            shellHook = ''
              export XDG_DATA_DIRS="${data}''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
            '';
          };
        }
      );
    in
    {
      devShells = lib.mapAttrs (_: system: { default = system.shell; }) perSystem;
      packages = lib.mapAttrs (_: system: { inherit (system) launcher; }) perSystem;
    };
}
