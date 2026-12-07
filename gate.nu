#!/usr/bin/env nu

use eukhe.nu

const ZERO = "0000000000000000000000000000000000000000"
const SKIPPABLE = [linux-clippy linux-build macos smokes]
const SMOKES = [smoke workspace_smoke working_smoke durable_smoke order_smoke stuck_smoke providers_smoke]
const LINUX_PATHS = '^(linux|core)/|^Cargo\.toml$|^rust-toolchain\.toml$'
const CORE_PATHS = '^core/|^Cargo\.(toml|lock)$|^eukhe\.nu$'

def catalog []: nothing -> table {
    [
        [name modes paths];
        [pin [fast push full] ""]
        [comments [fast push full] ""]
        [fmt [fast push full] '\.rs$|(^|/)(rustfmt|Cargo)\.toml$|^rust-toolchain\.toml$']
        [clippy [fast push full] '^(core|kit)/|^Cargo\.(toml|lock)$|^rust-toolchain\.toml$']
        [controller-typecheck [fast push full] '^controller/']
        [controller-test [push full] '^controller/']
        [linux-clippy [push full] $LINUX_PATHS]
        [linux-build [push full] $LINUX_PATHS]
        [macos [push full] $"^\(macos|kit)/|($CORE_PATHS)"]
        [smokes [push full] $CORE_PATHS]
    ]
}

def home []: nothing -> path {
    if ($env.LOCAL_STUDIO_GATE_DIR? | is-not-empty) {
        return ($env.LOCAL_STUDIO_GATE_DIR | path expand)
    }
    $env.XDG_CACHE_HOME? | default ($nu.home-dir | path join ".cache") | path join "local-studio-gate"
}

def target []: nothing -> path {
    if ($env.CARGO_TARGET_DIR? | is-not-empty) { $env.CARGO_TARGET_DIR | path expand } else { home | path join "target" }
}

def --env scrub [] {
    for name in ($env | columns | where { |name| $name starts-with "GIT_" }) {
        hide-env $name
    }
}

def sh [dir: path, extra: record, command: list<string>]: nothing -> record {
    cd $dir
    let result = (try { with-env $extra { do { run-external ...$command } | complete } } catch { |failure| { exit_code: 1, stdout: "", stderr: $failure.msg } })
    { ok: ($result.exit_code == 0), text: $"($result.stdout)($result.stderr)" }
}

def git [repo: path, command: list<string>]: nothing -> string {
    let result = (do { ^git --git-dir $repo ...$command } | complete)
    if $result.exit_code != 0 {
        error make { msg: $"git ($command | str join ' '): ($result.stderr)" }
    }
    $result.stdout | str trim
}

def verdict [steps: list<record>]: nothing -> record {
    for step in $steps {
        let result = (sh $step.dir ($step.env? | default {}) $step.run)
        if not $result.ok {
            return { status: fail, note: $"($step.run | str join ' ') \(in ($step.dir))\n($result.text)" }
        }
    }
    { status: pass, note: "" }
}

def check-pin [ctx: record]: nothing -> record {
    let specs = (open ($ctx.tree | path join "Cargo.toml") | get workspace.dependencies | values | where { |spec| ($spec | describe) starts-with "record" and ($spec.git? | default "") =~ "gildrb/eukhe" })
    let tags = ($specs | each { |spec| $spec.tag? | default "no tag" } | uniq)
    if ($tags | length) != 1 or $tags.0 == "no tag" {
        return { status: fail, note: $"Cargo.toml must pin every Eukhe crate to one release tag, found: ($tags | str join ', ')" }
    }
    let sources = (["Cargo.lock" "linux/Cargo.lock"] | each { |lock|
        let found = (open --raw ($ctx.tree | path join $lock) | from toml | get package | where { |package| ($package.source? | default "") =~ "gildrb/eukhe" } | get source | uniq)
        { lock: $lock, source: ($found | str join " + ") }
    })
    let wanted = $"git+https://github.com/gildrb/eukhe?tag=($tags.0)#"
    let wrong = ($sources | where { |row| not ($row.source starts-with $wanted) or $row.source != $sources.0.source })
    if ($wrong | is-not-empty) {
        return { status: fail, note: $"Cargo.toml pins ($tags.0); both locks must resolve it to one commit:\n($sources | each { |row| $'  ($row.lock): ($row.source)' } | str join "\n")" }
    }
    { status: pass, note: "" }
}

