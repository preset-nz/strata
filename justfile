# Strata — Tauri + Vite + React + Rust local-first image catalog.
# Standard verbs: prep, install, run, check, build.

# Show all recipes.
default:
    @just --list

# Print versions of required host tools. Flags anything MISSING.
[group('setup')]
prep:
    @echo "node:   $(node --version 2>/dev/null || echo MISSING)"
    @echo "pnpm:   $(pnpm --version 2>/dev/null || echo MISSING)"
    @echo "rustc:  $(rustc --version 2>/dev/null || echo MISSING)"
    @echo "cargo:  $(cargo --version 2>/dev/null || echo MISSING)"
    @echo "preset-compliance: $(preset-compliance --version 2>/dev/null || echo 'MISSING (cargo binstall preset-compliance)')"
    @echo "tauri:  $(./node_modules/.bin/tauri --version 2>/dev/null || echo 'not installed (run: just install)')"

# Install frontend + Rust dependencies.
[group('setup')]
install:
    pnpm install
    ./node_modules/.bin/lefthook install
    cd src-tauri && cargo fetch

# Run the app in its Tauri window. There is no browser-only mode (family rule, 2026-10-08).
[group('dev')]
run:
    pnpm tauri dev

# All quality gates. Checks only, never writes; `just fmt` fixes.
[group('quality')]
check:
    just leaks
    ./node_modules/.bin/tsc -b --noEmit
    ./node_modules/.bin/biome check .
    ./node_modules/.bin/vite build --logLevel warn
    ./node_modules/.bin/vitest run
    cd src-tauri && cargo fmt --check
    cd src-tauri && cargo clippy --all-targets -- -D warnings
    cd src-tauri && cargo test
    just licences

# A capability is named only in its own file or folder; the leaks from before
# are listed in capability-leaks.toml, and that list only shrinks.
[group('quality')]
leaks *args:
    python3 scripts/capability-leaks.py {{args}}

# Describe and search by meaning against a real model server (oMLX, LM Studio). Needs STRATA_LIVE_API_KEY; see src-tauri/src/live_tests.rs. Not part of `check`.
[group('quality')]
check-live:
    cd src-tauri && cargo test live_tests -- --ignored --skip seed_a_library --test-threads=1 --nocapture

# Window tests (tests/window/*.toml) against a debug bundle, through the menu bar, with the
# app in the background. Needs `app-smoke` (worktrees/app-smoke, `just build` there) and a
# logged-in session, so it isn't part of `check`. Quit `just run` first. The app runs with
# HOME set to a scratch folder holding a small seeded library, so it never opens the real one
# (`open --env`, through a shim that app-smoke's `open` finds first on PATH).
[group('quality')]
smoke *args:
    #!/usr/bin/env bash
    set -euo pipefail
    home="${STRATA_SMOKE_HOME:-$HOME/rhizomatic-preset/scratchpad/strata-smoke-home}"
    rm -rf "$home"; mkdir -p "$home/shim"
    STRATA_SEED_HOME="$home" cargo test --manifest-path src-tauri/Cargo.toml seed_a_library -- --ignored
    printf '#!/bin/sh\nexec /usr/bin/open --env "HOME=%s" "$@"\n' "$home" > "$home/shim/open"
    chmod +x "$home/shim/open"
    CARGO_TARGET_DIR="{{justfile_directory()}}/src-tauri/target/smoke" pnpm tauri build --debug --bundles app
    PATH="$home/shim:$PATH" app-smoke run --app "src-tauri/target/smoke/debug/bundle/macos/Strata.app" {{args}} tests/window

# Writes the formatters' fixes (Biome, cargo fmt).
[group('quality')]
fmt:
    ./node_modules/.bin/biome check --write .
    cd src-tauri && cargo fmt

# Production bundle (Tauri installer artifacts).
[group('build')]
build:
    #!/usr/bin/env bash
    set -euo pipefail
    pnpm tauri build
    # Reseal the ad-hoc signature over the whole bundle. tauri-bundler's
    # fails `codesign --verify` ("code has no resources but signature
    # indicates they must be present"), which a downloaded copy shows as
    # "app is damaged" (Oblique Epic 14; seen in Strata 0.1.1).
    product=$(node -p "require('./src-tauri/tauri.conf.json').productName")
    app="src-tauri/target/release/bundle/macos/${product}.app"
    codesign --deep --force --sign - "$app"
    codesign --verify --deep --strict "$app"

