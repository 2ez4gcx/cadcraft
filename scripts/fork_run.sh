#!/usr/bin/env bash
# The steps of fork-run.yml: `check` the inputs, `prepare` the tree, `run` it.
# Every input comes through the environment and is checked before use; none is ever pasted into a command line.
set -euo pipefail

die() { echo "::error::$*"; exit 1; }
out() { echo "$1" >> "${GITHUB_OUTPUT:-/dev/null}"; }
note() { echo "$1" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"; }

check_inputs() {
    local sha='^[0-9a-f]{40}$' word
    local crates='^[a-z0-9][a-z0-9_-]*( [a-z0-9][a-z0-9_-]*)*$'
    local tests='^([A-Za-z0-9_][A-Za-z0-9_:]*( [A-Za-z0-9_][A-Za-z0-9_:]*)*)?$'
    local file='^[A-Za-z0-9_.][A-Za-z0-9_./-]*$'
    [[ "$MODE" =~ ^(tests|red|mutants)$ ]] || die "mode must be tests, red or mutants"
    [[ "$HEAD_SHA" =~ $sha ]] || die "head must be a full commit SHA"
    if [ "$MODE" = tests ]; then
        [ -z "$BASE_SHA" ] || [[ "$BASE_SHA" =~ $sha ]] || die "base must be empty or a full commit SHA"
    else
        [[ "$BASE_SHA" =~ $sha ]] || die "$MODE needs base, a full commit SHA"
    fi
    [[ "$PACKAGES" =~ $crates ]] || die "packages: crate names separated by one space"
    [[ "$FILTERS" =~ $tests ]] || die "filters: test names separated by one space"
    [[ "$SHARDS" =~ ^[1-8]$ ]] || die "shards must be 1 to 8"
    [ -z "$KEEP" ] || [ "$MODE" = red ] || die "keep is for red only"
    [ -n "$FILTERS" ] || [ "$MODE" != red ] || die "red needs filters: the names of the tests that must fail on the old code"
    set -f
    for word in $KEEP; do
        [[ "$word" =~ $file && "$word" != *..* ]] || die "keep: '$word' is not a path in the repository"
    done
}

is_test_path() {
    case "/$1" in
        */tests/* | */tests.rs | *_tests.rs) return 0 ;;
    esac
    return 1
}

kept() {
    local word
    for word in $KEEP; do
        if [ "$word" = "$1" ]; then return 0; fi
    done
    return 1
}

prepare() {
    local fonts merge_base path
    [ "$(git rev-parse HEAD)" = "$HEAD_SHA" ] || die "the checkout is not at head"
    fonts=$(sed -n 's/^ *craft-fonts-ref: *\([0-9a-f]\{40\}\)[[:space:]]*$/\1/p' .github/workflows/ci.yml | head -n 1)
    [ -n "$fonts" ] || die "no craft-fonts-ref in head's ci.yml"
    out "fonts=$fonts"
    if [ "$MODE" = tests ]; then return 0; fi
    git cat-file -e "$BASE_SHA^{commit}" 2>/dev/null || git fetch -q origin "$BASE_SHA" || die "base is not in this repository"
    merge_base=$(git merge-base "$BASE_SHA" "$HEAD_SHA") || die "base and head have no common commit"
    [ "$merge_base" != "$HEAD_SHA" ] || die "head has nothing that base does not have"
    echo "$merge_base" > "$(git rev-parse --git-dir)/fork-run-base"
    if [ "$MODE" != red ]; then return 0; fi
    for path in $KEEP; do
        if git diff --quiet --no-renames "$merge_base" "$HEAD_SHA" -- "$path"; then die "keep: $path is not changed by head"; fi
    done
}

