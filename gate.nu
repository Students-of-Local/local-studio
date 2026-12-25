#!/usr/bin/env nu

use eukhe.nu
use skill-pins.nu

const ZERO = "0000000000000000000000000000000000000000"
const SINCE = "9997e4c1831142a259a258701fb25c42d443af95"
const CHECKOUT = "actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683"
const ACTIONS = [
    "actions/attest-build-provenance@4d101475d8b20a2381f78447822ac1eab6504dd8"
    "actions/attest@508db95dd578ae2727ebd6217d5ba78e4fbda05d"
    "actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683"
    "actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c"
    "actions/upload-artifact@bbbca2ddaa5d8feaa63e36b76fdaad77386f024f"
]
const ACTIONS_APP = 15368
const LAND = "refs/heads/land/"
const GATE_RUN = "nu gate.nu ${{ github.event_name == 'workflow_dispatch' && 'full --runner' || 'push' }}"
const RELEASE_GUARD = "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main'"
const RELEASE_GO = "needs.admit.outputs.go == 'true'"
const FLOW_EVENTS = [push workflow_dispatch workflow_call]
const MACOS_VARIABLE = "MACOS_RUNNER"
const RUNNER_TOOLS = [nu bun nix cargo gh git]
const RUNNER_UNIT = "actions-runner"
const RUNNER_AGENT = "com.github.actions-runner.local-studio"
const RUNNER_GH_TOKENS = [GH_TOKEN GITHUB_TOKEN GH_ENTERPRISE_TOKEN GITHUB_ENTERPRISE_TOKEN]
const SKIPPABLE = [linux-clippy linux-build macos smokes anneal]
const LOCKED = [build smokes]
const ALONE = [smokes selftest]
const WRONG = [SURVIVED BLOCKED MISJUDGED ERROR]
const SAYS_WHY = '\t\S+Z (?P<why>(?:SURVIVED|BLOCKED|MISJUDGED|ERROR|FAIL|DRIFT|LOGIN|GATE \S+ \S+ REJECTED).*)'
const ELSEWHERE = { linux: [macos], macos: [linux-clippy linux-build anneal] }
const SMOKES = [smoke workspace_smoke working_smoke durable_smoke order_smoke stuck_smoke providers_smoke search_smoke remote_smoke]
const LINUX_SMOKES = [update_smoke]
const COMPUTER = "computer_smoke"
export const WEB_SCENE = "25-browser-panel"
const HASHES = "eukhe.sha256"
const SKILL_PINS = "skills.sha256"
const ANNEAL_LOCK = "decide/anneal.lock"
const ANNEAL_REQUEST = "decide/anneal.json"
const SPEC = "decide/proof/Spec.lean"
const GUIDE = "docs/guide.md"
const PINS = { spec: [$SPEC], request: [$ANNEAL_REQUEST "decide/Cargo.toml"] }
const ANNEAL_ROOTS = [owed becomes reports]
const GLUE = '(?m)^#\[cfg\(not\(anneal\)\)\](?=\n(?:#\[derive\((?:Clone|Copy|Default)(?:, (?:Clone|Copy|Default))*\)\]\n)?pub struct Run\(|\nimpl Run \{)|^ *#\[cfg_attr\(not\(anneal\), (?:derive\((?:Clone|Copy|Default)(?:, (?:Clone|Copy|Default))*\)|default)\)\]$'
const STOP_BOUND = 20
const LINUX_PATHS = '^(linux|core|decide|remote)/|^Cargo\.toml$|^rust-toolchain\.toml$'
const CORE_PATHS = '^(core|decide|remote|host)/|^Cargo\.(toml|lock)$|^rust-toolchain\.toml$|^eukhe\.(nu|sha256)$'
const LAWS = {
    exact: "what lands is exactly the tree that was judged"
    ran: "no check counts as passed unless it ran"
    sound: "a change that breaks an AGENTS.md rule, a build or a documented end-to-end flow on either OS is rejected"
}

def catalog []: nothing -> table {
    [
        [name law lane modes paths];
        [pin sound read [fast push full] ""]
        [version sound read [fast push full] '^Cargo\.toml$|^controller/package\.json$']
        [comments sound read [fast push full] ""]
        [workflows sound read [fast push full] '^\.github/|^gate\.nu$']
        [guide sound read [fast push full] ""]
        [cites sound read [fast push full] ""]
        [fmt sound read [fast push full] '\.rs$|(^|/)(rustfmt|Cargo)\.toml$|^rust-toolchain\.toml$']
        [clippy sound build [fast push full] '^(core|kit|decide|remote|host)/|^Cargo\.(toml|lock)$|^rust-toolchain\.toml$|^clippy\.toml$']
        [anneal sound anneal [fast push full] '^decide/']
        [controller-typecheck sound controller [fast push full] '^controller/']
        [controller-test sound build [push full] '^controller/']
        [linux-clippy sound build [push full] $'($LINUX_PATHS)|^clippy\.toml$']
        [linux-build sound build [push full] $LINUX_PATHS]
        [macos sound build [push full] $"^\(macos|kit)/|($CORE_PATHS)"]
        [smokes sound smokes [push full] $"^controller/|($CORE_PATHS)"]
        [selftest ran selftest [push full] '^gate\.nu$|^\.githooks/']
    ]
}

def home []: nothing -> path {
    if ($env.LOCAL_STUDIO_GATE_DIR? | is-not-empty) {
        return ($env.LOCAL_STUDIO_GATE_DIR | path expand)
    }
    $env.XDG_CACHE_HOME? | default ($nu.home-dir | path join ".cache") | path join "local-studio-gate"
}

def builder []: nothing -> path {
    $env.XDG_CACHE_HOME? | default ($nu.home-dir | path join ".cache") | path join "local-studio-gate-builds"
}

def target []: nothing -> path {
    if ($env.CARGO_TARGET_DIR? | is-not-empty) { $env.CARGO_TARGET_DIR | path expand } else { home | path join "target" }
}

