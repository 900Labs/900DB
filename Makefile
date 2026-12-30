# 900DB workspace bootstrap. All targets are reproducible locally; no network or
# cloud account is required at runtime. Build-time dependency fetch never uploads
# repository content.

.PHONY: install build test lint format typecheck docs docs-verify help-embed info verify boundary boundary-public test-boundary privacy-history privacy-pr privacy-app

install:
	cargo fetch --locked
	npm ci

build:
	npm run build
	cargo build --workspace

test:
	npm run test
	node --test scripts/tests/tauri.test.mjs
	cargo test --workspace

lint:
	npm run lint
	cargo clippy --workspace --all-targets -- -D warnings

format:
	npm run format
	cargo fmt --all

typecheck:
	npm run typecheck

# Offline documentation package (M0-14): ensure the pinned hashed toolchain
# (.venv-docs/, gitignored), strict-build into the gitignored site/, then
# verify zero external runtime requests. Build-time downloads only; the
# mkdocs build itself is offline.
docs:
	./scripts/setup-docs-toolchain.sh
	.venv-docs/bin/mkdocs build --strict
	python3 scripts/verify-offline-docs.py site/

# Standalone offline verification of an already-built site/ (fails closed
# when site/ is absent or any asset reference is remote/unresolvable).
docs-verify:
	python3 scripts/verify-offline-docs.py site/

# Embedded installed help (SPRINT-020 / M1-13): strict docs build + offline
# verification, then embed site/ into public/help/ (gitignored) so the dev
# server and vite build serve it at /help/ for the in-app help window.
# Deliberately NOT part of default build/verify: development builds without
# the embedded package must stay valid (the help command degrades honestly).
help-embed: docs
	./scripts/embed-help.sh

info:
	npm run tauri -- info

# Public verification: build, test, typecheck, then tracked-repo boundary gates.
# Does not require the gitignored internal wiki.
verify: build test typecheck boundary-public

# These gates require Git. A source tar cannot establish history or PR safety.
privacy-history:
	python3 -B scripts/check_git_privacy.py

privacy-pr:
	@test -n "$$BASE" && test -n "$$PR_TEXT" || { echo "Set BASE and PR_TEXT for the proposed pull request." >&2; exit 2; }
	@ref=$$(git symbolic-ref --quiet HEAD) && \
		python3 -B scripts/check_git_privacy.py --base="$$BASE" --ref-name="$$ref" --pr-text="$$PR_TEXT"

# Rescan the exact staged app independently of the build command.
privacy-app:
	@test -n "$$APP" || { echo "Set APP to the local 900DB.app bundle." >&2; exit 2; }
	@node scripts/tauri.mjs check-app

# Tracked-tree boundary gates. A clean public clone can run this.
boundary-public:
	./scripts/verify-no-internal-wiki.sh
	python3 ./scripts/check-markdown-links.py
	python3 ./scripts/scan-sensitive.py
	@if [ -e .git ]; then python3 -B scripts/check_git_privacy.py --index; fi
	./scripts/verify-package-allowlist.sh
	./scripts/check-public-truth-status.sh
	python3 ./scripts/check-documented-commands.py
	python3 ./scripts/check-sqlite-capabilities.py
	python3 -B ./scripts/check_release_version.py
	$(MAKE) test-boundary
	@echo "boundary-public: all gates green"

test-boundary:
	python3 -m unittest discover -s scripts/tests
	python3 -m unittest discover -s fixtures

# Full boundary including the optional local wiki preflight when present.
boundary: boundary-public
	@if [ -d wiki ]; then python3 wiki/lint.py; fi
	@if [ -x ./internal-wiki/scripts/preflight.sh ]; then \
		python3 ./scripts/check-markdown-links.py --include-internal && \
		./internal-wiki/scripts/preflight.sh; \
	else \
		echo "boundary: internal wiki preflight skipped (not present)"; \
	fi
