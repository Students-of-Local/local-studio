const SOURCE = "sybil-solutions/inference-optimisation-skill"
const SKILL = "skills/inference-optimisation"
const PINS = "skills.sha256"
const LINE = '^[0-9a-f]{64}  [-r][-w][-xsS][-r][-w][-xsS][-r][-w][-xtT] [0-9a-f]{64}$'

export def pins [repo: path]: nothing -> record<commit: string, files: list<string>> {
    let lines = (open --raw ($repo | path join $PINS) | lines)
    let head = ($lines | first | default "" | parse --regex ('^(?<commit>[0-9a-f]{40})  ' + $SOURCE + '$'))
    let files = ($lines | skip 1)
    let paths = ($files | each { |line| $line | split row " " | last })
    if ($head | is-empty) or ($files | is-empty) or ($files | any { |line| $line !~ $LINE }) or ($paths | uniq | length) != ($paths | length) {
        error make { msg: $"($PINS) must hold `<commit>  ($SOURCE)` and then one `<sha256>  <mode> <sha256 of its path>` line per file of ($SKILL), each path once: run `nu -c 'use skill-pins.nu; skill-pins pin .'` and commit ($PINS)" }
    }
    { commit: $head.commit.0, files: ($files | sort) }
}

def tree [root: path]: nothing -> table<path: string, line: string> {
    glob ($root | path join "**")
    | where { |entry| ($entry | path type) != "dir" }
    | each { |entry|
        let info = (ls -l -D $entry | first)
        let content = if $info.type == "file" { open --raw $entry | hash sha256 } else { $"($info.type):($info.target? | default '')" | hash sha256 }
        let name = ($entry | path relative-to $root)
        { path: $name, line: $"($content)  ($info.mode) ($name | hash sha256)" }
    }
    | sort-by line
}

def unpack [commit: string, into: path]: nothing -> path {
    let archive = ($into | path join "source.tar.gz")
    http get --raw $"https://codeload.github.com/($SOURCE)/tar.gz/($commit)" | save -f $archive
    let unpacked = (^tar -xpzf $archive -C $into | complete)
    rm -f $archive
    if $unpacked.exit_code != 0 {
        error make { msg: $"($SOURCE) at ($commit) does not unpack: ($unpacked.stderr)" }
    }
    let roots = (glob ($into | path join "*" $SKILL))
    if ($roots | length) != 1 {
        error make { msg: $"($SOURCE) at ($commit) holds no ($SKILL)" }
    }
    $roots.0
}

export def pin [repo: path, commit?: string] {
    let wanted = if $commit == null { ^gh api $"repos/($SOURCE)/commits/main" --jq .sha | str trim } else { $commit }
    let scratch = (mktemp -d)
    let files = try { tree (unpack $wanted $scratch) | get line } catch { |err|
        rm -r -f $scratch
        error make { msg: $"($PINS) is unchanged: ($err.msg)" }
    }
    rm -r -f $scratch
    $"($wanted)  ($SOURCE)\n($files | str join "\n")\n" | save -f ($repo | path join $PINS)
}

export def verify [repo: path, dir: path] {
    let pinned = (pins $repo)
    let actual = (tree $dir)
    if ($actual | get line) != $pinned.files {
        let extra = ($actual | where { |file| $file.line not-in $pinned.files } | each { |file| $"  not pinned: ($file.path)" })
        let found = ($actual | get line)
        let missing = ($pinned.files | where { |line| $line not-in $found } | each { |line| $"  pinned, not found: ($line)" })
        error make { msg: $"($dir) is not ($SKILL) of ($SOURCE) at ($pinned.commit) as ($PINS) lists it:\n($extra | append $missing | str join "\n")" }
    }
}

export def fetch [repo: path, cache: path]: nothing -> path {
    let pinned = (pins $repo)
    let dir = ($cache | path join $"inference-optimisation-($pinned.commit)")
    if not ($dir | path exists) {
        mkdir $cache
        let fresh = (mktemp -d --tmpdir-path $cache "skill.XXXXXX")
        let problem = try {
            let root = (unpack $pinned.commit $fresh)
            verify $repo $root
            mv $root $dir
            null
        } catch { |err| $err.msg }
        rm -r -f $fresh
        if $problem != null {
            error make { msg: $problem }
        }
    }
    let checked = try { verify $repo $dir; null } catch { |err| $"($err.msg)\nremove ($dir) to fetch it again" }
    if $checked != null {
        error make { msg: $checked }
    }
    $dir
}

export def copy [repo: path, cache: path, target: path] {
    let source = (fetch $repo $cache)
    mkdir ($target | path dirname)
    ^cp -a $source $target
    verify $repo $target
}