def --env scrub [] {
    for name in ($env | columns | where { |name| $name starts-with "GIT_" or ($name starts-with "EUKHE_" and $name != "EUKHE_BIN") }) {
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

def require-none [problems: list, rule: string]: nothing -> record {
    if ($problems | is-empty) {
        return { status: pass, note: "" }
    }
    { status: fail, note: $"($rule)\n($problems | str join "\n")" }
}

def held [repo: path, rev: string, file: string]: nothing -> string {
    let found = (do { ^git --git-dir $repo show $"($rev):($file)" } | complete)
    if $found.exit_code == 0 { $found.stdout } else { "" }
}

def commits [ctx: record, paths: list<string>]: nothing -> list<record> {
    if $ctx.mode == "fast" {
        return [{ old: "HEAD", new: $ctx.id, name: "the staged tree" }]
    }
    git $ctx.repo ["log" "--format=%H %P" $"($ctx.base)..($ctx.rev)" "--" ...$paths] | lines | each { |line|
        let ids = ($line | split row " ")
        $ids | skip 1 | each { |parent| { old: $parent, new: $ids.0, name: ($ids.0 | str substring 0..<10) } }
    } | flatten
}

def rehashed [ctx: record, file: string, what: string, pin: closure]: nothing -> list<string> {
    commits $ctx [$file] | each { |step|
        let before = (held $ctx.repo $step.old $file)
        if ($before | is-not-empty) and $before != (held $ctx.repo $step.new $file) and (do $pin $step.old) == (do $pin $step.new) {
            $"  ($step.name) changes ($file) and leaves the ($what) at (do $pin $step.new | split row ' ' | first)"
        }
    } | compact
}

def check-skill-pins [ctx: record]: nothing -> record {
    let listed = ($ctx.tree | path join $SKILL_PINS | path exists)
    let pinned = (git $ctx.repo ["log" "-1" "--format=%H" $ctx.history "--" $SKILL_PINS])
    if ($pinned | is-not-empty) and not $listed {
        return { status: fail, note: $"($SKILL_PINS) is gone, and its history holds it \(($pinned | str substring 0..<10)): the app bundles the optimizer skill only as it lists it" }
    }
    if $listed {
        let read = (sh $ctx.tree {} ["nu" "--no-config-file" "-c" "use skill-pins.nu; skill-pins pins . | ignore"])
        if not $read.ok {
            return { status: fail, note: $"($SKILL_PINS) must be read by skill-pins.nu:\n($read.text)" }
        }
    }
    let moved = (rehashed $ctx $SKILL_PINS "commit" { |rev| held $ctx.repo $rev $SKILL_PINS | lines | first | default "" })
    require-none $moved $"the files of a pinned commit never change, so ($SKILL_PINS) changes only in the commit that moves its first line:"
}

def pin-of [lock: string, key: string]: nothing -> string {
    $lock | lines | parse "{key} {value}" | where key == $key | get value.0? | default ""
}

def respecced [ctx: record]: nothing -> list<string> {
    let row = { |rev| held $ctx.repo $rev "spec/README.md" | parse --regex '(?m)^(?<row>\| RUN6 \|.*)$' | get row.0? | default "" }
    let since = (pin-of (open --raw ($ctx.tree | path join $ANNEAL_LOCK) | decode utf-8) "since")
    commits $ctx ($PINS | values | flatten | append $ANNEAL_LOCK) | each { |step|
        let reworded = (do $row $step.old) != (do $row $step.new)
        let before = (held $ctx.repo $step.old $ANNEAL_LOCK)
        let lock = (held $ctx.repo $step.new $ANNEAL_LOCK)
        let exempt = (do { ^git --git-dir $ctx.repo merge-base --is-ancestor $step.new $since } | complete | get exit_code) == 0
        let pins = if $exempt { {} } else { $PINS }
        $pins | items { |key, files|
            let after = (pin-of $lock $key)
            let moved = (pin-of $before $key) != $after or ($files | any { |file| (held $ctx.repo $step.old $file) != (held $ctx.repo $step.new $file) })
            let repinned = $after == ($files | each { |file| held $ctx.repo $step.new $file } | str join | hash sha256)
            if $moved and not ($repinned and $reworded) {
                $"  ($step.name) changes ($files | str join ' + ') or its `($key)` pin(if not $repinned { $' without pinning their sha256 as `($key)` in ($ANNEAL_LOCK)' })(if not $reworded { ' without editing the RUN6 row of spec/README.md' })"
            }
        } | append (if (pin-of $before "since") != (pin-of $lock "since") and not $reworded {
            $"  ($step.name) moves the `since` line of ($ANNEAL_LOCK) without editing the RUN6 row of spec/README.md"
        }) | compact
    } | flatten
}

def check-spec [ctx: record]: nothing -> record {
    let request = (open ($ctx.tree | path join $ANNEAL_REQUEST))
    let specs = ($request.proof.sources | where role == "specification" | each { |source| $"decide/($request.proof.source_root)/($source.path)" })
    if $specs != [$SPEC] {
        return { status: fail, note: $"($ANNEAL_REQUEST) must name ($SPEC) as its one specification, and names: ($specs | str join ', ')" }
    }
    let lock = (open --raw ($ctx.tree | path join $ANNEAL_LOCK) | decode utf-8)
    let unpinned = ($PINS | items { |key, files|
        let pinned = (pin-of $lock $key)
        let actual = ($files | each { |file| open --raw ($ctx.tree | path join $file) | decode utf-8 } | str join | hash sha256)
        if $pinned != $actual { $"  ($files | str join ' + ') hashes to ($actual), and ($ANNEAL_LOCK) pins `($key)` at (if ($pinned | is-empty) { 'nothing' } else { $pinned })" }
    } | compact)
    if ($unpinned | is-not-empty) {
        return { status: fail, note: $"($SPEC) is the statement README.md RUN6 is proven against, and ($PINS.request | str join ' and ') decide which code it is proven of; each changes only in a commit that re-pins it and edits the RUN6 row:\n($unpinned | str join "\n")" }
    }
    let unseen = (glob ($ctx.tree | path join "decide" "src" "**" "*.rs") | each { |file|
        open --raw $file | decode utf-8 | str replace --all --regex $GLUE "" | lines | enumerate | where { |row| $row.item =~ '\bcfg' } | each { |row| $"  ($file | path relative-to $ctx.tree):($row.index + 1): ($row.item | str trim)" }
    } | flatten)
    if ($unseen | is-not-empty) {
        return { status: fail, note: $"decide/src builds one program for Anneal and for core: `#[cfg\(not\(anneal))]` only on `Run` and its `impl`, and `cfg_attr\(not\(anneal), ...)` only for derives, else core links code Anneal never proved:\n($unseen | str join "\n")" }
    }
    let moved = (respecced $ctx)
    require-none $moved $"a commit after the one the `since` line of ($ANNEAL_LOCK) names that changes ($SPEC), ($PINS.request | str join ' or '), their pins or that line re-pins them in ($ANNEAL_LOCK) and edits the RUN6 row of spec/README.md:"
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
    let listed = ($ctx.tree | path join $HASHES | path exists)
    let pinned = (git $ctx.repo ["log" "-1" "--format=%H" $ctx.history "--" $HASHES])
    if ($pinned | is-not-empty) and not $listed {
        return { status: fail, note: $"eukhe.sha256 is gone, and its history holds it \(($pinned | str substring 0..<10)): once the Eukhe hashes are committed, every later tree holds them" }
    }
    let reader = (sh $ctx.tree {} ["nu" "--no-config-file" "-c" "use eukhe.nu; scope commands | where name == 'eukhe pins' | length | print"])
    let reads = ($reader.text | str trim) == "1"
    if not $reader.ok or ($listed and not $reads) {
        return { status: fail, note: $"eukhe.sha256 is committed, and eukhe.nu has no `pins` that reads it:\n($reader.text)" }
    }
    if $reads {
        let read = (sh $ctx.tree {} ["nu" "--no-config-file" "-c" "use eukhe.nu; eukhe pins . | ignore"])
        if not $read.ok {
            return { status: fail, note: $"eukhe.sha256 must hold the hashes of ($tags.0), the tag Cargo.toml pins:\n($read.text)" }
        }
    }
    let moved = (rehashed $ctx $HASHES "pin" { |rev| try { held $ctx.repo $rev "Cargo.toml" | from toml | get workspace.dependencies.eukhe-client.tag } catch { "" } })
    if ($moved | is-not-empty) {
        return { status: fail, note: $"the hashes of a published Eukhe release never change, so ($HASHES) changes only in the commit that moves the pin in Cargo.toml:\n($moved | str join "\n")" }
    }
    let skills = (check-skill-pins $ctx)
    if $skills.status != pass {
        return $skills
    }
    check-spec $ctx
}

export def version-of [repo: path]: nothing -> string {
    let version = (open ($repo | path join "Cargo.toml") | get workspace.package.version)
    let controller = (open ($repo | path join "controller" "package.json") | get version)
    if $controller != $version {
        error make { msg: $"controller/package.json holds version ($controller), and Cargo.toml [workspace.package] holds ($version): the app bundles the controller, and a release is cut from one version" }
    }
    $version
}

def check-version [ctx: record]: nothing -> record {
    try { version-of $ctx.tree | ignore; { status: pass, note: "" } } catch { |failure| { status: fail, note: $failure.msg } }
}

def gate-flow []: nothing -> record {
    let own = "github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository"
    let checkout = { uses: $CHECKOUT, with: { fetch-depth: 0, persist-credentials: false } }
    let gate = {
        env: { LOCAL_STUDIO_GATE_DIR: "${{ runner.tool_cache }}/local-studio-gate", CARGO_TARGET_DIR: "${{ runner.tool_cache }}/local-studio-gate/target" }
        run: $GATE_RUN
    }
    let job = { |labels: list<string>| { runs-on: $labels, timeout-minutes: 360, permissions: { contents: read } } }
    {
        name: gate
        on: { push: { branches: ["land/**"] }, pull_request: { branches: [main] }, workflow_dispatch: {} }
        permissions: {}
        concurrency: { group: "gate-${{ github.ref }}", cancel-in-progress: true }
        jobs: {
            linux-x64: ({ "if": $own } | merge (do $job [self-hosted Linux X64]) | merge { steps: [$checkout { run: "nu gate.nu settings --check" } $gate] })
            macos-arm64: ({ needs: linux-x64, "if": $"\(($own)\) && vars.($MACOS_VARIABLE) == 'true'" } | merge (do $job [self-hosted macOS ARM64]) | merge { steps: [$checkout $gate] })
        }
    }
}

def events-of [flow: record]: nothing -> list<string> {
    match ($flow.on | describe --detailed | get type) {
        "record" => ($flow.on | columns)
        "list" => $flow.on
        _ => [$flow.on]
    }
}

def check-workflows [ctx: record]: nothing -> record {
    let gate = ($ctx.tree | path join ".github" "workflows" "gate.yml")
    let wanted = (gate-flow)
    let checks = ($wanted.jobs | columns)
    let held = if ($gate | path exists) { open --raw $gate | from yaml } else { {} }
    let differs = if $held == $wanted { [] } else {
        let parts = ($wanted | columns | append ($held | columns) | uniq | where { |key| ($held | get --optional $key) != ($wanted | get --optional $key) })
        [$"  gate.yml is not the workflow gate.nu states \(`gate-flow`), so a passing job would not mean the gate ran; it differs in: ($parts | str join ', ')\n($wanted | to yaml)"]
    }
    let found = (glob ($ctx.tree | path join ".github" "workflows" "*.{yml,yaml}") | sort | each { |file|
        let name = ($file | path basename)
        let flow = (open --raw $file | from yaml)
        let events = (events-of $flow)
        let unlisted = ($flow.jobs | values | each { |job| $job.steps? | default [] | each { |step| $step.uses? } | append $job.uses? } | flatten | compact | where $it not-in $ACTIONS)
        let writers = if $name == "release.yml" { [] } else { $flow.jobs | items { |id, job| if ($job.permissions? | to json --raw) =~ 'write' { $id } } | compact }
        let release = if $name != "release.yml" { [] } else {
            let unadmitted = ($flow.jobs | items { |id, job| if $id != "admit" and ("admit" not-in ([$job.needs?] | flatten | compact) or not ($job.if? | default "" | str contains $RELEASE_GO)) { $id } } | compact)
            [
                (if $events != [workflow_dispatch] { $"runs on ($events | str join ', '): release.yml runs only when an administrator starts it by hand \(workflow_dispatch)" })
                (if ($flow.jobs.admit?.if? | default "") != $RELEASE_GUARD { $"has no job admit guarded by `($RELEASE_GUARD)`: a release is cut only by hand on main" })
                (if ($unadmitted | is-not-empty) { $"runs ($unadmitted | str join ', ') without needing admit and `($RELEASE_GO)`: nothing is built or published before admit checked the commit, the gate run and who started it" })
            ]
        }
        let decoys = if $name == "gate.yml" { [] } else { $flow.jobs | items { |id, job| let shown = ($job.name? | default $id | into string); if $shown =~ '\$\{\{' or ($shown | str trim | str lowercase) in $checks { $shown } } | compact }
        [
            (if $name != "gate.yml" and ($events | any { |event| $event not-in $FLOW_EVENTS }) { $"runs on ($events | str join ', '): only gate.yml runs on a pull request, and only for a branch of this repository; every other workflow runs on ($FLOW_EVENTS | str join ', ')" })
            ...$release
            (if ($decoys | is-not-empty) { $"has a job reported as ($decoys | str join ', '): only gate.yml's jobs carry the names of the required checks \(($checks | str join ', ')), and no other job's name holds an expression, which could render one" })
            (if ($flow.permissions? | to json --raw) != "{}" { "has no top-level `permissions: {}`" })
            (if ($unlisted | is-not-empty) { $"uses ($unlisted | str join ', '): use only the actions in gate.nu's ACTIONS, each pinned by its full commit SHA, which `nu gate.nu settings` allows and nothing else" })
            (if ($writers | is-not-empty) { $"grants write to ($writers | str join ', '): only release.yml writes; a token that writes can create the v* tags nothing but the release may create" })
            (if (open --raw $file) =~ '(?i)accept.skip' { "accepts a skip by name: a workflow runs `nu gate.nu full --runner`, which skips only what the other OS builds" })
        ] | compact | each { |problem| $"  ($name) ($problem)" }
    } | flatten)
    require-none ($found | append $differs) "AGENTS.md: workflows run on the owner's own machines for a public repo, and only the repo settings keep a fork's pull request off them:"
}

def lexer [file: string]: nothing -> string {
    let slashes = '//[^\n]*|/\*.*?(?:\*/|\z)'
    let kinds = match ($file | path parse | get extension) {
        "rs" => { str: r##'b?r(?<a>#*)".*?"\k<a>|b?"(?:\\.|[^"\\])*"|b?'(?:\\.[^'\n]*|[^'\\\n])''##, com: $slashes }
        "swift" => { str: r##'(?<a>#*)""".*?"""\k<a>|(?<b>#*)"(?:\\.|[^"\\\n])*"\k<b>'##, com: $slashes }
        "lean" => { str: r##'"(?:\\.|[^"\\])*"'##, com: '--[^\n]*|/-.*?(?:-/|\z)', other: r##'[^"'`/#\w-]+'## }
        "nu" => { str: r##'r(?<a>#+)'.*?'\k<a>|"(?:\\.|[^"\\])*"|'[^']*'|`[^`]*`'##, com: '(?<![^\s])#[^\n]*' }
        _ => { str: r##'`(?:\\.|\$\{(?:[^{}`]|`(?:\\.|[^`\\])*`)*\}|[^`\\])*`|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|(?<![\w)\]])(?<![\w)\]] )/(?![/*])(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n\[])+/'##, com: $slashes }
    }
    ['(?s)(?<str>' $kinds.str ')|(?<com>' $kinds.com r##')|(?<other>\w+|'## ($kinds.other? | default r##'[^"'`/#\w]+'##) r##'|.)'##] | str join
}

def commented [file: string, text: string]: nothing -> list<int> {
    let mark = (char --unicode "1")
    $text
    | str replace --all $mark ""
    | parse --regex (lexer $file)
    | each { |token| if $token.com == null { $"($token.str)($token.other)" } else { $token.com | str replace --all --regex '[^\n]+' $mark } }
    | str join
    | lines
    | enumerate
    | where { |row| $row.item | str contains $mark }
    | each { |row| $row.index + 1 }
}

def added [repo: path, base: string, tree: string]: nothing -> table {
    git $repo ["-c" "core.quotePath=false" "diff" "-U0" "--no-color" "--no-ext-diff" "--no-renames" $base $tree "--" "*.rs" "*.swift" "*.ts" "*.mjs" "*.nu" "*.lean"]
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
    let found = ($ctx.added | group-by file | items { |file, rows|
        let marked = (commented $file (open --raw ($ctx.tree | path join $file) | decode utf-8))
        $rows | where { |row| $row.line in $marked and not ($row.text starts-with "#!" or $row.text starts-with "// swift-tools-version:") }
    } | flatten)
    require-none ($found | each { |row| $"  ($row.file):($row.line): ($row.text | str trim)" }) "added lines hold code comments (AGENTS.md: add no code comments):"
}

def check-guide [ctx: record]: nothing -> record {
    let text = (open --raw ($ctx.tree | path join $GUIDE) | decode utf-8)
    let exists = { |path| $ctx.tree | path join $path | path exists }
    let modes = (open --raw ($ctx.tree | path join "gate.nu") | decode utf-8 | parse --regex 'def "main (?<mode>[\w-]+)[ "]' | get mode | uniq)
    let paths = ($text | parse --regex '`(?<path>[\w.-]+/[\w./-]*?)(?::(?<name>[\w-]+))?`' | each { |cite|
        if ".." in ($cite.path | split row "/") {
            $"  `($cite.path)` leaves the tree"
        } else if not (do $exists $cite.path) {
            $"  `($cite.path)` does not exist"
        } else if ($cite.name | is-not-empty) and not ((open --raw ($ctx.tree | path join $cite.path) | decode utf-8) =~ ('(?<![\w-])' + $cite.name + '(?![\w-])')) {
            $"  `($cite.path)` has no `($cite.name)`"
        }
    })
    let gate = ($text | parse --regex '\bnu gate\.nu (?<mode>[a-z][\w-]*)' | where mode not-in $modes | each { |cite| $"  `nu gate.nu ($cite.mode)` is no mode of gate.nu" })
    let examples = ($text | parse --regex '--example (?<name>\w+)' | where { |cite| not (do $exists $"core/examples/($cite.name).rs") } | each { |cite| $"  `--example ($cite.name)`: core/examples/($cite.name).rs does not exist" })
    let scripts = ($text | parse --regex '\bnu (?<script>[\w./-]+\.nu)\b' | where { |cite| not (do $exists $cite.script) } | each { |cite| $"  `nu ($cite.script)` does not exist" })
    let wide = ($text | lines | enumerate | where { |line| ($line.item | str length -g) > 100 } | each { |line| $"  line ($line.index + 1) is wider than 100 columns" })
    let wrong = ($paths | append $gate | append $examples | append $scripts | append $wide | compact | uniq)
    require-none $wrong $"($GUIDE) cites what the tree does not have; fix the guide with the change that moved it:"
}

def spec-rows [file: string, text: string]: nothing -> list<record> {
    mut header = []
    mut rows = []
    for line in ($text | lines) {
        if not ($line starts-with "|") {
            $header = []
            continue
        }
        let cells = ($line | str trim | split row "|" | skip 1 | drop 1 | str trim)
        if ($cells.0? == "Id") {
            $header = $cells
        } else if ($header | is-not-empty) and ($cells.0? | default "") =~ '^[A-Z]+\d+$' {
            let column = ($header | enumerate | where { |entry| $entry.item starts-with "Check" } | get index.0)
            let check = ($cells | get --optional $column | default "")
            let planned = ($header | get $column) =~ 'PLANNED' or ($check starts-with "PLANNED")
            $rows = ($rows | append { file: $file, id: $cells.0, check: $check, planned: $planned, shape: (if ($cells | length) != ($header | length) { $"has ($cells | length) cells where its header has ($header | length)" }) })
        }
    }
    $rows
}

def check-cites [ctx: record]: nothing -> record {
    let exists = { |path| $ctx.tree | path join $path | path exists }
    let resolve = { |path| [$path $"core/examples/($path)"] | where { |candidate| do $exists $candidate } | get 0? }
    let modes = (open --raw ($ctx.tree | path join "gate.nu") | decode utf-8 | parse --regex 'def "main (?<mode>[\w-]+)[ "]' | get mode | uniq)
    let rows = (glob ($ctx.tree | path join "spec" "*.md") | sort | each { |file| spec-rows ($file | path relative-to $ctx.tree) (open --raw $file | decode utf-8) } | flatten | where planned == false)
    let wrong = ($rows | each { |row|
        let cites = ($row.check | parse --regex '`(?<path>[\w.-]+(?:/[\w.-]+)*/?)(?::(?<name>[\w-]+(?:::[\w-]+)*))?`' | where { |cite|
            let parts = ($cite.path | split row "/")
            ".." not-in $parts and (if ($cite.name | is-empty) { ($parts | length) > 1 and (do $resolve $parts.0) != null } else { $cite.path =~ '[/.]' })
        })
        let paths = ($cites | each { |cite|
            let found = (do $resolve $cite.path)
            if $found == null {
                $"`($cite.path)` does not exist"
            } else if ($cite.name | is-not-empty) {
                let text = (open --raw ($ctx.tree | path join $found) | decode utf-8)
                let gone = ($cite.name | split row "::" | where { |word| not ($text =~ ('(?<![\w-])' + $word + '(?![\w-])')) })
                if ($gone | is-not-empty) { $"`($found)` has no `($gone | str join '::')`" }
            }
        })
        let smokes = ($row.check | parse --regex '`(?<name>\w+_smoke)`|--example (?<example>\w+)' | each { |cite| [$cite.name $cite.example] | compact --empty | first })
        let examples = ($smokes | where { |name| not (do $exists $"core/examples/($name).rs") } | each { |name| $"`($name)`: core/examples/($name).rs does not exist" })
        let gate = ($row.check | parse --regex '\bnu gate\.nu (?<mode>[a-z][\w-]*)' | get mode)
        let unmoded = ($gate | where $it not-in $modes | each { |mode| $"`nu gate.nu ($mode)` is no mode of gate.nu" })
        let none = if ($cites | is-empty) and ($smokes | is-empty) and ($gate | is-empty) { "cites no check: name a path, a `path:name`, a smoke or a gate mode, or mark the row PLANNED" }
        $paths | append $examples | append $unmoded | append $none | append $row.shape | compact | each { |problem| $"  ($row.file) ($row.id): ($problem)" }
    } | flatten)
    let planted = (sh $ctx.tree {} ["nu" "--no-config-file" "-c" "use gate.nu [anchors]; anchors . | each { print $in } | ignore"])
    let problems = ($wrong | append (if $planted.ok { $planted.text | lines } else { $"  gate.nu cannot build its selftest plants from this tree:\n($planted.text)" }))
    if ($problems | is-empty) {
        return { status: pass, note: $"($rows | length) rows not PLANNED cite only what the tree has" }
    }
    { status: fail, note: $"a spec row's Check cites, or a selftest plant edits, what the tree does not have; change the row or the plant with the change that moved it:\n($problems | str join "\n")" }
}

def check-fmt [ctx: record]: nothing -> record {
    verdict [
        { dir: $ctx.tree, run: ["cargo" "fmt" "--all" "--check"] }
        { dir: ($ctx.tree | path join "linux"), run: ["cargo" "fmt" "--check"] }
    ]
}

def check-clippy [ctx: record]: nothing -> record {
    verdict [{ dir: $ctx.tree, env: { CARGO_TARGET_DIR: $ctx.build, CLIPPY_CONF_DIR: $ctx.tree }, run: ["cargo" "clippy" "--workspace" "--all-targets" "--locked" "--" "-D" "warnings"] }]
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
    verdict [{ dir: $dir, env: { CARGO_TARGET_DIR: ($ctx.build | path join "linux"), CLIPPY_CONF_DIR: $ctx.tree }, run: ["nix" "develop" $"path:($dir)" "-c" ...$command] }]
}

def check-linux-build [ctx: record]: nothing -> record {
    let built = (check-linux $ctx ["cargo" "build" "--locked"])
    if $built.status != pass {
        return $built
    }
    let scratch = (mktemp --directory --tmpdir-path (home) "snapshot.XXXXXX")
    let shots = ($scratch | path join "shots")
    let app = ($ctx.build | path join "linux" "debug" "local-studio")
    let drawn = (verdict [{ dir: $scratch, env: { G_DEBUG: "fatal-criticals" }, run: (on-display $ctx.tree $scratch [$app "--snapshot" $shots $WEB_SCENE]) }])
    let missing = not ($shots | path join $"($WEB_SCENE).png" | path exists)
    let left = (sweep $scratch)
    if $drawn.status == pass and $missing {
        return { status: fail, note: $"`local-studio --snapshot` drew no ($WEB_SCENE)" }
    }
    if $drawn.status == pass and $left.held {
        return { status: fail, note: $"($scratch) cannot be removed after the snapshot: ($left.note)" }
    }
    { status: $drawn.status, note: ([$drawn.note $left.note] | compact --empty | str join "\n") }
}

def check-macos [ctx: record]: nothing -> record {
    if $nu.os-info.name != "macos" {
        return { status: skip, note: "the Swift app builds only on macOS" }
    }
    ^find $ctx.tree -type f -not -path "*/node_modules/*" -exec touch "{}" +
    verdict [
        { dir: $ctx.tree, env: { CARGO_TARGET_DIR: $ctx.build }, run: ["env" "-u" "DEVELOPER_DIR" "nu" "macos/build.nu"] }
        { dir: ($ctx.tree | path join "macos"), env: { TOOLCHAIN_DIR: "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain" }, run: ["nix" "run" "nixpkgs#swiftlint" "--" "lint" "--strict"] }
    ]
}

def check-anneal [ctx: record]: nothing -> record {
    if $nu.os-info.name != "linux" or $nu.os-info.arch != "x86_64" {
        return { status: skip, note: "the Anneal toolchain is published for x86-64 Linux only" }
    }
    let pins = (open --raw ($ctx.tree | path join $ANNEAL_LOCK) | lines | where $it != "" | parse "{key} {value}" | transpose -r -d)
    if (which cargo-anneal | is-empty) {
        return { status: skip, note: $"cargo-anneal is not on PATH: `cargo install cargo-anneal --version =($pins.cargo-anneal) --locked`, then `cargo anneal setup`" }
    }
    let version = ((sh $ctx.tree {} ["cargo" "anneal" "--version"]).text | str trim | str replace --regex '^cargo-anneal ' "")
    let cache = ($env.CARGO_HOME? | default ($nu.home-dir | path join ".cargo") | path join "registry" "cache")
    let crate = (glob ($cache | path join "*" $"cargo-anneal-($version).crate") | get 0?)
    let source = if $crate == null {
        { manifest: {}, sum: $"no cargo-anneal-($version).crate under ($cache)" }
    } else {
        { manifest: (^tar -xzOf $crate $"cargo-anneal-($version)/Cargo.toml" | from toml), sum: (open --raw $crate | hash sha256) }
    }
    let receipt = ($ctx.tree | path dirname | path join "anneal-receipt.json")
    rm -f $receipt
    let run = (sh ($ctx.tree | path join "decide") {} ["cargo" "anneal" "verify" "--request" "anneal.json" "--receipt-out" $receipt])
    if not $run.ok {
        return { status: fail, note: $"cargo anneal verify --request decide/anneal.json\n($run.text)" }
    }
    let read = (open $receipt)
    let found = {
        cargo-anneal: $version
        crate: $source.sum
        archive: ($source.manifest.package?.metadata?.exocrate? | default [] | where os == "linux" and arch == "x86_64" | get sha256 | str join " ")
        capture: $read.capture_binary_sha256
        status: $read.status
        scope: $read.scope.kind
        taint: ($read.taint_reasons | str join ", ")
        uncovered: ($ANNEAL_ROOTS | where $it not-in ($read.selected | get path) | str join ", ")
    }
    let wanted = ($pins | select cargo-anneal crate archive capture | merge { status: "crate_verified", scope: "crate", taint: "", uncovered: "" })
    let wrong = ($wanted | columns | where { |key| ($found | get $key) != ($wanted | get $key) })
    require-none ($wrong | each { |key| $"  ($key): found ($found | get $key), wanted ($wanted | get $key)" }) $"the Anneal run is not the one the law needs: ($ANNEAL_LOCK) pins the cargo-anneal on PATH, the crate it was built from, the toolchain archive it downloads and the capture binary, and the receipt is crate_verified over the whole crate, untainted, covering ($ANNEAL_ROOTS | str join ', '):"
}

def computer [tree: path]: nothing -> bool {
    $tree | path join "core" "examples" $"($COMPUTER).rs" | path exists
}

def using [scratch: path]: nothing -> list<int> {
    ps --long | where { |run| $run.pid != $nu.pid and ([$run.command ($run.cwd? | default "") ...($run.environment? | default [])] | any { |text| $text | str contains $scratch }) } | get pid
}

def sweep [scratch: path]: nothing -> record {
    mut waited = 0
    while (using $scratch | is-not-empty) and $waited < $STOP_BOUND {
        sleep 1sec
        $waited = $waited + 1
    }
    let stuck = (using $scratch)
    for pid in $stuck {
        try { kill --force $pid }
    }
    mut tries = 0
    loop {
        try { rm -r -f $scratch }
        sleep 1sec
        $tries = $tries + 1
        if not ($scratch | path exists) or $tries >= 5 {
            break
        }
    }
    let killed = if ($stuck | is-empty) { "" } else { $"killed ($stuck | str join ', '), still running on the scratch dir ($STOP_BOUND) s after the daemon was told to stop" }
    { held: ($scratch | path exists), note: $killed }
}

def unwired [tree: path]: nothing -> string {
    [
        ...(glob ($tree | path join "core" "examples" "*smoke.rs") | path parse | get stem | where $it not-in [...$SMOKES ...$LINUX_SMOKES $COMPUTER] | sort)
        $"the GUI smokes \(`local-studio --smoke`, `--smoke-kernel`, `--smoke-providers`, every `--snapshot` scene but ($WEB_SCENE); `LocalStudio +smoke`, `+smoke-*`, `+snapshot`)"
        "linux/bundle.nu"
        (if ($tree | path join "release.nu" | path exists) { "release.nu and the release workflow" })
        (if (computer $tree) and $nu.os-info.name != "linux" { $"($COMPUTER) \(it runs only on Linux, in the linux/ dev shell)" })
        (if $nu.os-info.name != "linux" { $"($LINUX_SMOKES | str join ', ') \(only on Linux)" })
    ] | compact | str join ", "
}

def on-display [tree: path, scratch: path, command: list<string>]: nothing -> list<string> {
    let home = ($scratch | path join "home")
    let session = ($scratch | path join "run")
    mkdir $home $session
    ^chmod 700 $session
    let bus = 'exec dbus-run-session --config-file="$(dirname "$(readlink -f "$(command -v dbus-daemon)")")/../share/dbus-1/session.conf" -- "$@"'
    [
        "nix" "develop" $"path:($tree | path join 'linux')" "-c"
        "env" $"HOME=($home)" $"XDG_CONFIG_HOME=($home)/.config" $"XDG_DATA_HOME=($home)/.local/share" $"XDG_CACHE_HOME=($home)/.cache"
        $"XDG_RUNTIME_DIR=($session)" "GDK_BACKEND=x11" "GSK_RENDERER=cairo"
        "xvfb-run" "-a" "-s" "-screen 0 1600x1000x24" "sh" "-c" $bus "sh" ...$command
    ]
}

def build-examples [ctx: record, chosen: list<string>]: nothing -> record {
    verdict [{ dir: $ctx.tree, env: { CARGO_TARGET_DIR: $ctx.build }, run: ["cargo" "build" "--locked" "-p" "local-studio-core" ...$chosen] }]
}

def run-smoke [ctx: record, binary: path, name: string, extra: list<string>]: nothing -> record {
    let examples = ($ctx.build | path join "debug" "examples")
    let scratch = (mktemp --directory --tmpdir-path (home) "smoke.XXXXXX")
    let run = [($examples | path join $name) $binary $scratch ...$extra]
    let ran = (sh $examples {} (if $name == $COMPUTER { on-display $ctx.tree $scratch $run } else { $run }))
    for socket in (glob ($scratch | path join "**" "d.sock")) {
        sh $examples {} [($examples | path join "smoke") "--stop" $socket]
    }
    let left = (sweep $scratch)
    if not $ran.ok {
        return { status: fail, note: $"($name)\n($ran.text)" }
    }
    if $left.held {
        return { status: fail, note: $"($name)\n($scratch) cannot be removed after the smoke and its daemon stopped \(AGENTS.md: stop the daemon after, and leave no scratch): ($left.note)" }
    }
    { status: pass, note: (if ($left.note | is-not-empty) { $"($name): ($left.note)" } else { "" }), text: $ran.text }
}

def check-smokes [ctx: record]: nothing -> record {
    if ($env.EUKHE_BIN? | is-not-empty) {
        let pinned = (eukhe tag $ctx.tree | str replace "eukhe-v" "")
        let said = (sh $ctx.tree {} [($env.EUKHE_BIN | path expand) "--version"])
        let version = ($said.text | lines | get 0? | default "" | str trim | str replace --regex '^eukhe\s*v?' "")
        if not $said.ok or $version != $pinned {
            return { status: fail, note: $"EUKHE_BIN ($env.EUKHE_BIN) is eukhe ($version | default --empty 'of no version'), and Cargo.toml pins ($pinned)" }
        }
    }
    if ($env.LOCAL_STUDIO_SMOKE_AGENT? | is-empty) {
        return { status: skip, note: "LOCAL_STUDIO_SMOKE_AGENT is not set, and the smokes drive the real model from a logged-in agent dir" }
    }
    let desktop = (computer $ctx.tree) and $nu.os-info.name == "linux"
    if $desktop and (which nix | is-empty) {
        return { status: skip, note: $"nix is not on PATH, and ($COMPUTER) drives a GTK app on the X server, D-Bus and AT-SPI bus of the linux/ dev shell" }
    }
    let built = (build-examples $ctx ["--examples"])
    if $built.status != pass {
        return $built
    }
    let binary = (eukhe binary $ctx.tree ($ctx.target | path join "eukhe"))
    mut notes = []
    for name in [...(if $desktop { [$COMPUTER] } else { [] }) ...$SMOKES ...(if $nu.os-info.name == "linux" { $LINUX_SMOKES } else { [] })] {
        let ran = (run-smoke $ctx $binary $name [])
        if $ran.status != pass {
            return $ran
        }
        $notes = ($notes | append $ran.note)
    }
    { status: pass, note: ($notes | compact --empty | str join "\n") }
}

def check-selftest [ctx: record]: nothing -> record {
    let nested = { GIT_DIR: $ctx.repo, LOCAL_STUDIO_GATE_DIR: (home | path join "nested"), CARGO_TARGET_DIR: $ctx.target }
    let run = ["nu" ($ctx.tree | path join "gate.nu") "selftest" "--at" $ctx.rev]
    let ran = (sh $ctx.tree $nested $run)
    if not $ran.ok {
        return { status: fail, note: $"($run | str join ' ')\n($ran.text)" }
    }
    { status: pass, note: ($ran.text | lines | where $it starts-with "UNPROVEN" | str join "\n") }
}

def check [name: string, ctx: record]: nothing -> record {
    match $name {
        "pin" => (check-pin $ctx)
        "version" => (check-version $ctx)
        "comments" => (check-comments $ctx)
        "workflows" => (check-workflows $ctx)
        "guide" => (check-guide $ctx)
        "cites" => (check-cites $ctx)
        "fmt" => (check-fmt $ctx)
        "clippy" => (check-clippy $ctx)
        "controller-typecheck" => (check-controller $ctx "typecheck")
        "controller-test" => (check-controller $ctx "test")
        "linux-clippy" => (check-linux $ctx ["cargo" "clippy" "--all-targets" "--locked" "--" "-D" "warnings"])
        "linux-build" => (check-linux-build $ctx)
        "macos" => (check-macos $ctx)
        "smokes" => (check-smokes $ctx)
        "anneal" => (check-anneal $ctx)
        "selftest" => (check-selftest $ctx)
        _ => { error make { msg: $"no check named ($name)" } }
    }
}

def runs []: nothing -> list<string> {
    ps --long | each { |run| $"($run.pid) ($run.start_time | format date '%s')" }
}

def lock [slot: path] {
    mkdir $slot
    let file = ($slot | path join "lock")
    let mine = ($slot | path join $"lock.($nu.pid)")
    let reap = ($slot | path join "lock.reap")
    runs | where { |run| $run starts-with $"($nu.pid) " } | first | save -f $mine
    let held = { || try { open --raw $file | decode utf-8 | str trim } catch { null } }
    mut told = false
    mut failed = 0
    loop {
        if (do { ^ln $mine $file } | complete | get exit_code) == 0 {
            break
        }
        let holder = (do $held)
        if ($holder | is-not-empty) and $holder in (runs) {
            if not $told {
                print $"WAITING for gate run ($holder | split row ' ' | first) to finish: gate runs take ($slot) one at a time"
                $told = true
            }
            $failed = 0
            sleep 2sec
            continue
        }
        if $holder != null and (do { ^mkdir $reap } | complete | get exit_code) == 0 {
            if (do $held) == $holder {
                rm -f $file
            }
            ^rmdir $reap
        }
        $failed = $failed + 1
        if $failed > 50 {
            rm -f $mine
            error make { msg: $"($file) cannot be taken, and no live gate run holds it: remove it and ($reap)" }
        }
        sleep 100ms
    }
    rm -f $mine
}

def materialize [repo: path, slot: path, tree: string]: nothing -> path {
    let dir = ($slot | path join "tree")
    mkdir $dir
    rm -f ($slot | path join "index.lock")
    cd $dir
    with-env { GIT_DIR: $repo, GIT_WORK_TREE: $dir, GIT_INDEX_FILE: ($slot | path join "index") } {
        for command in [["read-tree" "--reset" "-u" $tree] ["checkout-index" "-a" "-f" "-u"] ["clean" "-f" "-d" "-q"] ["diff-files" "--quiet"]] {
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

def judge [mode: string, label: string, repo: path, rev: string, base: string, scoped: bool, accept: list<string>]: nothing -> bool {
    let slot = (home | path join (if $mode == "fast" { $"fast-($repo | hash md5 | str substring 0..<8)" } else { "push" }))
    lock $slot
    let tree = (git $repo ["rev-parse" $"($rev)^{tree}"])
    let changed = (git $repo ["-c" "core.quotePath=false" "diff" "--name-only" "--no-renames" $base $tree] | lines)
    let target = (target)
    let ctx = { mode: $mode, repo: $repo, rev: $rev, base: $base, id: $tree, history: (if $mode == "fast" { "HEAD" } else { $rev }), tree: (materialize $repo $slot $tree), target: $target, build: ($target | path join "gate"), added: (added $repo $base $tree) }
    let unread = if $HASHES in $changed { [smokes] } else { [] }
    let due = (catalog | where { |entry| $mode in $entry.modes } | where { |entry|
        let needed = not $scoped or ($entry.paths | is-empty) or ($changed | any { |path| $path =~ $entry.paths })
        if not $needed {
            print $"NOT NEEDED ($entry.name): no changed path matches ($entry.paths)"
        }
        $needed
    })
    let run = { |entry|
        let start = (date now)
        let locked = $entry.lane in $LOCKED
        if $locked {
            lock (builder)
        }
        let result = (try { check $entry.name (if $locked { $ctx | update tree (materialize $repo $ctx.build $tree) } else { $ctx }) } catch { |failure| { status: fail, note: $failure.msg } })
        if $locked {
            rm -f (builder | path join "lock")
        }
        let took = (((date now) - $start) / 1sec | math round)
        match $result.status {
            "pass" => { print ($"PASS ($entry.name) \(($took) s)\n($result.note)" | str trim) }
            "skip" if $entry.name in $accept and $entry.name not-in $unread => { print $"SKIPPED ($entry.name): ($result.note)\n!!! ACCEPTED BY --accept-skip ($entry.name): THIS TREE WAS NOT CHECKED BY IT !!!" }
            "skip" => {
                let way = if $entry.name in $unread { $"--accept-skip ($entry.name) is refused: ($HASHES) changed, and a hash is judged only where it is read, by ($entry.name)" } else { $"run it where it can run, or pass --accept-skip ($entry.name)" }
                print $"SKIPPED ($entry.name): ($result.note)\n  a skipped check rejects the tree; ($way)"
                $"($entry.name):skipped"
            }
            _ => {
                print $"FAIL ($entry.name) \(($took) s; law ($entry.law): ($LAWS | get $entry.law))\n($result.note)"
                $entry.name
            }
        }
    }
    let lanes = ($due | group-by lane | transpose lane checks)
    let beside = ($lanes | where lane not-in $ALONE | par-each { |lane| $lane.checks | each $run })
    let alone = ($lanes | where lane in $ALONE | each { |lane| $lane.checks | each $run })
    let rejected = ($beside | append $alone | flatten)
    rm -f ($slot | path join "lock")
    if $mode == "full" {
        print $"NOT RUN (unwired $ctx.tree): no gate check runs them yet, so this verdict says nothing about them"
    }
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

def github-repo []: nothing -> string {
    if ($env.GH_REPO? | is-not-empty) {
        return $env.GH_REPO
    }
    let url = (do { ^git remote get-url origin } | complete | get stdout | str trim)
    let found = ($url | parse --regex 'github\.com[:/](?<repo>[\w.-]+/[\w.-]+?)(?:\.git)?$' | get repo.0? | default "")
    if ($found | is-empty) {
        error make { msg: $"origin is ($url | default --empty 'not set'), not a GitHub repository: set GH_REPO=<owner>/<repo>" }
    }
    $found
}

def gh-api [path: string, --method: string = "GET", --body: any]: nothing -> any {
    let result = if $body == null {
        do { ^gh api --method $method $path } | complete
    } else {
        $body | to json --raw | do { ^gh api --method $method $path --input - } | complete
    }
    if $result.exit_code != 0 {
        error make { msg: $"gh api --method ($method) ($path): ($result.stdout | str trim) ($result.stderr | str trim)" }
    }
    if ($result.stdout | str trim | is-empty) { null } else { $result.stdout | from json }
}

def pick [wanted: any, found: any]: nothing -> any {
    let kind = { |value| $value | describe --detailed | get type }
    match [(do $kind $wanted) (do $kind $found)] {
        ["record" "record"] => ($wanted | columns | reduce --fold {} { |key, picked| $picked | insert $key (pick ($wanted | get $key) ($found | get --optional $key)) })
        ["list" "list"] => {
            if ($wanted | is-empty) {
                $found
            } else if (do $kind $wanted.0) == "record" {
                let key = ($wanted.0 | columns | first)
                let keys = ($wanted | get $key)
                $wanted | each { |item| pick $item ($found | where { |other| ($other | get --optional $key) == ($item | get $key) } | get 0?) } | append ($found | where { |other| ($other | get --optional $key) not-in $keys })
            } else {
                $found | sort
            }
        }
        _ => $found
    }
}

def settings-wanted [repo: string]: nothing -> list<record> {
    let root = $"repos/($repo)"
    let macos = (gh-api $"($root)/actions/runners?per_page=100" | get runners | any { |runner| ["macOS" "ARM64"] | all { |label| $label in ($runner.labels | get name) } })
    let checks = ([linux-x64] | append (if $macos { [macos-arm64] } else { [] }) | each { |context| { context: $context, integration_id: $ACTIONS_APP } })
    let refs = { |include| { ref_name: { include: [$include], exclude: [] } } }
    [
        { name: "Actions run only the selected actions, each pinned by its full commit SHA, and the owner's own (GitHub allows those whenever actions are selected)", path: $"($root)/actions/permissions", wanted: { enabled: true, allowed_actions: selected, sha_pinning_required: true } }
        { name: "the selected actions are exactly gate.nu's ACTIONS", path: $"($root)/actions/permissions/selected-actions", wanted: { github_owned_allowed: false, verified_allowed: false, patterns_allowed: $ACTIONS } }
        { name: "the default GITHUB_TOKEN only reads and approves no pull request", path: $"($root)/actions/permissions/workflow", wanted: { default_workflow_permissions: read, can_approve_pull_request_reviews: false } }
        { name: "a workflow run for an outside contributor's pull request waits for an approval", path: $"($root)/actions/permissions/fork-pr-contributor-approval", wanted: { approval_policy: all_external_contributors } }
        { name: $"($MACOS_VARIABLE) says whether a macOS ARM64 runner is registered, and so whether the macos-arm64 gate job runs", path: $"($root)/actions/variables/($MACOS_VARIABLE)", create: $"($root)/actions/variables", wanted: { name: $MACOS_VARIABLE, value: ($macos | into string) } }
        {
            name: $"main takes only a commit whose ($checks | get context | str join ' and ') gate jobs passed, is never force-pushed or deleted, and nobody bypasses that"
            ruleset: $"($root)/rulesets"
            wanted: {
                name: main
                target: branch
                enforcement: active
                conditions: (do $refs "refs/heads/main")
                bypass_actors: []
                rules: [
                    { type: deletion }
                    { type: non_fast_forward }
                    { type: required_status_checks, parameters: { strict_required_status_checks_policy: true, do_not_enforce_on_create: false, required_status_checks: $checks } }
                ]
            }
        }
        {
            name: "v* tags are never moved or deleted, by anyone"
            ruleset: $"($root)/rulesets"
            wanted: {
                name: release-tags-fixed
                target: tag
                enforcement: active
                conditions: (do $refs "refs/tags/v*")
                bypass_actors: []
                rules: [{ type: update } { type: deletion }]
            }
        }
    ]
}

def read-setting [part: record]: nothing -> record {
    try {
        let read = if ($part.ruleset? | is-empty) {
            { id: null, found: (gh-api $part.path) }
        } else {
            let held = (gh-api $"($part.ruleset)?includes_parents=false" | where name == $part.wanted.name)
            if ($held | is-empty) { { id: null, found: null } } else { { id: $held.0.id, found: (gh-api $"($part.ruleset)/($held.0.id)") } }
        }
        { id: $read.id, found: (pick $part.wanted $read.found) }
    } catch { |failure| { id: null, found: { unreadable: $failure.msg } } }
}

def drifted [parts: list<record>]: nothing -> list<record> {
    $parts | each { |part|
        let read = (read-setting $part)
        if ($read.found | to json --raw) != (pick $part.wanted $part.wanted | to json --raw) {
            $part | merge $read
        }
    } | compact
}

def write-setting [part: record] {
    if ($part.ruleset? | is-not-empty) {
        if $part.id == null {
            gh-api $part.ruleset --method POST --body $part.wanted | ignore
        } else {
            gh-api $"($part.ruleset)/($part.id)" --method PUT --body $part.wanted | ignore
        }
    } else if ($part.create? | is-empty) {
        gh-api $part.path --method PUT --body $part.wanted | ignore
    } else if ($part.found | get --optional name) == null {
        gh-api $part.create --method POST --body $part.wanted | ignore
    } else {
        gh-api $part.path --method PATCH --body $part.wanted | ignore
    }
}

def login-administers [repo: string]: nothing -> any {
    let probe = ({} | to json --raw | do { ^gh api --method POST $"repos/($repo)/rulesets" --input - } | complete)
    let status = (try { $probe.stdout | from json | get status | into string } catch { "" })
    match $status {
        "403" | "404" => null
        "422" => "the gh login of this machine administers the repository (an empty ruleset got past authorization to validation), and every job on a runner can read that login: a runner's login is a fine-grained token with Administration and Variables read-only, and `nu gate.nu settings` runs with the owner's own login on another machine"
        _ => $"gh on this machine could not be asked whether its login administers the repository: ($probe.stdout | str trim) ($probe.stderr | str trim)"
    }
}

def "main settings" [--check] {
    let repo = (github-repo)
    let parts = (settings-wanted $repo)
    let found = (drifted $parts)
    let left = if $check { $found } else {
        for part in $found {
            print $"SETTING ($part.name)"
            write-setting $part
        }
        drifted $parts
    }
    let login = if $check and $env.GITHUB_ACTIONS? == "true" { login-administers $repo }
    if ($left | is-empty) and $login == null {
        print $"SETTINGS ($repo): all ($parts | length) are as gate.nu states"
        return
    }
    for part in $left {
        print $"DRIFT ($part.name)\n  wanted ($part.wanted | to json --raw)\n  found  ($part.found | to json --raw)"
    }
    if $login != null {
        print $"LOGIN ($login)"
    }
    if ($left | is-not-empty) {
        print $"SETTINGS ($repo): ($left | length) of ($parts | length) are not as gate.nu states; `nu gate.nu settings` sets them, with a login that administers the repository"
    }
    exit 1
}

def runner-kind []: nothing -> record {
    match [$nu.os-info.name $nu.os-info.arch] {
        ["linux" "x86_64"] => { labels: [self-hosted Linux X64], archive: "linux-x64" }
        ["macos" "aarch64"] => { labels: [self-hosted macOS ARM64], archive: "osx-arm64" }
        [$os $arch] => { error make { msg: $"no gate job runs on ($os) ($arch): a runner is Linux x64 or macOS arm64" } }
    }
}

def runner-dir []: nothing -> path {
    $nu.home-dir | path join "actions-runner"
}

def runner-gh []: nothing -> path {
    runner-dir | path join "gh"
}

def runner-login [repo: string]: nothing -> string {
    $"the runner's gh reads its login from (runner-gh) alone \(GH_CONFIG_DIR in start.sh), never the user's own. Make a fine-grained token for ($repo) with Administration and Variables read-only, save it to a file only you can read, run\n    GH_CONFIG_DIR='(runner-gh)' gh auth login --hostname github.com --insecure-storage --with-token < <that file>\n  \(--insecure-storage keeps it in that folder, not in the keyring the user's own login shares), delete the file, and run `nu gate.nu runner check`"
}

def runner-service [repo: string, start: path] {
    if $nu.os-info.name == "linux" {
        let unit = ($nu.home-dir | path join ".config" "systemd" "user" $"($RUNNER_UNIT).service")
        mkdir ($unit | path dirname)
        [
            "[Unit]" $"Description=GitHub Actions runner for ($repo)" "After=network-online.target" ""
            "[Service]" $"ExecStart=($start)" "Restart=always" "RestartSec=10" "KillMode=process" ""
            "[Install]" "WantedBy=default.target" ""
        ] | str join "\n" | save -f $unit
        ^systemctl --user daemon-reload
        ^systemctl --user enable --now $RUNNER_UNIT
        if (^loginctl show-user $env.USER --property Linger --value | str trim) != "yes" {
            ^loginctl enable-linger $env.USER
        }
        return
    }
    let plist = ($nu.home-dir | path join "Library" "LaunchAgents" $"($RUNNER_AGENT).plist")
    let log = ($start | path dirname | path join "_diag" "launchd.log")
    mkdir ($plist | path dirname)
    [
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
        '<plist version="1.0"><dict>'
        $"<key>Label</key><string>($RUNNER_AGENT)</string>"
        $"<key>ProgramArguments</key><array><string>($start)</string></array>"
        "<key>RunAtLoad</key><true/>"
        "<key>KeepAlive</key><true/>"
        $"<key>StandardOutPath</key><string>($log)</string>"
        $"<key>StandardErrorPath</key><string>($log)</string>"
        "</dict></plist>"
        ""
    ] | str join "\n" | save -f $plist
    ^launchctl bootstrap $"gui/(^id -u | str trim)" $plist
}

def "main runner install" [--name: string, --agent: path] {
    let kind = (runner-kind)
    let dir = (runner-dir)
    let repo = (github-repo)
    if ($dir | path join ".runner" | path exists) {
        error make { msg: $"($dir) holds a registered runner already: `nu gate.nu runner check` says whether it is right; remove it with its own config.sh to install again" }
    }
    let missing = ($RUNNER_TOOLS | where { |tool| which $tool | is-empty })
    if ($missing | is-not-empty) {
        error make { msg: $"the gate runs ($RUNNER_TOOLS | str join ', '), and ($missing | str join ', ') is not on PATH" }
    }
    let agent = ($agent | default ($env.LOCAL_STUDIO_SMOKE_AGENT? | default "") | path expand)
    if not ($agent | path join "auth.json" | path exists) {
        error make { msg: $"pass --agent or set LOCAL_STUDIO_SMOKE_AGENT to the logged-in agent dir the smokes run from: ($agent | default --empty 'none') has no auth.json" }
    }
    gh-api $"repos/($repo)/actions/permissions" | ignore
    let release = (gh-api "repos/actions/runner/releases/latest")
    let file = $"actions-runner-($kind.archive)-($release.tag_name | str replace --regex '^v' '').tar.gz"
    let digest = ($release.assets | where name == $file | get digest.0? | default "" | str replace "sha256:" "")
    let notes = ($release.body | parse --regex $"<!-- BEGIN SHA ($kind.archive) -->\(?<sum>[0-9a-f]{64})<!-- END SHA ($kind.archive) -->" | get sum.0? | default "")
    mkdir $dir
    let archive = ($dir | path join $file)
    ^gh release download $release.tag_name --repo actions/runner --pattern $file --dir $dir --clobber
    let sum = (open --raw $archive | hash sha256)
    if $sum != $notes or $sum != $digest {
        rm -f $archive
        error make { msg: $"($file) hashes to ($sum), and actions/runner ($release.tag_name) publishes ($notes | default --empty 'no sha256') in its release notes and ($digest | default --empty 'no digest') as the asset's digest: nothing was installed" }
    }
    ^tar -xzf $archive -C $dir
    rm $archive
    let token = (gh-api $"repos/($repo)/actions/runners/registration-token" --method POST | get token)
    let named = ($name | default $"(sys host | get hostname)-($kind.archive)")
    do { cd $dir; ^./config.sh --unattended --url $"https://github.com/($repo)" --token $token --name $named --work _work }
    let paths = ($RUNNER_TOOLS | each { |tool| which $tool | get 0.path | path dirname } | append ["/usr/local/bin" "/usr/bin" "/bin" "/usr/sbin" "/sbin"] | uniq)
    mkdir (runner-gh)
    ^chmod 700 (runner-gh)
    let start = ($dir | path join "start.sh")
    [
        "#!/bin/sh"
        "[ -e /nix/var/nix/profiles/default/etc/profile.d/nix-daemon.sh ] && . /nix/var/nix/profiles/default/etc/profile.d/nix-daemon.sh"
        $"export PATH='($paths | str join ':')'"
        $"export LOCAL_STUDIO_SMOKE_AGENT='($agent)'"
        $"export RUNNER_TOOL_CACHE='($nu.home-dir | path join '.cache' 'rt')'"
        $"export GH_CONFIG_DIR='(runner-gh)'"
        $"unset ($RUNNER_GH_TOKENS | str join ' ')"
        "for name in $(env | grep -o '^EUKHE_[A-Z_]*'); do unset \"$name\"; done"
        $"cd '($dir)' && exec ./run.sh"
        ""
    ] | str join "\n" | save -f $start
    ^chmod +x $start
    runner-service $repo $start
    print $"LOGIN ($dir) is registered with your own login, which administers the repository and must not stay where the runner's jobs can reach it; ($start) points gh elsewhere:\n  (runner-login $repo)"
    sleep 10sec
    main runner check
}

def "main runner check" [] {
    let kind = (runner-kind)
    let dir = (runner-dir)
    $env.GH_CONFIG_DIR = (runner-gh)
    hide-env --ignore-errors ...$RUNNER_GH_TOKENS
    let registered = ($dir | path join ".runner")
    if not ($registered | path exists) {
        error make { msg: $"($dir) holds no registered runner: `nu gate.nu runner install`" }
    }
    let runner = (open --raw $registered | decode utf-8 | str replace --regex '^\x{feff}' "" | from json)
    let repo = ($runner.gitHubUrl | str replace --regex '^https://github\.com/' "")
    let read = (try {
        let runners = (gh-api $"repos/($repo)/actions/runners?per_page=100" | get runners)
        gh-api $"repos/($repo)/actions/permissions" | ignore
        { runners: $runners, unread: null }
    } catch { |failure| { runners: [], unread: $failure.msg } })
    let unread = $read.unread
    let listed = ($read.runners | where name == $runner.agentName)
    let labels = ($listed | get labels.0? | default [] | get name? | default [] | sort)
    let listener = (ps --long | where { |run| ($run.command? | default "") starts-with ($dir | path join "bin" "Runner.Listener") })
    let environment = ($listener | get environment.0? | default [] | parse --regex '^(?<key>[^=]+)=(?<value>.*)$' | transpose --header-row --as-record)
    let path = ($environment.PATH? | default "" | split row (char esep))
    let unfound = ($RUNNER_TOOLS | where { |tool| not ($path | any { |entry| $entry | path join $tool | path exists }) })
    let agent = ($environment.LOCAL_STUDIO_SMOKE_AGENT? | default "")
    let service = if $nu.os-info.name == "linux" {
        let state = { |verb| do { ^systemctl --user $verb $RUNNER_UNIT } | complete | get stdout | str trim }
        let linger = (do { ^loginctl show-user $env.USER --property Linger --value } | complete | get stdout | str trim)
        if (do $state is-enabled) != "enabled" or (do $state is-active) != "active" or $linger != "yes" { $"the systemd user unit ($RUNNER_UNIT) is (do $state is-enabled) and (do $state is-active), linger ($linger): it must be enabled, active and lingering to start at boot" }
    } else {
        if (do { ^launchctl print $"gui/(^id -u | str trim)/($RUNNER_AGENT)" } | complete | get exit_code) != 0 { $"the launchd agent ($RUNNER_AGENT) is not loaded" }
    }
    let problems = [
        ...(if $unread != null {
            [$"gh with the runner's login cannot read the repository's runners and settings, which the gate's first step reads: ($unread)\n  (runner-login $repo)"]
        } else {
            [
                (if ($listed | is-empty) { $"($runner.agentName) is not a runner of the repository ($repo)" } else if $listed.0.status != "online" { $"($runner.agentName) is ($listed.0.status)" })
                (if $labels != ($kind.labels | sort) { $"($runner.agentName) has labels ($labels | str join ', '), and the gate's jobs ask for ($kind.labels | str join ', ')" })
            ]
        })
        ...(if ($listener | is-empty) {
            [$"no ($dir | path join 'bin' 'Runner.Listener') is running" $service]
        } else {
            [
                $service
                (if ($unfound | is-not-empty) { $"the runner's PATH finds no ($unfound | str join ', ')" })
                (if not ($agent | path join "auth.json" | path exists) { $"the runner's LOCAL_STUDIO_SMOKE_AGENT \(($agent | default --empty 'unset')) holds no auth.json, so the smokes would skip" })
                (if ($environment.RUNNER_TOOL_CACHE? | is-empty) { "the runner has no RUNNER_TOOL_CACHE for the gate dir" })
                (if ($environment | columns | any { |key| $key starts-with "EUKHE_" }) { "the runner's environment holds EUKHE_ variables" })
                (if ($environment.GH_CONFIG_DIR? | default "") != (runner-gh) { $"the runner's GH_CONFIG_DIR is ($environment.GH_CONFIG_DIR? | default 'unset'), not (runner-gh), so its jobs' gh reads another login; start.sh exports it" })
                (if ($environment | columns | any { |key| $key in $RUNNER_GH_TOKENS }) { $"the runner's environment holds a gh token \(($environment | columns | where $it in $RUNNER_GH_TOKENS | str join ', ')), which gh prefers to the runner's login" })
            ]
        })
        (if $unread == null { login-administers $repo })
    ] | compact
    if ($problems | is-not-empty) {
        print $"RUNNER ($runner.agentName) of ($repo):\n($problems | each { |problem| $'  ($problem)' } | str join "\n")"
        exit 1
    }
    print $"RUNNER ($runner.agentName) of ($repo): online with labels ($labels | str join ', '), started at boot, PATH finds ($RUNNER_TOOLS | str join ' '), LOCAL_STUDIO_SMOKE_AGENT ($agent), RUNNER_TOOL_CACHE ($environment.RUNNER_TOOL_CACHE), GH_CONFIG_DIR (runner-gh), whose login reads the repository settings and does not administer the repository"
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
    let accept = (accepted $accept_skip) | append ($ELSEWHERE | get $nu.os-info.name)
    let refs = if $remote == null and ($pushed | is-empty) {
        [{ commit: (git $repo ["rev-parse" "HEAD"]), remote: $ZERO }]
    } else {
        $pushed | parse "{ref} {commit} {remote_ref} {remote}" | where commit != $ZERO and remote_ref != "refs/heads/main" and not ($it.remote_ref starts-with $LAND) | select commit remote | uniq-by commit
    }
    if ($refs | is-empty) {
        print "GATE push: nothing to judge here: the server judges a commit on land/, and main takes only a commit it passed"
        return
    }
    let verdicts = ($refs | each { |row|
        let base = (base-of $repo $row.commit ([$row.remote $"refs/remotes/($remote | default origin)/main" "refs/remotes/origin/main" "refs/heads/main"] | where $it != $ZERO))
        judge "push" ($row.commit | str substring 0..<10) $repo $row.commit $base true $accept
    })
    if not ($verdicts | all { |ok| $ok }) {
        exit 1
    }
}

def server-run [repo: string, commit: string]: nothing -> any {
    gh-api $"repos/($repo)/actions/workflows/gate.yml/runs?event=push&head_sha=($commit)" | get workflow_runs | get 0?
}

def why-not [repo: string, run: record]: nothing -> string {
    let jobs = (gh-api $"repos/($repo)/actions/runs/($run.id)/jobs" | get jobs)
    let ended = ($jobs | where conclusion not-in [success skipped] | each { |job|
        let steps = ($job.steps | where conclusion not-in [success skipped] | get name | str join ", ")
        $"($job.name) ($job.conclusion): ($steps)"
    })
    let log = (^gh run view $run.id --log-failed --repo $repo | complete)
    let said = ($log.stdout | lines | parse --regex $SAYS_WHY | get why)
    $ended | append $said | each { |line| $"  ($line)" } | str join "\n"
}

def server-verdict [commit: string] {
    let repo = (github-repo)
    mut run = (server-run $repo $commit)
    mut asked = 0
    while $run == null {
        if $asked == 30 {
            error make { msg: $"GitHub started no gate run for ($commit): is the workflow gate enabled? `gh workflow list --all --repo ($repo)`" }
        }
        $asked = $asked + 1
        sleep 10sec
        $run = (server-run $repo $commit)
    }
    let failed = if $run.status == "completed" and $run.conclusion != "success" { $run.run_attempt } else { 0 }
    if $failed > 0 {
        print $"AGAIN: the jobs of ($run.html_url) that did not pass"
        ^gh run rerun $run.id --failed --repo $repo
    }
    print $"JUDGED BY ($run.html_url)"
    while $run.status != "completed" or $run.run_attempt <= $failed {
        sleep 20sec
        $run = (server-run $repo $commit)
    }
    if $run.conclusion != "success" {
        print (why-not $repo $run)
        let next = if $run.conclusion == "cancelled" { "It was stopped, not rejected" } else { "Fix what the lines above name" }
        error make { msg: $"($commit) did not land: its gate run ended ($run.conclusion), ($run.html_url). ($next); landing the same commit again reruns what did not pass" }
    }
}

def "main land" [] {
    let turn = (builder | path join "land")
    lock $turn
    ^git fetch origin main
    ^git rebase origin/main
    let commit = (^git rev-parse HEAD | str trim)
    let branch = $"($LAND)($commit | str substring 0..<10)"
    ^git -c core.hooksPath=.githooks push origin $"HEAD:($branch)"
    server-verdict $commit
    ^git -c core.hooksPath=.githooks push origin HEAD:refs/heads/main
    ^git -c core.hooksPath=.githooks push origin $":($branch)"
    rm -f ($turn | path join "lock")
}

def smoke-arguments [ctx: record, name: string, given: list<string>]: nothing -> list<string> {
    match $name {
        "browser_smoke" => {
            let installed = (verdict [{ dir: ($ctx.tree | path join "browser"), env: { PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD: "1" }, run: ["bun" "install" "--frozen-lockfile"] }])
            if $installed.status != pass {
                error make { msg: $installed.note }
            }
            let browser = (which chromium chromium-browser google-chrome | get path.0?)
            if ($given | is-empty) and $browser == null {
                error make { msg: "browser_smoke drives a Chromium: put chromium, chromium-browser or google-chrome on PATH, or name one after browser_smoke" }
            }
            $given | default --empty [$browser]
        }
        "optimize_smoke" => ($given | default --empty [(skill-pins fetch $ctx.tree ($ctx.target | path join "skills"))])
        _ => $given
    }
}

def "main smoke" [name: string, ...given: string] {
    let repo = (repository)
    let index = (mktemp --tmpdir "gate-index.XXXXXX")
    cp -f (^git rev-parse --path-format=absolute --git-path index | str trim) $index
    let id = (with-env { GIT_INDEX_FILE: $index } { ^git add --all; ^git write-tree | str trim })
    rm $index
    scrub
    let target = (target)
    let build = ($target | path join "gate")
    lock (builder)
    mkdir (home)
    let ctx = { tree: (materialize $repo $build $id), target: $target, build: $build }
    let extra = (smoke-arguments $ctx $name $given)
    let built = (build-examples $ctx ([$name "smoke" "provider_stub"] | uniq | each { |example| [--example $example] } | flatten))
    let ran = if $built.status != pass { $built } else {
        run-smoke $ctx (eukhe binary $ctx.tree ($target | path join "eukhe")) $name $extra
    }
    rm -f (builder | path join "lock")
    print ($"($ran.text? | default '')($ran.note)" | str trim)
    if $ran.status != pass {
        print $"FAIL ($name) on the working copy \(tree ($id | str substring 0..<10))"
        exit 1
    }
    print $"PASS ($name) on the working copy \(tree ($id | str substring 0..<10)): no commit is judged"
}

def "main full" [--accept-skip: string = "", --runner] {
    let repo = (repository)
    scrub
    let head = (git $repo ["rev-parse" "HEAD"])
    let from = (base-of $repo $head [$SINCE])
    let accept = (accepted $accept_skip) | append (if $runner { $ELSEWHERE | get $nu.os-info.name } else { [] })
    if not (judge "full" ($head | str substring 0..<10) $repo $head $from false $accept) {
        exit 1
    }
}

def edit [path: string, find: string, put: string]: nothing -> record {
    { path: $path, find: $find, put: $put, gone: false }
}

def gone [path: string]: nothing -> record {
    { path: $path, find: "", put: "", gone: true }
}

def second-flow []: nothing -> string {
    $"on:\n  push:\n  workflow_dispatch:\npermissions: {}\njobs:\n  planted:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: ($CHECKOUT)\n      - run: nu gate.nu full --runner\n"
}

def flow-plant [name: string, says: string, find: string, put: string]: nothing -> record {
    { name: $name, mode: fast, expect: [workflows], says: $"planted\\.yml ($says)", plant: [(edit ".github/workflows/planted.yml" "" (second-flow | str replace $find $put))] }
}

def unpinned []: nothing -> path {
    home | path join "eukhe-unpinned"
}

def plants [read: closure]: nothing -> list<record> {
    let manifest = (do $read "Cargo.toml" | from toml)
    let tag = $manifest.workspace.dependencies.eukhe-client.tag
    let version = $manifest.workspace.package.version
    let revision = (do $read "Cargo.lock" | from toml | get package | where name == "eukhe-client" | get source.0 | split row "#" | last)
    let hashes = (do $read $HASHES)
    let skills = (do $read $SKILL_PINS)
    let decide = { spec: (do $read $SPEC), lib: (do $read "decide/src/lib.rs"), lock: (do $read $ANNEAL_LOCK), request: (do $read $ANNEAL_REQUEST), manifest: (do $read "decide/Cargo.toml") }
    let mac = if $nu.os-info.name == "macos" { [macos] } else { [] }
    let flow = ".github/workflows/gate.yml"
    let bumped = [
        (edit "Cargo.toml" $"tag = \"($tag)\"" $"tag = \"($tag)9\"")
        (edit "Cargo.lock" $"tag=($tag)#" $"tag=($tag)9#")
        (edit "linux/Cargo.lock" $"tag=($tag)#" $"tag=($tag)9#")
    ]
    let flip = { |file, line| edit $file $line $"(if ($line | str substring 0..<1) == '0' { '1' } else { '0' })($line | str substring 1..)" }
    let flipped = ($hashes | lines | each { |line| do $flip "eukhe.sha256" $line })
    let skill_flipped = [(do $flip $SKILL_PINS ($skills | lines | get 1? | default ""))]
    let unwrap = "\n#[must_use]\npub fn gate_plant(value: Option<u8>) -> u8 {\n    value.unwrap()\n}\n"
    let cloned = "\n#[must_use]\npub fn gate_plant(value: &str) -> String {\n    let text = value.to_owned();\n    text.clone()\n}\n"
    let shared = "\npub struct GatePlant {\n    pub text: std::sync::Arc<String>,\n}\n"
    let spec = $decide.spec
    let bound = "  w.finished + w.neverStarted ≤ 1 ∧\n"
    let looser = "  w.finished + w.neverStarted ≤ 2 ∧\n"
    let loose = ($spec | str replace $bound $looser)
    let weakened = [
        (edit $SPEC $bound $looser)
        (edit "decide/proof/Proof.lean" "decide (w.finished + w.neverStarted ≤ 1) &&" "decide (w.finished + w.neverStarted ≤ 2) &&")
    ]
    let repinned = (edit $ANNEAL_LOCK $"spec ($spec | hash sha256)" $"spec ($loose | hash sha256)")
    let lib = "decide/src/lib.rs"
    let finished = "            Phase::Idle => is_nothing(report),\n            Phase::Sent | Phase::Open => is_finished(report),\n        },\n        Seen::SnapshotWaiting"
    let never = ($finished | str replace "is_finished" "is_never_started")
    let reports = ($decide.lib | parse --regex '(?s)(?<body>#\[must_use\]\npub fn reports\(.*?\n\}\n)' | get body.0)
    let capture = ($decide.lock | parse --regex '(?m)^capture (?<sum>\w+)$' | get sum.0)
    let since = (pin-of $decide.lock "since")
    let elsewhere = ($decide.request | str replace '"path": "Spec.lean"' '"path": "Loose.lean"')
    let request = { |text| $"request ($text | append $decide.manifest | str join | hash sha256)" }
    let wrong_type = "export const gatePlant: number = \"planted\";\n"
    let right_type = "export const gatePlant: string = \"https://example.com/#planted\";\n"
    let rust = "linux/src/main.rs"
    let entry = "fn main() -> glib::ExitCode {\n"
    let ts = "controller/src/main.ts"
    let helper = "\nexport def gate-plant []: nothing -> string {\n    \"# planted\"\n}\n"
    let preview = "#[expect(clippy::needless_pass_by_value, reason = \"UniFFI hands the bytes over owned\")]\n#[must_use]\npub fn terminal_preview(cols: u16, rows: u16, data: Vec<u8>) -> Option<TerminalFrame> {\n    terminal::preview(cols, rows, &data)"
    let texts = [
        (edit "core/src/lib.rs" "" "\npub const GATE_PLANT: &str = r#\"a \"quoted line\n// planted text\n/* planted text */\"#;\n")
        (edit $ts "" "export const gatePlant = `planted\n// text ${'//' + `/*`}\n`;\nexport const gateSlashes = /\\/\\//.test('it\\'s // text');\n")
        (edit "macos/Sources/Design/Clock.swift" "" "let gatePlant = \"\"\"\n    // planted text\n    \"\"\"\n")
        (edit "eukhe.nu" "" "\nexport def gate-plant []: nothing -> string {\n    \"planted\n# text\n\"\n}\n")
        (edit "planted.lean" "" "def gatePlant : String := \"-- planted /- text -/\"\n")
    ]
    [
        { name: misformatted-core, mode: fast, expect: [fmt], plant: [(edit "core/src/lib.rs" "" "pub const GATE_PLANT:   u8=1;\n")] }
        { name: misformatted-linux, mode: fast, expect: [fmt], plant: [(edit $rust "" "pub const GATE_PLANT:   u8=1;\n")] }
        { name: unwrap-in-core, mode: fast, expect: [clippy], plant: [(edit "core/src/lib.rs" "" $unwrap)] }
        { name: redundant-clone-in-core, mode: fast, expect: [clippy], says: 'index\.html#redundant_clone', plant: [(edit "core/src/lib.rs" "" $cloned)] }
        { name: arc-string-in-core, mode: fast, expect: [clippy], says: 'index\.html#rc_buffer', plant: [(edit "core/src/lib.rs" "" $shared)] }
        { name: comment-rust, mode: fast, expect: [comments], plant: [(edit $rust $entry $"($entry)    // planted\n")] }
        { name: comment-swift, mode: fast, expect: [comments], plant: [(edit "macos/Sources/Design/Clock.swift" "" "/* planted */\n")] }
        { name: comment-typescript, mode: fast, expect: [comments], plant: [(edit $ts "" "export const gatePlant = 1; // planted\n")] }
        { name: comment-nu, mode: fast, expect: [comments], plant: [(edit "eukhe.nu" "" "# planted\n")] }
        { name: comment-lean, mode: fast, expect: [comments], plant: [(edit "planted.lean" "" "def gatePlant : Nat := 1 -- planted\n")] }
        { name: type-error-typescript, mode: fast, expect: [controller-typecheck], plant: [(edit $ts "" $wrong_type)] }
        { name: pin-linux-lock-only, mode: fast, expect: [pin], plant: [(edit "linux/Cargo.lock" $"tag=($tag)#" $"tag=($tag)9#")] }
        { name: pin-root-lock-only, mode: fast, expect: [pin clippy], plant: [(edit "Cargo.lock" $"tag=($tag)#" $"tag=($tag)9#")] }
        { name: pin-manifest-only, mode: fast, expect: [pin clippy], plant: [(edit "Cargo.toml" $"tag = \"($tag)\"" $"tag = \"($tag)9\"")] }
        { name: pin-one-lock-other-commit, mode: fast, expect: [pin], plant: [(edit "linux/Cargo.lock" $"#($revision)" $"#($revision | str reverse)")] }
        { name: hashes-garbled, mode: fast, expect: [pin], plant: [(edit "eukhe.sha256" "" "planted\n")] }
        { name: hashes-left-at-old-tag, mode: fast, expect: [pin], plant: $bumped }
        { name: hash-digit-flipped, mode: fast, expect: [pin], says: 'changes eukhe\.sha256 and leaves the pin at', plant: $flipped }
        { name: skill-hash-changed, mode: fast, expect: [pin], says: 'changes skills\.sha256 and leaves the commit at', needs: [skills], plant: $skill_flipped }
        { name: wrong-hash-read, mode: push, expect: [pin ...$mac smokes], says: 'not the one committed in eukhe\.sha256', needs: [login], plant: $flipped }
        { name: wrong-hash-unread, law: ran, mode: push, expect: [pin ...$mac "smokes:skipped"], says: '--accept-skip smokes is refused', plant: $flipped }
        (flow-plant workflow-runs-fork-code "runs on pull_request_target, push" "on:\n  push:\n" "on:\n  pull_request_target:\n  push:\n")
        (flow-plant workflow-pull-request "runs on pull_request, push" "on:\n  push:\n" "on:\n  pull_request:\n  push:\n")
        (flow-plant workflow-grants-write "grants write to planted" "    runs-on: ubuntu-24.04\n" "    runs-on: ubuntu-24.04\n    permissions:\n      contents: write\n")
        (flow-plant workflow-unlisted-action "uses actions/cache@0057852bfaa89a56745cba8c7296529d2fc39830" $CHECKOUT "actions/cache@0057852bfaa89a56745cba8c7296529d2fc39830")
        (flow-plant workflow-decoy-check "has a job reported as linux-x64" "  planted:\n" "  linux-x64:\n")
        (flow-plant workflow-decoy-name 'has a job reported as \$\{\{ format' "    runs-on: ubuntu-24.04\n" "    name: ${{ format('linux-{0}', 'x64') }}\n    runs-on: ubuntu-24.04\n")
        { name: release-on-push, mode: fast, expect: [workflows], says: 'release\.yml runs on workflow_dispatch, push', plant: [(edit ".github/workflows/release.yml" "on:\n  workflow_dispatch: {}\n" "on:\n  workflow_dispatch: {}\n  push:\n")] }
        { name: release-off-main, mode: fast, expect: [workflows], says: 'release\.yml has no job admit guarded by', plant: [(edit ".github/workflows/release.yml" $"    if: ($RELEASE_GUARD)\n" "")] }
        { name: release-builds-unadmitted, mode: fast, expect: [workflows], says: 'release\.yml runs linux-x64 without needing admit', plant: [(edit ".github/workflows/release.yml" "    if: needs.admit.outputs.go == 'true' && contains(fromJSON(needs.admit.outputs.systems), 'linux-x64')\n" "")] }
        { name: release-in-gate, mode: fast, expect: [workflows], says: 'gate\.yml is not the workflow', plant: [(edit $flow "" "  release:\n    needs: [linux-x64]\n    uses: ./.github/workflows/release.yml\n")] }
        (flow-plant workflow-default-token "has no top-level" "permissions: {}\n" "")
        (flow-plant workflow-action-by-tag "uses actions/checkout@v4" $CHECKOUT "actions/checkout@v4")
        (flow-plant workflow-accepts-skip "accepts a skip" "full --runner" "full --accept-skip smokes")
        { name: gate-runs-fork-code, mode: fast, expect: [workflows], says: 'gate\.yml is not the workflow', plant: [(edit $flow "    if: github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository\n" "")] }
        { name: workflow-skips-the-gate, mode: fast, expect: [workflows], says: 'gate\.yml is not the workflow', plant: [(edit $flow $"run: ($GATE_RUN)" "run: \"true\"")] }
        { name: hashes-dropped, mode: fast, expect: [pin], says: 'eukhe\.sha256 is gone', plant: [(gone "eukhe.sha256") (edit "eukhe.nu" "export def pins [" "def pins [")] }
        { name: guide-cites-gone, mode: fast, expect: [guide], says: '`core/examples/gone_smoke\.rs` does not exist', plant: [(edit $GUIDE "" "\nRun `core/examples/gone_smoke.rs`.\n")] }
        { name: guide-too-wide, mode: fast, expect: [guide], says: 'is wider than 100 columns', plant: [(edit $GUIDE "" "\n| Smoke | Proves |\n| --- | --- |\n| `core/examples/smoke.rs` | A real tool call, its file, summary and reply (CNV1); reopened equals live (CNV2) |\n")] }
        { name: spec-cites-renamed, mode: fast, expect: [cites], says: '`linux/src/smoke\.rs` has no `verify_turn`', plant: [(edit "linux/src/smoke.rs" "verify_turn" "verify_done")] }
        { name: spec-row-uncited, mode: fast, expect: [cites], says: 'ORD3: cites no check', plant: [(edit "spec/README.md" "\n| ORD2 |" "\n| ORD3 | The sidebar shows quickly. | L1 | By hand. |\n| ORD2 |")] }
        { name: guide-cites-renamed, mode: fast, expect: [guide cites], says: '`linux/src/app\.rs` has no `apply_one`', plant: [(edit "linux/src/app.rs" "apply_one" "apply_each")] }
        { name: plant-left-behind, mode: fast, expect: [cites], says: 'selftest plant sound-change-everywhere: linux/src/main\.rs no longer holds', plant: [(edit $rust $entry "fn main() -> gtk::glib::ExitCode {\n")] }
        { name: comment-shaped-text, mode: fast, expect: [], plant: $texts }
        { name: never-started-unreported, mode: fast, expect: [anneal], says: 'proposition allW holdsB reach = true is false', needs: [anneal], plant: [
            (edit $lib "            Phase::Idle => is_nothing(report),\n            Phase::Sent => is_never_started(report),\n" "            Phase::Idle | Phase::Sent => is_nothing(report),\n")
            (edit $lib "\nfn is_never_started(report: Report) -> bool {\n    matches!(report, Report::NeverStarted)\n}\n" "")
            (edit "decide/proof/Proof.lean" "  | .sent, .snapshotNeverStarted => .neverStarted\n" "")
            (edit "decide/proof/Proof.lean" "⟨false, false, true, 0, true, true, true, false, .idle, true, 0, false, 1, false, false, 0, 0, 1⟩" "⟨false, false, true, 0, true, true, true, false, .idle, true, 0, false, 1, false, false, 0, 0, 0⟩")
            (edit "decide/proof/Proof.lean" "⟨false, false, true, 0, true, true, true, false, .idle, false, 0, false, 1, false, false, 0, 0, 1⟩" "⟨false, false, true, 0, true, true, true, false, .idle, false, 0, false, 1, false, false, 0, 0, 0⟩")
            (edit "decide/proof/Proof.lean" "  | 8, found =>\n    cases found\n    exact ⟨rfl, rfl, fun args valid _ =>\n      wfReportHelper 8 _ _ rfl (fun report => by cases report <;> exact True.intro) rfl args valid⟩\n  | _ + 9, found => cases found\n" "  | _ + 8, found => cases found\n")
        ] }
        { name: weakened-spec, mode: fast, expect: [pin], says: 'Spec\.lean hashes to', needs: [anneal], plant: $weakened }
        { name: weakened-spec-repinned, mode: fast, expect: [pin], says: 'without editing the RUN6 row', needs: [anneal], plant: ($weakened | append $repinned) }
        { name: spec-unpinned-then-weakened, mode: push, expect: [pin], says: '`spec` pin without editing the RUN6 row', needs: [anneal], plant: [(edit $ANNEAL_LOCK $"spec ($spec | hash sha256)\n" "")], then: ($weakened | append (edit $ANNEAL_LOCK "" $"spec ($loose | hash sha256)\n")) }
        { name: exemption-moved, mode: push, expect: [pin], says: 'moves the `since` line of decide/anneal\.lock without editing the RUN6 row', needs: [anneal], plant: ($weakened | append $repinned), then: [(edit $ANNEAL_LOCK $"since ($since)" "since HEAD")] }
        { name: spec-elsewhere, mode: fast, expect: [pin], says: 'must name decide/proof/Spec\.lean as its one specification', needs: [anneal], plant: ($weakened | each { |change| $change | update path ($change.path | str replace "Spec.lean" "Loose.lean") } | prepend (edit "decide/proof/Loose.lean" "" $spec) | append [
            (edit $ANNEAL_REQUEST $decide.request $elsewhere)
            (edit $ANNEAL_LOCK (do $request $decide.request) (do $request $elsewhere))
            (edit "spec/README.md" "| RUN6 | Whatever order" "| RUN6 | In whatever order")
        ]) }
        { name: anneal-only-proven, mode: fast, expect: [pin], says: 'core links code Anneal never proved', needs: [anneal], plant: [
            (edit $lib "#[must_use]\npub fn reports(" "#[cfg(anneal)]\n#[must_use]\npub fn reports(")
            (edit $lib "" $"\n#[cfg\(not\(anneal))]\n($reports | str replace $finished $never)")
        ] }
        { name: anneal-proves-a-copy, mode: fast, expect: [pin], says: 'anneal\.json \+ decide/Cargo\.toml hashes to', needs: [anneal], plant: [(edit "decide/src/frozen.rs" "" $decide.lib) (edit $lib $finished $never) (edit $ANNEAL_REQUEST '"src/lib.rs"' '"src/frozen.rs"')] }
        { name: anneal-capture-stale, mode: fast, expect: [anneal], says: 'capture: found', needs: [anneal], plant: [(edit $ANNEAL_LOCK $"capture ($capture)" $"capture ($capture | str reverse)")] }
        { name: staged-broken-worktree-fixed, law: exact, mode: fast, expect: [controller-typecheck], plant: [(edit $ts "" $wrong_type)], after: [(edit $ts $wrong_type $right_type)] }
        { name: staged-clean-worktree-broken, law: exact, mode: fast, expect: [], plant: [(edit $ts "" $right_type)], after: [(edit $ts $right_type $wrong_type)] }
        { name: pushed-broken-head-fixed, law: exact, mode: push, expect: [controller-typecheck], plant: [(edit $ts "" $wrong_type)], after: [(edit $ts $wrong_type $right_type)] }
        { name: pushed-clean-head-broken, law: exact, mode: push, expect: [], plant: [(edit $ts "" $right_type)], after: [(edit $ts $right_type $wrong_type)] }
        { name: built-from-another-tree, law: exact, mode: push, expect: [clippy], plant: [(edit "core/src/lib.rs" "" $unwrap)], elsewhere: [(edit "core/src/lib.rs" "" "\npub const GATE_PLANT: u8 = 1;\n")] }
        { name: controller-wrong-status, mode: push, expect: [controller-test], plant: [(edit $ts "httpError(400, \"SELF_PEER\"" "httpError(409, \"SELF_PEER\"")] }
        { name: gtk-missing-method, mode: push, expect: [linux-clippy linux-build], needs: [linux], plant: [(edit $rust "" "\npub fn gate_plant(window: &gtk::Window) {\n    window.gate_plant_missing();\n}\n")] }
        { name: linux-fails-only-when-built, mode: push, expect: [linux-build], needs: [linux], plant: [(edit $rust $entry $"($entry)    gate_plant::<u8>\(\);\n") (edit $rust "" "\nfn gate_plant<T>() {\n    const { assert!(std::mem::size_of::<T>() == 0) }\n}\n")] }
        { name: icons-not-bundled, mode: push, expect: [linux-build], says: 'is not drawn from the bundled Lucide icons', needs: [linux], plant: [(edit "linux/build.rs" "/dev/localstudio/LocalStudio/icons/scalable/actions" "/dev/localstudio/Elsewhere/icons/scalable/actions")] }
        { name: core-breaks-gtk, mode: push, expect: [linux-clippy linux-build], needs: [linux], plant: [(edit "core/src/workspace/api.rs" $preview "#[must_use]\npub fn terminal_preview(cols: u16, rows: u16, data: &[u8]) -> Option<TerminalFrame> {\n    terminal::preview(cols, rows, data)")] }
        { name: sidebar-order-flipped, mode: push, expect: [smokes], says: 'timed out waiting for: (both pinned in pin order|pinned reordered)|\norder_smoke\n', needs: [login], plant: [(edit "core/src/threads.rs" ".then_with(|| right_key.cmp(left_key))" ".then_with(|| left_key.cmp(right_key))")] }
        { name: deleted-while-indexing, mode: push, expect: [smokes], says: '\nsearch_smoke\n(?s:.*)a thread deleted while the index was being built is still found', needs: [login], plant: [(edit "core/src/studio.rs" "self.reindex_all = true;\n                self.index_rows(None, Some(batch));" "self.search.lock().land(batch);\n                self.reindex_all = true;")] }
        { name: stale-search-answer, mode: push, expect: [smokes], says: '\nsearch_smoke\n(?s:.*)answers delivered for superseded queries', needs: [login], plant: [(edit "core/src/mailbox.rs" "viewer.asked == asked" "viewer.asked >= asked")] }
        { name: wrong-screenshot-loaded, mode: push, expect: [smokes], says: '\ncomputer_smoke\n(?s:.*)is not the screenshot that call.s thumbnail was made from', needs: [login linux computer], plant: [(edit "core/src/studio.rs" "AgentMessage::ToolResult(result) if result.tool_call_id == call =>" "AgentMessage::ToolResult(result) if result.tool_call_id != call =>")] }
        { name: version-out-of-sync, mode: fast, expect: [version], says: 'controller/package\.json holds version', plant: [(edit "controller/package.json" $"\"version\": \"($version)\"" $"\"version\": \"($version)9\"")] }
        { name: type-error-swift, mode: push, expect: [macos], needs: [macos], plant: [(edit "macos/Sources/Design/Clock.swift" "" "let gatePlant: Int = \"planted\"\n")] }
        { name: unpinned-eukhe-bin, mode: push, expect: [smokes], env: { EUKHE_BIN: (unpinned) }, plant: [(edit $ts "" $right_type)] }
        { name: weakened-check, law: ran, mode: push, expect: [selftest], plant: [(edit "gate.nu" "def check-fmt [ctx: record]: nothing -> record {\n" "def check-fmt [ctx: record]: nothing -> record {\n    return { status: pass, note: \"\" }\n")] }
        { name: disabled-hook, law: ran, mode: push, expect: [selftest], plant: [(edit ".githooks/pre-commit" "exec nu" "exit 0\nexec nu")] }
        { name: skip-not-accepted, law: ran, mode: push, expect: ["smokes:skipped"], refuse: [smokes], plant: [(edit "eukhe.nu" "" $helper)] }
        { name: skip-accepted, law: ran, mode: push, expect: [], plant: [(edit "eukhe.nu" "" $helper)] }
        { name: sound-change-everywhere, mode: push, expect: [], plant: [
            (edit "core/src/lib.rs" "" "\npub const GATE_PLANT: &str = \"https://example.com/#planted\";\n")
            (edit $rust $entry $"($entry)    let _ = local_studio_core::GATE_PLANT;\n")
            (edit $ts "" $right_type)
            (edit "eukhe.nu" "" $helper)
            (edit ".github/workflows/planted.yml" "" (second-flow))
            (edit $GUIDE "" "\nSee `core/src/lib.rs:GATE_PLANT`.\n")
        ] }
    ]
}

export def anchors [tree: path]: nothing -> list<string> {
    let read = { |file|
        let path = ($tree | path join $file)
        if ($path | path exists) { open --raw $path | decode utf-8 } else { "" }
    }
    plants $read | each { |plant|
        $plant.plant | where { |change|
            let text = (do $read $change.path)
            $change.path =~ '\.(rs|ts|yml|md)$' and ($change.find | is-not-empty) and ($change.put | is-not-empty) and not ($text | str contains $change.find) and not ($text | str contains $change.put)
        } | each { |change| $"  selftest plant ($plant.name): ($change.path) no longer holds `($change.find | str trim | lines | first)`" }
    } | flatten
}

def apply [root: path, edits: list<record>] {
    for change in $edits {
        let file = ($root | path join $change.path)
        if $change.gone {
            rm $file
            continue
        }
        let old = if ($file | path exists) { open --raw $file | decode utf-8 } else { "" }
        let new = if ($change.find | is-empty) {
            $"($old)($change.put)"
        } else if ($old | str contains $change.find) {
            $old | str replace --all $change.find $change.put
        } else {
            error make { msg: $"STALE selftest plant: ($change.path) no longer holds ($change.find)" }
        }
        $new | save -f $file
    }
}

def try-plant [hooks: path, clone: path, base: string, plant: record, accept: list<string>]: nothing -> record {
    cd $clone
    let commit = ["-c" "user.name=gate" "-c" "user.email=gate@localhost" "commit" "-q" "--no-verify" "-m"]
    ^git reset -q --hard $base
    ^git clean -f -d -q
    apply $clone $plant.plant
    ^git add -A
    let after = ($plant.after? | default [])
    if $plant.mode == "fast" {
        apply $clone $after
        return (^($hooks | path join "pre-commit") | complete)
    }
    ^git ...$commit "plant"
    if ($plant.then? | is-not-empty) {
        apply $clone $plant.then
        ^git add -A
        ^git ...$commit "then"
    }
    let pushed = (^git rev-parse HEAD | str trim)
    if ($after | is-not-empty) {
        apply $clone $after
        ^git add -A
        ^git ...$commit "after"
    }
    let push = { ||
        with-env { LOCAL_STUDIO_GATE_ACCEPT_SKIP: ($accept | where $it not-in ($plant.refuse? | default []) | str join ",") } {
            $"refs/heads/plant ($pushed) refs/heads/plant ($base)\n" | ^($hooks | path join "pre-push") selftest selftest | complete
        }
    }
    if ($plant.elsewhere? | is-empty) {
        return (do $push)
    }
    do $push
    ^git reset -q --hard $base
    apply $clone $plant.elsewhere
    ^git add -A
    let other = ($hooks | path join "pre-commit")
    ^$other | complete
    let dir = (home | path join "overlap")
    rm -r -f $dir
    mkdir $dir
    [
        "#!/bin/sh"
        $"if [ \"$1\" = clippy ] && mkdir '($dir)/once' 2>/dev/null; then"
        $"    \(cd '($clone)' && CARGO_TARGET_DIR='(target)' PATH='($env.PATH | str join (char esep))' '($other)' > '($dir)/out' 2>&1; : > '($dir)/done') > /dev/null 2>&1 < /dev/null &"
        $"    until [ -e '($dir)/done' ] || grep -q '^WAITING' '($dir)/out' 2>/dev/null; do sleep 1; done"
        "fi"
        $"exec '(which cargo | get path.0)' \"$@\""
        ""
    ] | str join "\n" | save -f ($dir | path join "cargo")
    ^chmod +x ($dir | path join "cargo")
    let ran = (with-env { PATH: ($env.PATH | prepend $dir) } { do $push })
    while ($dir | path join "once" | path exists) and not ($dir | path join "done" | path exists) {
        sleep 1sec
    }
    rm -r -f $dir
    $ran
}

def "main selftest" [...only: string, --at: string = "HEAD"] {
    let repo = (repository)
    scrub
    let base = (git $repo ["rev-parse" $"($at)^{commit}"])
    let agent = ($env.LOCAL_STUDIO_SMOKE_AGENT? | default "")
    hide-env --ignore-errors LOCAL_STUDIO_SMOKE_AGENT
    mkdir (home)
    "#!/bin/sh\necho eukhe 0.0.0\n" | save -f (unpinned)
    ^chmod +x (unpinned)
    let desktop = (held $repo $base $"core/examples/($COMPUTER).rs" | is-not-empty)
    let skills = (held $repo $base $SKILL_PINS)
    let all = (plants { |file| held $repo $base $file })
    let unknown = ($only | where $it not-in $all.name)
    if ($unknown | is-not-empty) {
        error make { msg: $"no selftest plant named ($unknown | str join ', '); there are: ($all.name | str join ', ')" }
    }
    let unplanted = (catalog | get name | where $it not-in ($all.expect | flatten))
    if ($unplanted | is-not-empty) {
        error make { msg: $"no selftest plant must be rejected by: ($unplanted | str join ', ')" }
    }
    let rooms = (home | path join "st")
    let stop = ($rooms | path join "stop")
    rm -r -f $rooms
    mkdir $rooms
    let source = (git $repo ["rev-parse" "--path-format=absolute" "--git-common-dir"])
    let target = (target)
    let hooks = ($env.CURRENT_FILE | path dirname | path join ".githooks")
    let prove = { |row|
        if ($stop | path exists) {
            return null
        }
        let plant = $row.item
        let room = ($rooms | path join ($row.index | into string))
        let clone = ($room | path join "clone")
        let law = ($plant.law? | default sound)
        let needs = ($plant.needs? | default [])
        let missing = ($needs | each { |need|
            match $need {
                "login" => (if ($agent | is-empty) { "runs only with LOCAL_STUDIO_SMOKE_AGENT set" })
                "skills" => (if ($skills | is-empty) { "runs only on a tree that commits skills.sha256" })
                "computer" => (if not $desktop { $"runs only on a tree that has ($COMPUTER)" })
                "anneal" => (if (which cargo-anneal | is-empty) or $nu.os-info.name != "linux" { "runs only on x86-64 Linux with cargo-anneal installed" })
                $os => (if $os != $nu.os-info.name { $"runs only on ($os)" })
            }
        } | compact | str join " and ")
        if ($missing | is-not-empty) {
            print $"NOT RUN ($plant.name): ($plant.expect | str join ' ') ($missing), so this run does not prove it"
            return { law: $law, verdict: "not run", expect: $plant.expect }
        }
        let extra = if "login" in $needs { { LOCAL_STUDIO_SMOKE_AGENT: $agent } } else { $plant.env? | default {} }
        let start = (date now)
        mkdir $room
        ^git clone -q --shared --no-checkout $source $clone
        let ran = (try { with-env ($extra | merge { LOCAL_STUDIO_GATE_DIR: $room, CARGO_TARGET_DIR: $target }) { try-plant $hooks $clone $base $plant $SKIPPABLE } } catch { |failure| { stdout: "", stderr: $failure.msg, exit_code: null } })
        rm -r -f $room
        let took = (((date now) - $start) / 1sec | math round)
        let lines = ($ran.stdout | lines | where $it starts-with "GATE ")
        let rejectors = ($lines | parse --regex ': REJECTED (?<names>.*)$' | get names | each { |names| $names | split row " " } | flatten)
        let sound = ($ran.exit_code == 0 and ($lines | is-not-empty) and ($lines | all { |line| $line ends-with ": OK" }))
        let wanted = ($plant.expect | str join " ")
        let verdict = if $ran.exit_code == null {
            "ERROR"
        } else if ($plant.expect | is-empty) {
            if $sound { "accepted" } else { "BLOCKED" }
        } else if $ran.exit_code != 0 and ($rejectors | sort) == ($plant.expect | sort) {
            if $ran.stdout =~ ($plant.says? | default "") { "rejected" } else { "MISJUDGED" }
        } else {
            "SURVIVED"
        }
        match $verdict {
            "accepted" => { print $"ACCEPTED ($plant.name) \(($law), ($plant.mode), ($took) s)" }
            "rejected" => { print $"REJECTED ($plant.name) by ($wanted) \(($law), ($plant.mode), ($took) s)" }
            "ERROR" => { print $"ERROR ($plant.name): the plant could not be tried \(($law), ($plant.mode), ($took) s)\n($ran.stderr)" }
            "BLOCKED" => { print $"BLOCKED ($plant.name): a sound change was rejected \(($law), ($plant.mode), ($took) s)\n($ran.stdout)($ran.stderr)" }
            "MISJUDGED" => { print $"MISJUDGED ($plant.name): ($wanted) rejected it, but not for the planted break: the output never says ($plant.says) \(($law), ($plant.mode), ($took) s)\n($ran.stdout)($ran.stderr)" }
            _ => { print $"SURVIVED ($plant.name): must be rejected by exactly: ($wanted); was rejected by: ($rejectors | append (if ($rejectors | is-empty) { 'nothing' }) | str join ' ') \(($law), ($plant.mode), ($took) s)\n($ran.stdout)($ran.stderr)" }
        }
        if $verdict in $WRONG {
            touch $stop
        }
        { law: $law, verdict: $verdict, expect: $plant.expect }
    }
    let phase = { |row|
        let needs = ($row.item.needs? | default [])
        if "login" in $needs { 2 } else if $row.item.mode != fast or "anneal" in $needs { 1 } else { 0 }
    }
    let chosen = ($all | where { |plant| ($only | is-empty) or $plant.name in $only } | enumerate)
    let results = (0..2 | each { |now|
        $chosen | where { |row| (do $phase $row) == $now } | par-each --threads ([(sys cpu | length) 2 1] | get $now) $prove
    } | flatten)
    rm -r -f $rooms
    if ($results | any { |row| $row.verdict in $WRONG }) {
        print $"SELFTEST: stopped at the first plant the gate got wrong, after ($results | where verdict not-in $WRONG | length) it got right"
        exit 1
    }
    let count = { |rows, verdict| $rows | where verdict == $verdict | length }
    for law in ($LAWS | columns) {
        let rows = ($results | where law == $law)
        print $"LAW ($law) \(($LAWS | get $law)): (do $count $rows 'rejected') rejected, (do $count $rows 'accepted') accepted, (do $count $rows 'not run') not run"
    }
    let unproven = ($results | where verdict == "not run" | get expect | flatten | each { |name| $name | split row ":" | first } | uniq)
    if ($unproven | is-not-empty) {
        print $"UNPROVEN in this run: ($unproven | str join ' '): a plant that only they reject did not run"
    }
    print $"SELFTEST: (do $count $results 'rejected') rejected, (do $count $results 'accepted') accepted, 0 survived, 0 blocked, (do $count $results 'not run') not run"
}

def main [] {
    print "nu gate.nu install | fast | push [--accept-skip a,b] | land | smoke <name> [argument ...] | full [--accept-skip a,b] [--runner] | selftest [plant ...] | settings [--check] | runner install [--name n] [--agent dir] | runner check"
    for law in ($LAWS | columns) {
        print $"law ($law): ($LAWS | get $law)"
    }
    for entry in (catalog) {
        print $"check ($entry.name): law ($entry.law), in ($entry.modes | str join ' ')"
    }
}
