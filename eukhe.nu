export def tag [repo: path]: nothing -> string {
    open ($repo | path join "Cargo.toml") | get workspace.dependencies.eukhe-client.tag
}

export def cargo-target [dir: path]: nothing -> path {
    if ($env.CARGO_TARGET_DIR? | is-not-empty) { $env.CARGO_TARGET_DIR | path expand } else { $dir | path join "target" }
}

def platform []: nothing -> string {
    match [$nu.os-info.name $nu.os-info.arch] {
        ["macos" "aarch64"] => "darwin-arm64"
        ["linux" "x86_64"] => "linux-x64"
        ["linux" "aarch64"] => "linux-arm64"
        [$os $arch] => { error make { msg: $"Eukhe publishes no release for ($os) ($arch): set EUKHE_BIN to an eukhe built from the pinned tag" } }
    }
}

const platforms = ["darwin-arm64" "linux-x64" "linux-arm64"]

export def pins [repo: path]: nothing -> record<archive: string, archive_sha256: string, binary_sha256: string> {
    let pinned = (tag $repo)
    let version = ($pinned | str replace "eukhe-v" "")
    let expected = ($platforms | each { |name| [$"eukhe-($version)-($name).tar.gz" $"eukhe-($version)-($name)/eukhe"] } | flatten)
    let lines = (open --raw ($repo | path join "eukhe.sha256") | lines)
    let rows = ($lines | parse --regex '^(?<hash>[0-9a-f]{64})  (?<file>\S+)$')
    if ($rows | length) != ($lines | length) or ($rows | get file) != $expected {
        error make { msg: $"eukhe.sha256 does not list exactly the archives and binaries of ($pinned), the tag pinned in Cargo.toml: after a pin bump, run `nu -c 'use eukhe.nu; eukhe pin .'` and commit eukhe.sha256" }
    }
    let stem = $"eukhe-($version)-(platform)"
    {
        archive: $"($stem).tar.gz"
        archive_sha256: ($rows | where file == $"($stem).tar.gz" | get hash.0)
        binary_sha256: ($rows | where file == $"($stem)/eukhe" | get hash.0)
    }
}

def download [url: string, file: path] {
    ^curl --fail --location --silent --show-error --speed-limit 1000 --speed-time 60 --output $file $url
}

export def pin [repo: path] {
    let pinned = (tag $repo)
    let version = ($pinned | str replace "eukhe-v" "")
    let scratch = (mktemp -d)
    let lines = try {
        $platforms | each { |name|
            let stem = $"eukhe-($version)-($name)"
            let archive = ($scratch | path join $"($stem).tar.gz")
            download $"https://github.com/gildrb/eukhe/releases/download/($pinned)/($stem).tar.gz" $archive
            ^gh attestation verify $archive --repo gildrb/eukhe
            [$"(open --raw $archive | hash sha256)  ($stem).tar.gz" $"(^tar -xzOf $archive eukhe | hash sha256)  ($stem)/eukhe"]
        } | flatten
    } catch { |err|
        rm -r -f $scratch
        error make { msg: $"eukhe.sha256 is unchanged: ($err.msg)" }
    }
    rm -r -f $scratch
    $"($lines | str join "\n")\n" | save -f ($repo | path join "eukhe.sha256")
}

def tree [root: path]: nothing -> list<string> {
    glob ($root | path join "**")
    | where { |entry| $entry != $root }
    | each { |entry|
        let info = (ls -l -D $entry | first)
        let content = match $info.type {
            "file" => (open --raw $entry | hash sha256)
            "symlink" => $info.target
            _ => ""
        }
        $"($entry | path relative-to $root) ($info.type) ($info.mode) ($content)"
    }
    | sort
}

