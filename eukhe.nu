export def tag [repo: path]: nothing -> string {
    open ($repo | path join "Cargo.toml") | get workspace.dependencies.eukhe-client.tag
}

def platform []: nothing -> string {
    match [$nu.os-info.name $nu.os-info.arch] {
        ["macos" "aarch64"] => "darwin-arm64"
        ["linux" "x86_64"] => "linux-x64"
        ["linux" "aarch64"] => "linux-arm64"
        [$os $arch] => { error make { msg: $"Eukhe publishes no release for ($os) ($arch): set EUKHE_BIN to an eukhe built from the pinned tag" } }
    }
}

export def pins [repo: path]: nothing -> record<archive: string, archive_sha256: string, binary_sha256: string> {
    let pinned = (tag $repo)
    let version = ($pinned | str replace "eukhe-v" "")
    let expected = (["darwin-arm64" "linux-x64" "linux-arm64"] | each { |name| [$"eukhe-($version)-($name).tar.gz" $"eukhe-($version)-($name)/eukhe"] } | flatten)
    let lines = (open --raw ($repo | path join "eukhe.sha256") | lines)
    let rows = ($lines | parse --regex '^(?<hash>[0-9a-f]{64})  (?<file>\S+)$')
    if ($rows | length) != ($lines | length) or ($rows | get file) != $expected {
        error make { msg: $"eukhe.sha256 does not list exactly the archives and binaries of ($pinned), the tag pinned in Cargo.toml: after a pin bump, run `gh attestation verify <archive> --repo gildrb/eukhe` on each archive and commit its hashes" }
    }
    let stem = $"eukhe-($version)-(platform)"
    {
        archive: $"($stem).tar.gz"
        archive_sha256: ($rows | where file == $"($stem).tar.gz" | get hash.0)
        binary_sha256: ($rows | where file == $"($stem)/eukhe" | get hash.0)
    }
}

def fetch [repo: path, cache: path]: nothing -> path {
    let pinned = (tag $repo)
    let pin = (pins $repo)
    let archive = ($cache | path join $pin.archive)
    let cached = ($archive | path exists)
    if not ($cached and (open --raw $archive | hash sha256) == $pin.archive_sha256) {
        if $cached {
            print -e $"warning: cached ($archive) does not match eukhe.sha256: fetching it again"
        }
        mkdir $cache
        let url = $"https://github.com/gildrb/eukhe/releases/download/($pinned)/($pin.archive)"
        let download = $"($archive).partial"
        print -e $"fetching ($url)"
        http get --raw $url | save -f $download
        let actual = (open --raw $download | hash sha256)
        if $actual != $pin.archive_sha256 {
            rm -f $download
            error make { msg: $"($pin.archive): downloaded sha256 ($actual) is not the one committed in eukhe.sha256 \(($pin.archive_sha256)\)" }
        }
        mv -f $download $archive
    }
    let dir = ($cache | path join $pinned)
    let partial = $"($dir).partial"
    rm -r -f $partial
    mkdir $partial
    ^tar -xzf $archive -C $partial
    let actual = (open --raw ($partial | path join "eukhe") | hash sha256)
    if $actual != $pin.binary_sha256 {
        rm -r -f $partial
        error make { msg: $"($pin.archive): the eukhe inside has sha256 ($actual), not the one committed in eukhe.sha256 \(($pin.binary_sha256)\)" }
    }
    if ($dir | path exists) and (do { ^diff -r -q $dir $partial } | complete).exit_code == 0 {
        rm -r -f $partial
    } else {
        if ($dir | path exists) {
            print -e $"warning: cached ($dir) differs from the archive pinned in eukhe.sha256: replacing it"
            rm -r -f $dir
        }
        mv $partial $dir
    }
    $dir | path join "eukhe"
}

export def binary [repo: path, cache: path, --release]: nothing -> path {
    if ($env.EUKHE_BIN? | is-not-empty) {
        if $release {
            error make { msg: $"EUKHE_BIN is set \(($env.EUKHE_BIN)\): a release build bundles only the eukhe pinned in eukhe.sha256; unset it" }
        }
        print -e $"warning: EUKHE_BIN is set: bundling ($env.EUKHE_BIN) UNVERIFIED instead of the eukhe pinned in eukhe.sha256 \(development only\)"
        return ($env.EUKHE_BIN | path expand)
    }
    fetch $repo $cache
}

export def sidecars [eukhe: path]: nothing -> list<path> {
    mut dir = ($eukhe | path dirname)
    loop {
        if ($dir | path join "rlm" "pyproject.toml" | path exists) {
            break
        }
        let parent = ($dir | path dirname)
        if $parent == $dir {
            return []
        }
        $dir = $parent
    }
    let root = $dir
    ["rlm" "skills" "models.bundled.json"]
    | each { |name| $root | path join $name }
    | where { |source| $source | path exists }
}

export def copy-sidecar [source: path, target: path] {
    if ($source | path type) == "dir" {
        let excluded = [test uv.lock .venv __pycache__ .pytest_cache .ruff_cache .mypy_cache .git .DS_Store node_modules "*.pyc" "*.egg-info"]
        let excludes = ($excluded | each { |name| $"--exclude=($name)" })
        ^rsync -a ...$excludes $"($source)/" $"($target | path join ($source | path basename))/"
    } else {
        cp $source $target
    }
}
