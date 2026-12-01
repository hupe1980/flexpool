# flexpool — task runner (https://just.systems). `just` lists every recipe.

set shell := ["bash", "-uc"]

# 📋 List recipes
default:
    @just --list

# ✅ The gate: nothing is done until this is green
ci: fmt-check lint purity test guards deny doc site openapi-check desk desk-e2e
    @echo "✅ all checks passed"

# 🧰 First run: the desk's packages and the browser its tests drive
setup:
    cd desk && npm ci --no-audit --no-fund && npx playwright install chromium
    @echo "✓ ready — try: just doctor, just demo, just dev-ui"

# 🩺 Check the local toolchain and name each fix
doctor:
    #!/usr/bin/env bash
    ok=1
    for tool in cargo just docker zola cargo-deny node npm; do
      if command -v "$tool" >/dev/null 2>&1 || cargo "${tool#cargo-}" --version >/dev/null 2>&1; then echo "✓ $tool"; else echo "✗ $tool — see CONTRIBUTING.md"; ok=0; fi
    done
    if command -v node >/dev/null 2>&1; then
      major=$(node -p 'process.versions.node.split(".")[0]')
      if [ "$major" -ge 26 ]; then echo "✓ node $major (≥ 26)"; else echo "✗ node $major — the desk needs Node 26 or later"; ok=0; fi
    fi
    if [ -d desk/node_modules ] && (cd desk && node --input-type=module -e "import {chromium} from 'playwright'; import {existsSync} from 'node:fs'; process.exit(existsSync(chromium.executablePath()) ? 0 : 1)" 2>/dev/null); then
      echo "✓ desk packages and Chromium"
    else
      echo "✗ desk packages or Chromium — run: just setup"; ok=0
    fi
    [ "$ok" = 1 ]

# 📥 Install the `flexpool` command
install:
    cargo install --locked --path crates/flexpool

# 🚀 Run the demo stack (Docker only) and wait until healthy
demo:
    docker compose up -d --build --wait
    @echo "→ http://localhost:8380 — the desk (g a: Anlagen, n: next gate)"

# ⏹  Stop the demo stack
down:
    docker compose down

# ▶️  Run flexpoold locally
run *ARGS:
    cargo run -p flexpoold -- {{ARGS}}

# 🎨 Format
fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all --check

# 🔍 Lint with every warning an error
lint:
    cargo clippy --workspace --all-targets --locked -- -D warnings

# 🧪 Tests
test:
    cargo test --workspace --locked

# 🧼 Domain crates read no clock, do no I/O, spawn no task
purity:
    cargo xtask check-purity

# 🛡  Every repository guard
guards:
    cargo xtask check-all

# 📦 Licences, advisories, sources (workspace/SR-005)
deny:
    cargo deny --locked check

# 📚 API docs with warnings as errors
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked

# 🖥  Desk checks: generated types, types, lint, guards, tests, build, size budget, token drift
desk:
    cd desk && npm ci --no-audit --no-fund && npm run check

# 🖥  Build the desk into desk/dist (what flexpoold serves from `desk.dir`)
desk-build:
    cd desk && npm run build

# 🖥  Desk end-to-end: Playwright + axe (light and dark) against real flexpoold processes
desk-e2e: desk-build
    cargo build --locked -p flexpoold
    cd desk && npm run e2e

# 📸 Screenshots of the desk on the demo for the README and the site (needs cwebp)
screenshots: desk-build
    cargo build --locked -p flexpoold
    cd desk && npm run screenshots

# 🖥  The desk on recorded fixtures — no backend, no Rust
dev-ui:
    cd desk && npm ci --no-audit --no-fund && npm run dev:fixtures

# 🖥  The desk against a local daemon (`just run` in another terminal; DESK_DAEMON overrides the URL)
dev-desk:
    cd desk && npm run dev

# 🌐 Build the documentation site
site:
    zola --root site build

# 🌐 Serve the documentation site locally
site-serve:
    zola --root site serve

# 🧾 Rewrite openapi/flexpoold.json from the code
openapi:
    UPDATE_OPENAPI=1 cargo test -p flexpoold --test it --locked committed_openapi_matches_the_code

openapi-check:
    cargo test -p flexpoold --test it --locked committed_openapi_matches_the_code