# Third-party notices, zipped for a GitHub release. Shard's recipe.
[group('build')]
package: build
    #!/usr/bin/env bash
    set -euo pipefail
    product=$(node -p "require('./src-tauri/tauri.conf.json').productName")
    version=$(node -p "require('./package.json').version")
    outdir="dist-friends-build"
    rm -rf "$outdir"
    mkdir -p "$outdir"
    cp -R "src-tauri/target/release/bundle/macos/${product}.app" "$outdir/"
    sed "s/{{"{{"}}PRODUCT_NAME{{"}}"}}/${product}/g" packaging/friends-build-README.txt > "$outdir/README.txt"
    cp LICENSE "$outdir/"
    # Every shipped package's licence text, from the licence lock.
    preset-compliance notices --title "${product}: third-party notices" --out "$outdir/THIRD-PARTY-NOTICES.txt"
    # ditto, not zip, for the .app: plain zip drops the metadata the
    # signature depends on, which is another way to get "app is damaged".
    (cd "$outdir" && \
        ditto -c -k --keepParent "${product}.app" "${product}-v${version}.zip" && \
        zip -q "${product}-v${version}.zip" README.txt LICENSE THIRD-PARTY-NOTICES.txt)
    # A SHA-256 beside the zip, so a download can be checked against the
    # sum published on the app page. Family requirement, 2026-11-03.
    (cd "$outdir" && shasum -a 256 "${product}-v${version}.zip" > SHA256SUMS)
    echo "Packaged: $outdir/${product}-v${version}.zip (sum in $outdir/SHA256SUMS)"

# Wraps a setup.exe built on the Windows PC into the Windows release zip. Builds nothing.
[group('build')]
package-windows setup_exe:
    #!/usr/bin/env bash
    set -euo pipefail
    product=$(node -p "require('./src-tauri/tauri.conf.json').productName")
    version=$(node -p "require('./package.json').version")
    # GitHub turns spaces in an asset's name into dots, which breaks SHA256SUMS
    # and Proforma's pattern: names use Map-and-Territory, not Map & Territory.
    name=$(echo "$product" | sed 's/ & /-and-/g; s/ /-/g')
    src="{{setup_exe}}"
    [ -f "$src" ] || { echo "No such file: $src" >&2; exit 1; }
    case "$(basename "$src")" in
        *"_${version}_"*) ;;
        *) echo "$(basename "$src") doesn't contain version ${version}: build the installer on the PC from the release tag." >&2; exit 1 ;;
    esac
    outdir="dist-windows"
    zip="${name}-v${version}-windows-x64.zip"
    rm -rf "$outdir"
    mkdir -p "$outdir"
    cp "$src" "$outdir/${name}-v${version}-windows-x64-setup.exe"
    sed "s/{{"{{"}}PRODUCT_NAME{{"}}"}}/${product}/g" packaging/windows-README.txt > "$outdir/README.txt"
    cp LICENSE "$outdir/"
    # Every shipped package's licence text, from the licence lock.
    preset-compliance notices --title "${product}: third-party notices" --out "$outdir/THIRD-PARTY-NOTICES.txt"
    (cd "$outdir" && zip -q "$zip" "${name}-v${version}-windows-x64-setup.exe" README.txt LICENSE THIRD-PARTY-NOTICES.txt)
    # A SHA-256 beside the zip, so a download can be checked against the
    # sum published on the app page. Family requirement, 2026-11-03.
    (cd "$outdir" && shasum -a 256 "$zip" > SHA256SUMS)
    echo "Packaged: $outdir/$zip (sum in $outdir/SHA256SUMS)"

# Licence check against the committed lock. Reads files only, no network.
# Re-resolve with `preset-compliance licences scan` after changing dependencies.
[group('quality')]
licences:
    preset-compliance licences check

# Take every dependency update the version ranges allow into the lockfiles,
# and rescan the licence lock. `release` runs it first.
[group('build')]
update:
    pnpm update --no-save
    cargo update --manifest-path src-tauri/Cargo.toml
    preset-compliance licences scan

# Version, changelog, commit and tag from the conventional commits since the last
# tag (knope.toml). Pushing stays by hand.
# Runs `update` first, and stops if that moved anything.
[group('build')]
release:
    #!/usr/bin/env bash
    set -euo pipefail
    just update
    if [ -n "$(git status --porcelain)" ]; then
        git status --short
        echo 'Release stopped: commit the dependency updates first (just check, then chore(deps)).' >&2
        exit 1
    fi
    knope release

# What `release` would do, without touching anything.
[group('build')]
release-preview:
    knope release --dry-run