def comment [file: string, text: string]: nothing -> bool {
    if ($file | str ends-with ".nu") {
        let bare = ($text | str replace --all --regex r#'"(\\.|[^"\\])*"|'[^']*''# "")
        $bare =~ '(^|\s)#' and not ($text starts-with "#!")
    } else {
        let bare = ($text | str replace --all --regex '"(\\.|[^"\\])*"|`(\\.|[^`\\])*`' "")
        $bare =~ '(^|[^:])//|/\*' and not ($text starts-with "// swift-tools-version:")
    }
}

def added [repo: path, base: string, tree: string]: nothing -> table {
    git $repo ["-c" "core.quotePath=false" "diff" "-U0" "--no-color" "--no-ext-diff" "--no-renames" $base $tree "--" "*.rs" "*.swift" "*.ts" "*.nu"]
    | lines
    | reduce --fold { file: "", line: 0, hunk: false, rows: [] } { |text, state|
        if ($text starts-with "diff --git ") {
            $state | update hunk false
        } else if (not $state.hunk) and ($text starts-with "+++ b/") {
            $state | update file ($text | str substring 6..)
        } else if ($text starts-with "@@ ") {
            let start = ($text | parse --regex '^@@ -\S+ \+(?<start>\d+)' | get start.0 | into int)
            $state | update hunk true | update line $start
        } else if $state.hunk and ($text starts-with "+") {
            $state | update rows ($state.rows | append { file: $state.file, line: $state.line, text: ($text | str substring 1..) }) | update line ($state.line + 1)
        } else {
            $state
        }
    }
    | get rows
}

def check-comments [ctx: record]: nothing -> record {
    let found = ($ctx.added | where { |row| comment $row.file $row.text })
    if ($found | is-empty) {
        return { status: pass, note: "" }
    }
    { status: fail, note: $"added lines hold code comments \(AGENTS.md: add no code comments):\n($found | each { |row| $'  ($row.file):($row.line): ($row.text | str trim)' } | str join "\n")" }
}

def check-fmt [ctx: record]: nothing -> record {
    verdict [
        { dir: $ctx.tree, run: ["cargo" "fmt" "--all" "--check"] }
        { dir: ($ctx.tree | path join "linux"), run: ["cargo" "fmt" "--check"] }
    ]
}

def check-clippy [ctx: record]: nothing -> record {
    verdict [{ dir: $ctx.tree, env: { CARGO_TARGET_DIR: $ctx.target }, run: ["cargo" "clippy" "--workspace" "--all-targets" "--locked" "--" "-D" "warnings"] }]
}

def check-controller [ctx: record, script: string]: nothing -> record {
    let dir = ($ctx.tree | path join "controller")
    verdict [
        { dir: $dir, run: ["bun" "install" "--frozen-lockfile"] }
        { dir: $dir, run: ["bun" "run" $script] }
    ]
}

def check-linux [ctx: record, command: list<string>]: nothing -> record {
    if $nu.os-info.name != "linux" {
        return { status: skip, note: "the GTK app builds only on Linux" }
    }
    if (which nix | is-empty) {
        return { status: skip, note: "nix is not on PATH, and the GTK toolchain is the linux/ dev shell" }
    }
    let dir = ($ctx.tree | path join "linux")
    verdict [{ dir: $dir, env: { CARGO_TARGET_DIR: ($ctx.target | path join "linux") }, run: ["nix" "develop" $"path:($dir)" "-c" ...$command] }]
}

def check-macos [ctx: record]: nothing -> record {
    if $nu.os-info.name != "macos" {
        return { status: skip, note: "the Swift app builds only on macOS" }
    }
    verdict [
        { dir: $ctx.tree, env: { CARGO_TARGET_DIR: $ctx.target }, run: ["env" "-u" "DEVELOPER_DIR" "nu" "macos/build.nu"] }
        { dir: ($ctx.tree | path join "macos"), env: { TOOLCHAIN_DIR: "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain" }, run: ["nix" "run" "nixpkgs#swiftlint" "--" "lint" "--strict"] }
    ]
}

def check-smokes [ctx: record]: nothing -> record {
    if ($env.LOCAL_STUDIO_SMOKE_AGENT? | is-empty) {
        return { status: skip, note: "LOCAL_STUDIO_SMOKE_AGENT is not set, and the smokes drive the real model from a logged-in agent dir" }
    }
    let cargo = { CARGO_TARGET_DIR: $ctx.target }
    let built = (verdict [{ dir: $ctx.tree, env: $cargo, run: ["cargo" "build" "--locked" "-p" "local-studio-core" "--examples"] }])
    if $built.status != pass {
        return $built
    }
    let binary = (eukhe binary $ctx.tree ($ctx.target | path join "eukhe"))
    let examples = ($ctx.target | path join "debug" "examples")
    for name in $SMOKES {
        let scratch = (mktemp --directory --tmpdir "gate-smoke.XXXXXX")
        let ran = (sh $examples {} [($examples | path join $name) $binary $scratch])
        sh $examples {} [($examples | path join "smoke") "--stop" ($scratch | path join "d.sock")]
        rm -r -f $scratch
        if not $ran.ok {
            return { status: fail, note: $"($name)\n($ran.text)" }
        }
    }
    { status: pass, note: "" }
}

def check [name: string, ctx: record]: nothing -> record {
    match $name {
        "pin" => (check-pin $ctx)
        "comments" => (check-comments $ctx)
        "fmt" => (check-fmt $ctx)
        "clippy" => (check-clippy $ctx)
        "controller-typecheck" => (check-controller $ctx "typecheck")
        "controller-test" => (check-controller $ctx "test")
        "linux-clippy" => (check-linux $ctx ["cargo" "clippy" "--all-targets" "--locked" "--" "-D" "warnings"])
        "linux-build" => (check-linux $ctx ["cargo" "build" "--locked"])
        "macos" => (check-macos $ctx)
        "smokes" => (check-smokes $ctx)
        _ => { error make { msg: $"no check named ($name)" } }
    }
}

def lock [slot: path] {
    let file = ($slot | path join "lock")
    if ($file | path exists) {
        let holder = (open --raw $file | decode utf-8 | str trim | into int)
        if (ps | where pid == $holder | is-not-empty) {
            error make { msg: $"gate run ($holder) is using ($slot); wait for it to finish" }
        }
    }
    $nu.pid | into string | save -f $file
}

def materialize [repo: path, slot: path, tree: string]: nothing -> path {
    let dir = ($slot | path join "tree")
    mkdir $dir
    cd $dir
    with-env { GIT_DIR: $repo, GIT_WORK_TREE: $dir, GIT_INDEX_FILE: ($slot | path join "index") } {
        for command in [["read-tree" "--reset" "-u" $tree] ["checkout-index" "-a" "-f"] ["clean" "-f" "-d" "-q"] ["diff-files" "--quiet"]] {
            let result = (do { ^git ...$command } | complete)
            if $result.exit_code != 0 {
                error make { msg: $"($dir) does not hold tree ($tree) after git ($command | str join ' '): ($result.stderr)" }
            }
        }
        let held = (^git write-tree | str trim)
        if $held != $tree {
            error make { msg: $"($dir) holds tree ($held), not ($tree)" }
        }
    }
    $dir
}

def judge [mode: string, label: string, repo: path, tree: string, base: string, scoped: bool, accept: list<string>]: nothing -> bool {
    let slot = (home | path join (if $mode == "fast" { "fast" } else { "push" }))
    mkdir $slot
    lock $slot
    let changed = (git $repo ["-c" "core.quotePath=false" "diff" "--name-only" "--no-renames" $base $tree] | lines)
    let ctx = { tree: (materialize $repo $slot $tree), target: (target), added: (added $repo $base $tree) }
    mut rejected = []
    for entry in (catalog | where { |entry| $mode in $entry.modes }) {
        if $scoped and ($entry.paths | is-not-empty) and not ($changed | any { |path| $path =~ $entry.paths }) {
            print $"NOT NEEDED ($entry.name): no changed path matches ($entry.paths)"
            continue
        }
        let start = (date now)
        let result = (try { check $entry.name $ctx } catch { |failure| { status: fail, note: $failure.msg } })
        let took = (((date now) - $start) / 1sec | math round)
        match $result.status {
            "pass" => { print $"PASS ($entry.name) \(($took) s)" }
            "skip" if $mode == "fast" => { print $"SKIPPED ($entry.name): ($result.note) \(checked again before push)" }
            "skip" if $entry.name in $accept => { print $"SKIPPED ($entry.name): ($result.note)\n!!! ACCEPTED BY --accept-skip ($entry.name): THIS TREE WAS NOT CHECKED BY IT !!!" }
            "skip" => {
                print $"SKIPPED ($entry.name): ($result.note)\n  a skipped check rejects the tree; run it where it can run, or pass --accept-skip ($entry.name)"
                $rejected = ($rejected | append $"($entry.name):skipped")
            }
            _ => {
                print $"FAIL ($entry.name) \(($took) s)\n($result.note)"
                $rejected = ($rejected | append $entry.name)
            }
        }
    }
    rm -f ($slot | path join "lock")
    if ($rejected | is-empty) {
        print $"GATE ($mode) ($label): OK"
    } else {
        print $"GATE ($mode) ($label): REJECTED ($rejected | str join ' ')"
    }
    $rejected | is-empty
}

def accepted [names: string]: nothing -> list<string> {
    let list = ($names | split row "," | str trim | where $it != "")
    let unknown = ($list | where $it not-in $SKIPPABLE)
    if ($unknown | is-not-empty) {
        error make { msg: $"--accept-skip ($unknown | str join ','): only ($SKIPPABLE | str join ', ') can skip" }
    }
    $list
}

def base-of [repo: path, commit: string, candidates: list<string>] {
    for candidate in $candidates {
        let found = (do { ^git --git-dir $repo merge-base $candidate $commit } | complete)
        if $found.exit_code == 0 {
            return ($found.stdout | str trim)
        }
    }
    error make { msg: $"($commit) shares no history with ($candidates | str join ', '): nothing to diff against" }
}

def repository []: nothing -> path {
    ^git rev-parse --absolute-git-dir | str trim
}

def "main install" [] {
    ^git config core.hooksPath .githooks
    print "core.hooksPath = .githooks: pre-commit runs `nu gate.nu fast`, pre-push runs `nu gate.nu push`"
}

def "main fast" [] {
    let repo = (repository)
    let tree = (^git write-tree | str trim)
    scrub
    if not (judge "fast" $"staged tree ($tree | str substring 0..<10)" $repo $tree "HEAD" true []) {
        exit 1
    }
}

def "main push" [remote?: string, url?: string, --accept-skip: string = ""] {
    let pushed = ($in | default "" | lines | where $it != "")
    let repo = (repository)
    scrub
    let accept = (accepted $accept_skip)
    let refs = if $remote == null and ($pushed | is-empty) {
        [{ commit: (git $repo ["rev-parse" "HEAD"]), remote: $ZERO }]
    } else {
        $pushed | parse "{ref} {commit} {remote_ref} {remote}" | where commit != $ZERO | select commit remote | uniq-by commit
    }
    if ($refs | is-empty) {
        print "GATE push: no commit is pushed"
        return
    }
    let verdicts = ($refs | each { |row|
        let base = (base-of $repo $row.commit ([$row.remote $"refs/remotes/($remote | default origin)/main" "refs/remotes/origin/main" "refs/heads/main"] | where $it != $ZERO))
        judge "push" ($row.commit | str substring 0..<10) $repo (git $repo ["rev-parse" $"($row.commit)^{tree}"]) $base true $accept
    })
    if not ($verdicts | all { |ok| $ok }) {
        exit 1
    }
}

def "main full" [--accept-skip: string = ""] {
    let repo = (repository)
    scrub
    let head = (git $repo ["rev-parse" "HEAD"])
    let base = (base-of $repo $head ["refs/remotes/origin/main" "refs/heads/main"])
    if not (judge "full" ($head | str substring 0..<10) $repo (git $repo ["rev-parse" "HEAD^{tree}"]) $base false (accepted $accept_skip)) {
        exit 1
    }
}

def edit [path: string, find: string, put: string]: nothing -> record {
    { path: $path, find: $find, put: $put }
}

def plants [tag: string, revision: string]: nothing -> list<record> {
    let wrong_type = "export const gatePlant: number = \"planted\";\n"
    let right_type = "export const gatePlant: string = \"https://example.com/#planted\";\n"
    let rust = "linux/src/main.rs"
    let entry = "fn main() -> glib::ExitCode {\n"
    let ts = "controller/src/main.ts"
    let helper = "\nexport def gate-plant []: nothing -> string {\n    \"# planted\"\n}\n"
    [
        { name: misformatted-core, mode: fast, expect: [fmt], plant: [(edit "core/src/lib.rs" "" "pub const GATE_PLANT:   u8=1;\n")] }
        { name: misformatted-linux, mode: fast, expect: [fmt], plant: [(edit $rust "" "pub const GATE_PLANT:   u8=1;\n")] }
        { name: unwrap-in-core, mode: fast, expect: [clippy], plant: [(edit "core/src/lib.rs" "" "\n#[must_use]\npub fn gate_plant(value: Option<u8>) -> u8 {\n    value.unwrap()\n}\n")] }
        { name: comment-rust, mode: fast, expect: [comments], plant: [(edit $rust $entry $"($entry)    // planted\n")] }
        { name: comment-swift, mode: fast, expect: [comments], plant: [(edit "macos/Sources/Design/Clock.swift" "" "/* planted */\n")] }
        { name: comment-typescript, mode: fast, expect: [comments], plant: [(edit $ts "" "export const gatePlant = 1; // planted\n")] }
        { name: comment-nu, mode: fast, expect: [comments], plant: [(edit "eukhe.nu" "" "# planted\n")] }
        { name: type-error-typescript, mode: fast, expect: [controller-typecheck], plant: [(edit $ts "" $wrong_type)] }
        { name: pin-linux-lock-only, mode: fast, expect: [pin], plant: [(edit "linux/Cargo.lock" $"tag=($tag)#" $"tag=($tag)9#")] }
        { name: pin-root-lock-only, mode: fast, expect: [pin clippy], plant: [(edit "Cargo.lock" $"tag=($tag)#" $"tag=($tag)9#")] }
        { name: pin-manifest-only, mode: fast, expect: [pin clippy], plant: [(edit "Cargo.toml" $"tag = \"($tag)\"" $"tag = \"($tag)9\"")] }
        { name: pin-one-lock-other-commit, mode: fast, expect: [pin], plant: [(edit "linux/Cargo.lock" $"#($revision)" $"#($revision | str reverse)")] }
        { name: staged-broken-worktree-fixed, mode: fast, expect: [controller-typecheck], plant: [(edit $ts "" $wrong_type)], after: [(edit $ts $wrong_type $right_type)] }
        { name: staged-clean-worktree-broken, mode: fast, expect: [], plant: [(edit $ts "" $right_type)], after: [(edit $ts $right_type $wrong_type)] }
        { name: pushed-broken-head-fixed, mode: push, expect: [controller-typecheck], plant: [(edit $ts "" $wrong_type)], after: [(edit $ts $wrong_type $right_type)] }
        { name: pushed-clean-head-broken, mode: push, expect: [], plant: [(edit $ts "" $right_type)], after: [(edit $ts $right_type $wrong_type)] }
        { name: controller-wrong-status, mode: push, expect: [controller-test], plant: [(edit $ts "httpError(400, \"SELF_PEER\"" "httpError(409, \"SELF_PEER\"")] }
        { name: gtk-missing-method, mode: push, expect: [linux-clippy linux-build], needs: linux, plant: [(edit $rust "" "\npub fn gate_plant(window: &gtk::Window) {\n    window.gate_plant_missing();\n}\n")] }
        { name: linux-fails-only-when-built, mode: push, expect: [linux-build], needs: linux, plant: [(edit $rust $entry $"($entry)    gate_plant::<u8>\(\);\n") (edit $rust "" "\nfn gate_plant<T>() {\n    const { assert!(std::mem::size_of::<T>() == 0) }\n}\n")] }
        { name: type-error-swift, mode: push, expect: [macos], needs: macos, plant: [(edit "macos/Sources/Design/Clock.swift" "" "let gatePlant: Int = \"planted\"\n")] }
        { name: skip-not-accepted, mode: push, expect: ["smokes:skipped"], refuse: [smokes], plant: [(edit "eukhe.nu" "" $helper)] }
        { name: skip-accepted, mode: push, expect: [], plant: [(edit "eukhe.nu" "" $helper)] }
        { name: sound-change-everywhere, mode: push, expect: [], plant: [
            (edit "core/src/lib.rs" "" "\npub const GATE_PLANT: &str = \"https://example.com/#planted\";\n")
            (edit $rust $entry $"($entry)    let _ = local_studio_core::GATE_PLANT;\n")
            (edit $ts "" $right_type)
            (edit "eukhe.nu" "" $helper)
        ] }
    ]
}

def apply [root: path, edits: list<record>] {
    for change in $edits {
        let file = ($root | path join $change.path)
        let old = (open --raw $file | decode utf-8)
        if ($change.find | is-not-empty) and not ($old | str contains $change.find) {
            error make { msg: $"STALE selftest plant: ($change.path) no longer holds ($change.find)" }
        }
        let new = if ($change.find | is-empty) { $"($old)($change.put)" } else { $old | str replace --all $change.find $change.put }
        $new | save -f $file
    }
}

def try-plant [script: path, clone: path, base: string, plant: record, accept: list<string>]: nothing -> record {
    cd $clone
    let commit = ["-c" "user.name=gate" "-c" "user.email=gate@localhost" "commit" "-q" "--no-verify" "-m"]
    ^git reset -q --hard $base
    ^git clean -f -d -q
    apply $clone $plant.plant
    ^git add -A
    let after = ($plant.after? | default [])
    if $plant.mode == "fast" {
        apply $clone $after
        return (^nu $script fast | complete)
    }
    ^git ...$commit "plant"
    let pushed = (^git rev-parse HEAD | str trim)
    if ($after | is-not-empty) {
        apply $clone $after
        ^git add -A
        ^git ...$commit "after"
    }
    $"refs/heads/plant ($pushed) refs/heads/plant ($base)\n" | ^nu --stdin $script push selftest selftest --accept-skip ($accept | where $it not-in ($plant.refuse? | default []) | str join ",") | complete
}

def "main selftest" [...only: string] {
    let repo = (repository)
    let base = (git $repo ["rev-parse" "HEAD"])
    let top = (^git rev-parse --show-toplevel | str trim)
    scrub
    hide-env --ignore-errors LOCAL_STUDIO_SMOKE_AGENT
    let manifest = (^git show $"($base):Cargo.toml" | from toml)
    let tag = $manifest.workspace.dependencies.eukhe-client.tag
    let revision = (^git show $"($base):Cargo.lock" | from toml | get package | where name == "eukhe-client" | get source.0 | split row "#" | last)
    let all = (plants $tag $revision)
    let unknown = ($only | where $it not-in $all.name)
    if ($unknown | is-not-empty) {
        error make { msg: $"no selftest plant named ($unknown | str join ', '); there are: ($all.name | str join ', ')" }
    }
    let clone = (home | path join "selftest")
    rm -r -f $clone
    mkdir (home)
    ^git clone -q --shared --no-checkout $top $clone
    ^git -C $clone checkout -q --detach $base
    let results = ($all | where { |plant| ($only | is-empty) or $plant.name in $only } | each { |plant|
        let needs = ($plant.needs? | default $nu.os-info.name)
        if $needs != $nu.os-info.name {
            print $"NOT RUN ($plant.name): ($plant.expect | str join ' ') runs only on ($needs), so this machine does not prove it"
            return "not run"
        }
        let start = (date now)
        let ran = (try-plant $env.CURRENT_FILE $clone $base $plant $SKIPPABLE)
        let took = (((date now) - $start) / 1sec | math round)
        let lines = ($ran.stdout | lines | where $it starts-with "GATE ")
        let rejectors = ($lines | parse --regex ': REJECTED (?<names>.*)$' | get names | each { |names| $names | split row " " } | flatten)
        let sound = ($ran.exit_code == 0 and ($lines | is-not-empty) and ($lines | all { |line| $line ends-with ": OK" }))
        let wanted = ($plant.expect | str join " ")
        let verdict = if ($plant.expect | is-empty) {
            if $sound { "accepted" } else { "BLOCKED" }
        } else if $ran.exit_code != 0 and ($rejectors | sort) == ($plant.expect | sort) {
            "rejected"
        } else {
            "SURVIVED"
        }
        match $verdict {
            "accepted" => { print $"ACCEPTED ($plant.name) \(($plant.mode), ($took) s)" }
            "rejected" => { print $"REJECTED ($plant.name) by ($wanted) \(($plant.mode), ($took) s)" }
            "BLOCKED" => { print $"BLOCKED ($plant.name): a sound change was rejected \(($plant.mode), ($took) s)\n($ran.stdout)($ran.stderr)" }
            _ => { print $"SURVIVED ($plant.name): must be rejected by exactly: ($wanted); was rejected by: ($rejectors | str join ' ' | default --empty 'nothing') \(($plant.mode), ($took) s)\n($ran.stdout)($ran.stderr)" }
        }
        $verdict
    })
    rm -r -f $clone
    let count = { |verdict| $results | where $it == $verdict | length }
    print $"SELFTEST: (do $count 'rejected') rejected, (do $count 'accepted') accepted, (do $count 'SURVIVED') SURVIVED, (do $count 'BLOCKED') BLOCKED, (do $count 'not run') not run"
    if ($results | any { |verdict| $verdict in ["SURVIVED" "BLOCKED"] }) {
        exit 1
    }
}

def main [] {
    print "nu gate.nu install | fast | push [--accept-skip a,b] | full [--accept-skip a,b] | selftest [plant ...]"
}
