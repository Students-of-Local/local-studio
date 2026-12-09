#!/usr/bin/env nu

const WEB_SCENE = "25-browser-panel"

def platform []: nothing -> string {
    match [$nu.os-info.name $nu.os-info.arch] {
        ["macos" "aarch64"] => "macos-arm64"
        ["linux" "x86_64"] => "linux-x64"
        [$os $arch] => { error make { msg: $"no release is built for ($os) ($arch)" } }
    }
}

def require-version [shown: string, version: string, what: string] {
    if $shown != $version {
        error make { msg: $"($what) shows version ($shown), not ($version) from Cargo.toml" }
    }
}

def linux [repo: path, version: string, asset: path, epoch: string] {
    let package = ($repo | path join "linux")
    let target = if ($env.CARGO_TARGET_DIR? | is-not-empty) { $env.CARGO_TARGET_DIR | path expand } else { $package | path join "target" }
    ^cargo build --release --locked --manifest-path ($package | path join "Cargo.toml")
    ^nu ($package | path join "bundle.nu") --profile release
    let release = ($target | path join "release")
    let app = ($release | path join "bundle" "local-studio")
    let launcher = (^nix build $"($package)#launcher" --no-link --print-out-paths | str trim)
    let built = (^patchelf --print-rpath $app | str trim | split row ":" | where { |path| $path starts-with "/nix/store/" })
    ^patchelf --set-rpath ($built | str join ":") $app
    let linked = (^patchelf --print-rpath $app | str trim | split row ":")
    let foreign = ($linked | where { |path| not ($path starts-with "/nix/store/") })
    if ($foreign | is-not-empty) {
        error make { msg: $"($app) would ship with runpath entries outside the bundled store, which the loader tries first on a user's machine: ($foreign | str join ' ')" }
    }
    let requisites = (^nix-store --query --requisites ...$linked (^patchelf --print-interpreter $app | str trim) $launcher)
    let closure = ($requisites | lines | sort | each { |path| $path | str substring 1.. })
    let stage = ($release | path join "stage")
    rm -r -f $stage
    mkdir $stage
    cp $launcher ($stage | path join "local-studio")
    ^tar --sort=name $"--mtime=@($epoch)" --owner=0 --group=0 --numeric-owner --hard-dereference --mode=u+w --transform "s,^,local-studio/,S" -cf - -C $stage local-studio -C $release bundle -C / ...$closure | ^gzip -n -9 | save --raw $asset
    rm -r $stage
    mkdir $stage
    ^tar -xzf $asset -C $stage
    let started = ($stage | path join "local-studio" "local-studio")
    let home = ($stage | path join "home")
    let shots = ($stage | path join "shots")
    mkdir $home
    let machine = ["-i" "PATH=/usr/local/bin:/usr/bin:/bin" $"HOME=($home)" "G_DEBUG=fatal-criticals"]
    let hidden = ["unshare" "--user" "--map-root-user" "--mount" "sh" "-c" "mount -t tmpfs none /nix && exec \"$@\"" "sh" $started]
    let shown = (^env ...$machine ...$hidden --version | str trim)
    require-version $shown $"local-studio ($version)" $"($asset) unpacked on a machine with an empty /nix"
    let display = (which xvfb-run | get 0.path)
    let bus = (which dbus-run-session | get 0.path)
    let session = (which dbus-daemon | get 0.path | path expand | path dirname | path dirname | path join "share" "dbus-1" "session.conf")
    ^env ...$machine $display -a $bus --config-file $session -- ...$hidden --snapshot $shots $WEB_SCENE
    if not ($shots | path join $"($WEB_SCENE).png" | path exists) {
        error make { msg: $"($asset) unpacked on a machine with an empty /nix did not render ($WEB_SCENE), the scene with the WebKit panel" }
    }
    rm -r $stage
}

def macos [repo: path, version: string, asset: path, untagged: bool] {
    let identity = ($env.LOCAL_STUDIO_SIGN_IDENTITY? | default "")
    let profile = ($env.LOCAL_STUDIO_NOTARY_PROFILE? | default "")
    let signed = ($identity | is-not-empty) and ($profile | is-not-empty)
    if not $signed and not $untagged {
        error make { msg: "a release is signed and notarized: set LOCAL_STUDIO_SIGN_IDENTITY (a Developer ID Application identity in the keychain) and LOCAL_STUDIO_NOTARY_PROFILE (a notarytool keychain profile)" }
    }
    ^nu ($repo | path join "macos" "build.nu") --configuration Release --identity (if $signed { $identity } else { "-" })
    let app = ($repo | path join "macos" "build" "Release" "LocalStudio.app")
    let plist = ($app | path join "Contents" "Info.plist")
    for key in ["CFBundleShortVersionString" "CFBundleVersion"] {
        require-version (^/usr/libexec/PlistBuddy -c $"Print :($key)" $plist | str trim) $version $"($plist) ($key)"
    }
    ^/usr/bin/codesign --verify --deep --strict $app
    if $signed {
        ^/usr/bin/ditto -c -k --keepParent $app $asset
        ^xcrun notarytool submit $asset --keychain-profile $profile --wait
        ^xcrun stapler staple $app
        ^xcrun stapler validate $app
        ^/usr/sbin/spctl -a -vv --type execute $app
        rm $asset
    }
    ^/usr/bin/ditto -c -k --keepParent $app $asset
}

def main [--untagged] {
    let repo = $env.FILE_PWD
    if ($env.EUKHE_BIN? | is-not-empty) {
        error make { msg: $"EUKHE_BIN is set \(($env.EUKHE_BIN)\): a release bundles only the eukhe pinned in eukhe.sha256; unset it" }
    }
    let dirty = (^git -C $repo status --porcelain | str trim)
    if ($dirty | is-not-empty) {
        error make { msg: $"the tree is not the commit: commit or remove\n($dirty)" }
    }
    let version = (open ($repo | path join "Cargo.toml") | get workspace.package.version)
    require-version (open ($repo | path join "controller" "package.json") | get version) $version "controller/package.json (the controller the app bundles)"
    let tags = (^git -C $repo tag --points-at HEAD | lines)
    if not $untagged and $"v($version)" not-in $tags {
        error make { msg: $"HEAD is not tagged v($version), the version in Cargo.toml \(tags here: ($tags | str join ' ')\): a release is cut from that tag; --untagged builds the same assets for a local look" }
    }
    let system = (platform)
    let name = (open ($repo | path join "assets.json") | get $system)
    let dist = ($repo | path join "dist")
    rm -r -f $dist
    mkdir $dist
    let asset = ($dist | path join $name)
    match $system {
        "macos-arm64" => { macos $repo $version $asset $untagged }
        _ => { linux $repo $version $asset (^git -C $repo log -1 --format=%ct | str trim) }
    }
    $"(open --raw $asset | hash sha256)  ($name)\n" | save -f ($dist | path join "SHA256SUMS")
    print $dist
}
