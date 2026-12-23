set shell := ["bash", "-euo", "pipefail", "-c"]

# Every Rust crate: a directory with a tracked lockfile.
crates := `git ls-files '*Cargo.lock' | xargs -n1 dirname | tr '\n' ' '`

# Lint and test everything
check: lint test

# Install the pre-commit hooks of .pre-commit-config.yaml (prek)
hooks:
    git config --unset core.hooksPath || true
    prek install

# Every linter, read-only
lint: lint-nix lint-lua lint-rust

# Rewrite every file with its language's formatter
format:
    git ls-files -z '*.nix' | xargs -0r nixfmt
    stylua nvim
    for crate in {{ crates }}; do (cd "$crate" && cargo fmt); done
    git ls-files -z '*.py' | xargs -0r ruff format
    git ls-files -z '*.sh' | xargs -0r shfmt -w -i 2 -ci
    git ls-files -z '*.qml' | xargs -0r qmlformat -i
    git ls-files -z '*.ts' | xargs -0r biome format --write --line-width 120

lint-nix:
    git ls-files -z '*.nix' | xargs -0 nixfmt --check

lint-lua:
    stylua --check nvim

lint-rust:
    for crate in {{ crates }}; do (cd "$crate" && cargo fmt --check && cargo clippy --quiet --all-targets -- -D warnings); done

# Local and incremental: each crate's own target/
test: test-omp test-nvim
    for crate in {{ crates }}; do (cd "$crate" && cargo nextest run); done

test-omp:
    cd ai/omp && { [ -d node_modules ] || npm ci; } && npm test

# nvim's markdown page: its logic, then the whole chain off-screen
test-nvim:
    nvim --headless -u NONE -l nvim/tests/run.lua
    TSPANE="$(nix build --no-link --print-out-paths .#tspane)/bin/tspane" nvim/tests/screen.sh

# The workflow's test step: every package's build with its tests, the checks, and ai/omp's npm tests
ci: test-omp
    nix flake check --keep-going --print-build-logs

# Remove every crate's target directory
clean:
    for crate in {{ crates }}; do (cd "$crate" && cargo clean); done

# Move tools of pkgs/cargo-tools (all when none named) to their latest release, or NAME to VERSION
bump *args:
    #!/usr/bin/env bash
    set -euo pipefail
    update() { nix-update --flake --build "$@"; }
    set -- {{ args }}
    if [ $# -eq 2 ]; then
        update --version "$2" "$1"
        exit
    fi
    [ $# -gt 0 ] || set -- $(cd pkgs/cargo-tools && ls *.nix | sed 's/\.nix$//')
    for tool; do update "$tool"; done
