#!/usr/bin/env nu

const assets = {
    macos-arm64: "LocalStudio-macos-arm64.zip"
    linux-x64: "local-studio-linux-x64.tar.gz"
    linux-arm64: "local-studio-linux-arm64.tar.gz"
}

const loaders = {
    linux-x64: "/lib64/ld-linux-x86-64.so.2"
    linux-arm64: "/lib/ld-linux-aarch64.so.1"
}

def platform []: nothing -> string {
    match [$nu.os-info.name $nu.os-info.arch] {
        ["macos" "aarch64"] => "macos-arm64"
        ["linux" "x86_64"] => "linux-x64"
        ["linux" "aarch64"] => "linux-arm64"
        [$os $arch] => { error make { msg: $"no release is built for ($os) ($arch)" } }
    }
}

def require-version [shown: string, version: string, what: string] {
    if $shown != $version {
        error make { msg: $"($what) shows version ($shown), not ($version) from Cargo.toml" }
    }
}

def linux [repo: path, version: string, system: string, asset: path, epoch: string] {
    let package = ($repo | path join "linux")
    let target = if ($env.CARGO_TARGET_DIR? | is-not-empty) { $env.CARGO_TARGET_DIR | path expand } else { $package | path join "target" }
    ^cargo build --release --locked --manifest-path ($package | path join "Cargo.toml")
    ^nu ($package | path join "bundle.nu") --profile release
    let built = ($target | path join "release" "local-studio")
    let bundle = ($target | path join "release" "bundle")
    let app = ($bundle | path join "local-studio")
    let loader = (^patchelf --print-interpreter $built | str trim)
    let libraries = (^patchelf --print-rpath $built | str trim)
    ^patchelf --set-interpreter ($loaders | get $system) --remove-rpath $app
    let store = ([(^patchelf --print-interpreter $app) (^patchelf --print-rpath $app)] | where { |line| $line | str contains "/nix/store" })
    if ($store | is-not-empty) {
        error make { msg: $"($app) still loads from /nix/store: ($store | str join ' ')" }
    }
    require-version (^$loader --library-path $libraries $app --version | str trim) $"local-studio ($version)" $app
    ^tar --sort=name $"--mtime=@($epoch)" --owner=0 --group=0 --numeric-owner --transform "s,^\\.,local-studio," -C $bundle -cf - . | ^gzip -n -9 | save --raw $asset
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
    let tags = (^git -C $repo tag --points-at HEAD | lines)
    if not $untagged and $"v($version)" not-in $tags {
        error make { msg: $"HEAD is not tagged v($version), the version in Cargo.toml \(tags here: ($tags | str join ' ')\): a release is cut from that tag; --untagged builds the same assets for a local look" }
    }
    let system = (platform)
    let name = ($assets | get $system)
    let dist = ($repo | path join "dist")
    rm -r -f $dist
    mkdir $dist
    let asset = ($dist | path join $name)
    match $system {
        "macos-arm64" => { macos $repo $version $asset $untagged }
        _ => { linux $repo $version $system $asset (^git -C $repo log -1 --format=%ct | str trim) }
    }
    $"(open --raw $asset | hash sha256)  ($name)\n" | save -f ($dist | path join "SHA256SUMS")
    print $dist
}