def fetch [repo: path, cache: path]: nothing -> path {
    let pinned = (tag $repo)
    let pin = (pins $repo)
    mkdir $cache
    let archive = ($cache | path join $pin.archive)
    let cached = ($archive | path exists)
    let source = if $cached { $archive } else {
        let url = $"https://github.com/gildrb/eukhe/releases/download/($pinned)/($pin.archive)"
        let download = (mktemp --tmpdir-path $cache $"($pin.archive).XXXXXX")
        print -e $"fetching ($url)"
        download $url $download
        $download
    }
    let actual = (open --raw $source | hash sha256)
    if $actual != $pin.archive_sha256 {
        if not $cached {
            rm -f $source
        }
        error make { msg: $"($source) has sha256 ($actual), not the one committed in eukhe.sha256 \(($pin.archive_sha256)\)(if $cached { ': remove it to fetch the archive again' })" }
    }
    if not $cached {
        mv -f $source $archive
    }
    let dir = ($cache | path join $pinned)
    let fresh = (mktemp -d --tmpdir-path $cache $"($pinned).XXXXXX")
    let unpacked = (^tar -xpzf $archive -C $fresh | complete)
    let problem = if $unpacked.exit_code != 0 {
        $"($archive) does not unpack: ($unpacked.stderr)"
    } else {
        let inside = (open --raw ($fresh | path join "eukhe") | hash sha256)
        if $inside != $pin.binary_sha256 {
            $"($pin.archive): the eukhe inside has sha256 ($inside), not the one committed in eukhe.sha256 \(($pin.binary_sha256)\)"
        } else {
            if not ($dir | path exists) {
                mv $fresh $dir
                let nested = ($dir | path join ($fresh | path basename))
                if ($nested | path exists) {
                    mv $nested $fresh
                }
            }
            if ($fresh | path exists) and (tree $dir) != (tree $fresh) {
                $"($dir) is not what ($archive) unpacks to: remove it to unpack the archive again"
            }
        }
    }
    rm -r -f $fresh
    if $problem != null {
        error make { msg: $problem }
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

const REFUSED = "eukhe/refused"
const UNIT = "eukhe-update"

def latest []: nothing -> string {
    ^gh api repos/gildrb/eukhe/releases/latest --jq .tag_name | str trim
}

def follower [repo: path]: nothing -> path {
    let tree = ($env.XDG_CACHE_HOME? | default ($nu.home-dir | path join ".cache") | path join "local-studio-eukhe")
    if not ($tree | path exists) {
        ^git -C $repo worktree add --quiet --detach $tree origin/main
    }
    $tree
}

def main [] {
    print $"pinned here: (tag $env.FILE_PWD), newest release: (latest)"
}

def "main update" [] {
    let tree = (follower $env.FILE_PWD)
    cd $tree
    ^git fetch --quiet origin main
    let newest = (latest)
    let subject = $"eukhe: pin ($newest)"
    let base = (^git rev-parse origin/main | str trim)
    let refused = (do { ^git log -1 --since=1.day "--format=%P %s" $REFUSED } | complete | get stdout | str trim)
    if $refused == $"($base) ($subject)" {
        error make { msg: $"($newest) was refused on main ($base) less than a day ago: fix it from branch ($REFUSED), which holds the pin commit; `journalctl --user -u ($UNIT)` holds the gate's verdict" }
    }
    ^git checkout --quiet --force --detach origin/main
    let pinned = (tag $tree)
    if $pinned == $newest {
        print $"main pins ($newest), the newest release"
        return
    }
    let manifest = (open --raw Cargo.toml | str replace --all $'tag = "($pinned)"' $'tag = "($newest)"')
    $manifest | save -f Cargo.toml
    ^cargo update --workspace
    ^cargo update --workspace --manifest-path linux/Cargo.toml
    pin $tree
    ^git commit --quiet --no-verify --all --message $subject
    let target = $env.CARGO_TARGET_DIR
    let gate = ($target | path join "gate")
    let eukhe = (open --raw Cargo.lock | from toml | get package | where { |package| ($package.source? | default "") =~ "gildrb/eukhe" } | each { |package| [--package $package.name] } | flatten)
    with-env { CARGO_TARGET_DIR: $gate } { ^cargo clean --workspace ...$eukhe }
    with-env { CARGO_TARGET_DIR: ($gate | path join "linux") } { ^cargo clean --workspace ...$eukhe --package local-studio-core --manifest-path linux/Cargo.toml }
    try {
        ^git -c core.hooksPath=.githooks push origin HEAD:main
    } catch {
        ^git branch --force $REFUSED HEAD
        error make { msg: $"($newest) did not land on main ($base): the pin commit is on branch ($REFUSED), and it is tried again once main or the newest release moves, or after a day" }
    }
    let versions = ([$pinned $newest] | str replace "eukhe-v" "")
    ls ($target | path join "eukhe") | where { |entry| not ($versions | any { |version| $entry.name | path basename | str contains $version }) } | each { |entry| rm -r $entry.name }
    print $"main moved from ($pinned) to ($newest)"
}

def "main update install" [] {
    let tree = (follower $env.FILE_PWD)
    let missing = ([CARGO_TARGET_DIR LOCAL_STUDIO_SMOKE_AGENT] | where $it not-in $env)
    if ($missing | is-not-empty) {
        error make { msg: $"set ($missing | str join ' and '): the unit runs the push gate with the values set here" }
    }
    let paths = ([nu git gh cargo nix bun] | each { |tool| which $tool | get 0.path | path dirname } | append ["/usr/local/bin" "/usr/bin" "/bin"] | uniq | str join ":")
    let kept = ([CARGO_TARGET_DIR CARGO_INCREMENTAL CARGO_PROFILE_DEV_DEBUG CARGO_BUILD_JOBS LOCAL_STUDIO_SMOKE_AGENT TMPDIR] | where $it in $env | each { |name| $'Environment="($name)=($env | get $name)"' })
    let units = ($nu.home-dir | path join ".config" "systemd" "user")
    mkdir $units
    [
        "[Unit]" "Description=Move Local Studio's main to the newest Eukhe release" ""
        "[Service]" "Type=oneshot" $"WorkingDirectory=($tree)" $'Environment="PATH=($paths)"' ...$kept $"ExecStart=(which nu | get 0.path) eukhe.nu update" ""
    ] | str join "\n" | save -f ($units | path join $"($UNIT).service")
    [
        "[Unit]" $"Description=Start ($UNIT) every hour" ""
        "[Timer]" "OnCalendar=hourly" "Persistent=true" ""
        "[Install]" "WantedBy=timers.target" ""
    ] | str join "\n" | save -f ($units | path join $"($UNIT).timer")
    ^systemctl --user daemon-reload
    ^systemctl --user enable --now $"($UNIT).timer"
    ^loginctl enable-linger
    ^systemctl --user list-timers $"($UNIT).timer" --no-pager
}