# Is this file in a crate that the old code does not have?
in_new_crate() {
    local dir="$1"
    while [[ "$dir" == */* ]]; do
        dir="${dir%/*}"
        if git cat-file -e "$HEAD_SHA:$dir/Cargo.toml" 2>/dev/null; then
            if git cat-file -e "$base:$dir/Cargo.toml" 2>/dev/null; then return 1; fi
            return 0
        fi
    done
    return 1
}

# How many test functions a file has in a commit; 0 when it is not there.
count_tests() {
    { git show "$1:$2" 2>/dev/null || true; } | awk '/#\[([a-z_]+::)*test[](]/ { n++ } END { print n + 0 }'
}

# The old code with the new tests: every changed file goes back to the merge base, except tests and `keep`.
to_old_code() {
    local path kept_count=0
    while IFS= read -r -d '' path; do
        if { is_test_path "$path" || kept "$path"; } && ! in_new_crate "$path"; then
            echo "kept from head: $path"
            kept_count=$((kept_count + 1))
            continue
        fi
        if kept "$path"; then note "warning: $path was named in keep, but its crate is new, so it is removed"; fi
        if [[ "$path" == *.rs ]] && [ "$(count_tests "$HEAD_SHA" "$path")" -gt 0 ]; then
            note "warning: $path has tests of its own; they went back with the file, so new or changed ones do not run on the old code"
        fi
        if git cat-file -e "$base:$path" 2>/dev/null; then
            echo "back to base:   $path"
            git checkout -q "$base" -- "$path"
        else
            echo "removed:        $path"
            git rm -q -f -- "$path"
        fi
    done < <(git diff --name-only --no-renames -z "$base" "$HEAD_SHA")
    [ "$kept_count" -gt 0 ] || die "no changed test file to try on the old code"
    echo "tree of the old code with the new tests: $(git write-tree)"
}

# Runs cargo, its output to the screen, the log and `last` (this command alone); its exit status goes to `status`.
logged_cargo() {
    status=0
    echo "===== cargo $*" | tee -a "$log"
    cargo "$@" 2>&1 | tee "$last" | tee -a "$log" || status=${PIPESTATUS[0]}
    echo "===== exit $status: cargo $*" | tee -a "$log"
}

# How many tests passed in the last command.
passed_tests() {
    sed -n 's/^test result: [a-zA-Z]*\. \([0-9]*\) passed.*/\1/p' "$last" | awk '{ n += $1 } END { print n + 0 }'
}

# The names of the tests of the last command that ended with $1, ok or FAILED.
tests_that() {
    tr -d '\r' < "$last" | sed -n "s/^test \\(.*\\) \\.\\.\\. $1\$/\\1/p" | sort -u
}

# Every filter must have found a test that passed.
filters_found() {
    local word
    [ "$(passed_tests)" -gt 0 ] || die "no test ran: look at the filters"
    for word in "${filters[@]}"; do
        tests_that ok | grep -F -- "$word" > /dev/null || die "no test has '$word' in its name"
    done
}

run_tests() {
    local failed=0
    logged_cargo fmt --all -- --check
    [ "$status" -eq 0 ] || failed=1
    logged_cargo clippy "${packages[@]}" --all-targets --locked -- -D warnings
    [ "$status" -eq 0 ] || failed=1
    logged_cargo test "${packages[@]}" --no-fail-fast --locked -- "${filters[@]}"
    [ "$status" -eq 0 ] || failed=1
    note "$(passed_tests) tests passed at $HEAD_SHA"
    [ "$failed" -eq 0 ] || die "a step failed: see the 'exit' lines"
    filters_found
    note "all three steps passed"
}

# Red counts for a named test when it passes at head and fails on the old code; every filter needs such a test.
run_red() {
    local at_head="$dir/passed_at_head.txt" failed="$dir/failed_on_old_code.txt" passed="$dir/passed_on_old_code.txt" word bad=0
    logged_cargo test "${packages[@]}" --no-fail-fast --locked -- "${filters[@]}"
    [ "$status" -eq 0 ] || die "the tests fail at head already, so a failure on the old code would say nothing"
    filters_found
    tests_that ok > "$at_head"
    to_old_code | tee -a "$log"
    logged_cargo test "${packages[@]}" --no-fail-fast --locked -- "${filters[@]}"
    tests_that ok > "$passed"
    tests_that FAILED | { grep -F -x -f "$at_head" || true; } > "$failed"
    if [ "$status" -ne 0 ] && ! grep -q '^test result: ' "$last"; then
        die "the old code with the new tests did not get as far as a test result: it does not compile, or the test program crashed (see the log)"
    fi
    for word in "${filters[@]}"; do
        if grep -F -- "$word" "$failed" > /dev/null; then continue; fi
        bad=1
        if grep -F -- "$word" "$passed" > /dev/null; then
            note "'$word': passes on the old code too: it does not show the fault, or the test is in a file that went back (see the warnings)"
        else
            note "'$word': gave no result on the old code (its file went back, its module is not declared there, or the program crashed)"
        fi
    done
    if [ -s "$failed" ]; then
        note "pass at head, fail on the old code:"
        note "$(sed 's/^/- /' "$failed")"
    fi
    if [ -s "$passed" ]; then
        note "pass on the old code too:"
        note "$(sed 's/^/- /' "$passed")"
    fi
    [ "$bad" -eq 0 ] || die "not every named test shows the fault"
    note "red, as wanted, for every filter"
}

lines() { awk 'END { print NR }' "$1"; }

run_mutants() {
    local diff="$dir/change.diff" all="$dir/all.txt" mine="$dir/this_shard.txt" out="$dir/mutants.out" common args word file left
    git diff --no-renames "$base" "$HEAD_SHA" -- '*.rs' > "$diff"
    [ -s "$diff" ] || die "the change has no Rust code"
    common=(--no-config --no-shuffle --in-diff "$diff")
    args=("${common[@]}")
    for word in $PACKAGES; do args+=(--package "$word" --test-package "$word"); done
    cargo mutants --list "${args[@]}" > "$all" || die "cargo-mutants could not list the mutants"
    [ -s "$all" ] || die "cargo-mutants finds nothing to change in these crates"
    cargo mutants --list --workspace "${common[@]}" > "$dir/workspace.txt" || die "cargo-mutants could not list the mutants of the whole change"
    left=$({ grep -F -x -v -f "$all" "$dir/workspace.txt" || true; } | sed 's/:.*//' | sort | uniq -c)
    if [ -n "$left" ]; then
        note "warning: NOT tested, because their crates were not named (mutants per file):"
        note "$left"
    fi
    cargo mutants --list --shard "$SHARD/$SHARDS" "${args[@]}" > "$mine" || die "cargo-mutants could not list this shard"
    note "$(lines "$all") mutants in the named crates; shard $SHARD of 0 to $((SHARDS - 1)) has $(lines "$mine")"
    if [ ! -s "$mine" ]; then
        note "nothing to do in this shard"
        return 0
    fi
    # The unchanged tree first: a mutant only says something when the tests pass without it.
    logged_cargo test "${packages[@]}" --no-fail-fast --locked -- "${filters[@]}"
    [ "$status" -eq 0 ] || die "the tests fail without any mutant"
    filters_found
    logged_cargo mutants -v --in-place --baseline=skip --timeout 900 --output "$dir" \
        --shard "$SHARD/$SHARDS" "${args[@]}" -- --locked -- "${filters[@]}"
    for file in caught missed timeout unviable; do
        [ -f "$out/$file.txt" ] || die "cargo-mutants wrote no $file.txt (exit $status)"
        if [ "$file" != caught ] && [ -s "$out/$file.txt" ]; then
            note "$file:"
            note "$(sed 's/^/- /' "$out/$file.txt")"
        fi
    done
    note "caught $(lines "$out/caught.txt"), missed $(lines "$out/missed.txt"), timeout $(lines "$out/timeout.txt"), did not build $(lines "$out/unviable.txt")"
    case "$status" in
        0) ;;
        2 | 3) die "a mutant was missed or timed out" ;;
        *) die "cargo-mutants ended with $status" ;;
    esac
    [ -s "$out/caught.txt" ] || die "no mutant was caught, so this shard shows nothing"
}

run() {
    local word
    dir="$RUNNER_TEMP/fork-run"
    log="$dir/run.log"
    last="$dir/last.log"
    base=none
    packages=()
    mkdir -p "$dir"
    for word in $PACKAGES; do packages+=(-p "$word"); done
    read -r -a filters <<< "$FILTERS"
    if [ "$MODE" != tests ]; then base=$(cat "$(git rev-parse --git-dir)/fork-run-base"); fi
    {
        echo "fork run: mode $MODE, os ${RUNNER_OS:-?}, shard ${SHARD:-0} of $SHARDS"
        echo "head $HEAD_SHA base $base tree $(git write-tree)"
        echo "packages: $PACKAGES"
        echo "filters: ${FILTERS:-none}"
    } | tee "$log"
    case "$MODE" in
        tests) run_tests ;;
        red) run_red ;;
        mutants) run_mutants ;;
    esac
}

check_inputs
case "${1:-}" in
    check)
        if [ "$MODE" = mutants ]; then
            out "shards=[$(seq -s, 0 $((SHARDS - 1)))]"
        else
            out "shards=[0]"
        fi
        ;;
    prepare) prepare ;;
    run) run ;;
    *) die "usage: fork_run.sh check|prepare|run" ;;
esac
