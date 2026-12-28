# VEDA — front door for every build, test, lint, and container layer command.
#
# All development happens inside Docker (single multi-stage Dockerfile:
# base -> dev -> build -> prod). Every layer can be built and shelled into
# independently (`make build-*` / `make shell-*`).

SHELL := /bin/bash
.SHELLFLAGS := -o pipefail -c

PROJECT_NAME ?= veda
IMAGE_OWNER ?= nickspaghetti
REGISTRY_URL = ghcr.io/${IMAGE_OWNER}
IMAGE_NAME ?= ${PROJECT_NAME}
RELEASE_TAG ?= v0
IMAGE_VERSION ?= local
APP_VERSION ?= dev
IMAGE_FULL_NAME = ${REGISTRY_URL}/${IMAGE_NAME}
DOCKERFILE ?= Dockerfile
HOST_ARCH := $(shell uname -m)
DEFAULT_PLATFORM := $(if $(filter aarch64 arm64,$(HOST_ARCH)),linux/arm64,linux/amd64)
DOCKER_PLATFORM ?= ${DEFAULT_PLATFORM}
SKIP_BUILD ?= 0
CARGO_PROFILE ?= release
DEV_STAMP := .git/veda-dev.stamp
DEV_DEP := $(if $(filter 1 true,$(SKIP_BUILD)),,ensure-dev)
PROD_DEP := $(if $(filter 1 true,$(SKIP_BUILD)),,build)

UID := $(shell id -u)
GID := $(shell id -g)

TRIVY       := docker run --rm -v trivy-cache:/root/.cache
TRIVY_IMAGE := aquasec/trivy:0.77.0@sha256:6c905f47039ccead7e05e9c452b9a880e02d5a410d7eb6b70fa71fd9f7f54a36
CARGO_CACHE := -v veda-cargo-registry:/opt/cargo/registry -v veda-cargo-git:/opt/cargo/git

NAME_FLAG = $(if $(RUN_NAME),--name $(RUN_NAME))

# Build docker image by spec
# Parameters:
#   $1 - Docker build target (base, dev, build, prod)
#   $2 - Docker image tag
define build_image_by_spec
	@DOCKER_BUILDKIT=1 docker build \
		--platform ${DOCKER_PLATFORM} \
		--build-arg APP_VERSION=${APP_VERSION} \
		--build-arg CARGO_PROFILE=${CARGO_PROFILE} \
		--build-arg USER_UID=${UID} \
		--build-arg USER_GID=${GID} \
		-f ${DOCKERFILE} \
		--target $1 \
		-t $2 \
		. 1>&2
endef

DOCKER_RUN := docker run --rm $(NAME_FLAG) --user ${UID}:${GID} \
	-v $(CURDIR):/workspace \
	$(CARGO_CACHE) \
	-e HOME=/tmp \
	${IMAGE_FULL_NAME}:local-dev

.DEFAULT_GOAL := help
.PHONY: help \
	build build-base build-dev ensure-dev build-stage clean remove which-image \
	shell shell-base shell-dev shell-build shell-prod run \
	compile test lint fmt fmt-check audit scan secrets-check no-regex ci ci-lint-test \
	contracts-generate contracts-check aspire-up aspire-down perf-gate e2e lighthouse backup-db restore-db \
	tui web mcp design-up design-down aspire-up aspire-down \
	install-hooks push release-image release

##@ General

help: ## Show help menu
	@awk 'BEGIN {FS = ":.*##"} \
		/^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5); next } \
		/^[a-zA-Z0-9_-]+:.*?##/ { printf "  \033[36m%-22s\033[0m %s\n", $$1, $$2 }' \
		$(MAKEFILE_LIST)

##@ Docker Layers

build: ## Build production Docker image (`prod` stage)
	$(call build_image_by_spec,prod,${IMAGE_FULL_NAME}:local)

build-base: ## Build base runtime Docker image (`base` stage)
	$(call build_image_by_spec,base,${IMAGE_FULL_NAME}:local-base)

build-dev: ## Build development Docker image (`dev` stage: mise + minimal Rust + mold)
	$(call build_image_by_spec,dev,${IMAGE_FULL_NAME}:local-dev)
	@if [ -d .git ]; then touch "$(DEV_STAMP)"; fi

ensure-dev:
	@if ! docker image inspect "${IMAGE_FULL_NAME}:local-dev" >/dev/null 2>&1 \
		|| [ ! -f "$(DEV_STAMP)" ] \
		|| [ "${DOCKERFILE}" -nt "$(DEV_STAMP)" ] \
		|| [ "mise.toml" -nt "$(DEV_STAMP)" ]; then \
		$(MAKE) build-dev; \
	fi

build-stage: ## Build release compilation Docker image (`build` stage)
	$(call build_image_by_spec,build,${IMAGE_FULL_NAME}:local-build)

clean: ${DEV_DEP} ## Remove Rust build artifacts (`target/`) inside the dev container
	@$(DOCKER_RUN) bash -c 'if [ -f Cargo.toml ]; then mise exec -- cargo clean; else rm -rf target; fi'

remove: ## Remove previously built local Docker images
	-@docker rmi ${IMAGE_FULL_NAME}:local
	-@docker rmi ${IMAGE_FULL_NAME}:local-base
	-@docker rmi ${IMAGE_FULL_NAME}:local-dev
	-@docker rmi ${IMAGE_FULL_NAME}:local-build

which-image: ## Print the configured image identifier
	@echo ${IMAGE_FULL_NAME}:${IMAGE_VERSION}

shell: shell-dev ## Shell into the dev container (alias for shell-dev)

shell-base: build-base ## Shell into the `base` stage container
	@docker run -it --rm --user ${UID}:${GID} -v $(CURDIR):/workspace --entrypoint /bin/bash ${IMAGE_FULL_NAME}:local-base

shell-dev: ${DEV_DEP} ## Shell into the `dev` stage container
	@docker run -it --rm --user ${UID}:${GID} \
		-v $(CURDIR):/workspace \
		$(CARGO_CACHE) \
		-e HOME=/tmp \
		--entrypoint /bin/bash ${IMAGE_FULL_NAME}:local-dev

shell-build: build-stage ## Shell into the `build` stage container
	@docker run -it --rm --user ${UID}:${GID} --entrypoint /bin/bash ${IMAGE_FULL_NAME}:local-build

shell-prod: build ## Shell into the `prod` stage container
	@docker run -it --rm --user ${UID}:${GID} --entrypoint /bin/bash ${IMAGE_FULL_NAME}:local

run: build ## Run the production container locally on port 8000
	@docker run --rm -p 8000:8000 ${IMAGE_FULL_NAME}:local

##@ Verification & CI

compile: ${DEV_DEP} ## Compile all Rust workspace targets
	@$(DOCKER_RUN) mise exec -- cargo check --workspace --all-targets

test: ${DEV_DEP} ## Run all Rust unit and integration tests
	@$(DOCKER_RUN) mise exec -- cargo test --workspace

lint: ${DEV_DEP} ## Run Clippy and Biome across all workspace targets with warnings denied
	@$(DOCKER_RUN) mise exec -- cargo clippy --workspace --all-targets -- -D warnings
	@$(DOCKER_RUN) mise exec -- biome lint --error-on-warnings crates/veda-web/resources/assets/locator

fmt: ${DEV_DEP} ## Format all Rust and authored JavaScript code in place
	@$(DOCKER_RUN) mise exec -- cargo fmt --all
	@$(DOCKER_RUN) mise exec -- biome format --write crates/veda-web/resources/assets/locator

fmt-check: ${DEV_DEP} ## Check Rust and authored JavaScript formatting without modifying files
	@$(DOCKER_RUN) mise exec -- cargo fmt --all -- --check
	@$(DOCKER_RUN) mise exec -- biome format crates/veda-web/resources/assets/locator

audit: ${DEV_DEP} ## Check Cargo.lock for known security advisories
	@$(DOCKER_RUN) mise exec -- cargo audit --db /tmp/advisory-db

scan: ## Scan repo for HIGH/CRITICAL vulnerabilities, misconfigurations, and secrets
	@$(TRIVY) -v $(CURDIR):/repo:ro -w /repo $(TRIVY_IMAGE) fs --scanners vuln,misconfig,secret \
		--severity HIGH,CRITICAL --exit-code 1 --skip-dirs target,node_modules,build .

secrets-check: ${DEV_DEP} ## Scan staged git changes for secrets (gitleaks)
	@$(DOCKER_RUN) mise exec -- gitleaks protect --staged --redact

no-regex: ## Fail if regex/fancy-regex/pcre2 is declared or imported in workspace crates
	@bad_toml=$$(grep -rnE '^\s*(regex|fancy-regex|pcre2)\s*=' Cargo.toml crates/*/Cargo.toml 2>/dev/null || true); \
	bad_rs=$$(find crates -type f -name '*.rs' -print0 2>/dev/null \
		| xargs -0 -r grep -rnE '(^|[^a-zA-Z0-9_])(regex|fancy_regex|pcre2)::' 2>/dev/null || true); \
	if [ -n "$$bad_toml" ] || [ -n "$$bad_rs" ]; then \
		echo "ERROR: regex crates are forbidden in VEDA (see docs/CodingStyle.md):" >&2; \
		[ -n "$$bad_toml" ] && printf '%s\n' "$$bad_toml" >&2; \
		[ -n "$$bad_rs" ] && printf '%s\n' "$$bad_rs" >&2; \
		exit 1; \
	fi; \
	echo "no-regex: ok"

contracts-generate: ${DEV_DEP} ## Generate open data contract schemas and OpenAPI 3.1 specs from code
	@$(DOCKER_RUN) mise exec -- cargo run -q -p veda-cli -- contracts generate --output schemas

contracts-check: ${DEV_DEP} ## Fail if checked-in schemas/ contracts have drifted from Rust code
	@$(DOCKER_RUN) mise exec -- cargo run -q -p veda-cli -- contracts check --dir schemas

ci-lint-test: ${DEV_DEP} ## Run contracts-check, clippy, biome lint, and workspace tests in one container (used by CI)
	@$(DOCKER_RUN) env CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 mise exec -- bash -euo pipefail -c '\
		cargo run -q -p veda-cli -- contracts check --dir schemas && \
		cargo clippy --workspace --all-targets -- -D warnings && \
		biome lint --error-on-warnings crates/veda-web/resources/assets/locator && \
		cargo test --workspace'

ci: no-regex ${DEV_DEP} ## Run the full local CI verification suite in a single container invocation
	@$(DOCKER_RUN) mise exec -- bash -euo pipefail -c '\
		cargo run -q -p veda-cli -- contracts check --dir schemas && \
		cargo fmt --all -- --check && \
		biome format crates/veda-web/resources/assets/locator && \
		cargo clippy --workspace --all-targets -- -D warnings && \
		biome lint --error-on-warnings crates/veda-web/resources/assets/locator && \
		cargo test --workspace && \
		cargo audit --db /tmp/advisory-db'

##@ Observability & Performance Gates

perf-gate: build ## Verify prod container under --memory=64m --cpus=0.5 (VmHWM <= 48MB, oha p95 < 50ms)
	@./scripts/perf-gate.sh

e2e: ${PROD_DEP} ## Run Playwright desktop and mobile E2E tests in Docker against the prod container
	@DATA_DIR=$$(mktemp -d /tmp/veda-e2e-XXXXXX); \
	mkdir -p "$$DATA_DIR/blobs"; touch "$$DATA_DIR/veda.sqlite"; chmod -R a+rwX "$$DATA_DIR"; \
	docker run --rm -v "$$DATA_DIR:/data" -e APP_ENV=local -e DB_CONNECTION=sqlite -e DATABASE_URL=sqlite:///data/veda.sqlite -e VEDA_BLOB_DIR=/data/blobs ${IMAGE_FULL_NAME}:local migrate --force; \
	CID=$$(docker run -d --rm --memory=64m --cpus=0.5 -p 127.0.0.1:18082:8000 -v "$$DATA_DIR:/data" -e APP_ENV=local -e APP_KEY=base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= -e SESSION_DRIVER=memory -e CACHE_STORE=memory -e DB_CONNECTION=sqlite -e DATABASE_URL=sqlite:///data/veda.sqlite -e VEDA_BLOB_DIR=/data/blobs ${IMAGE_FULL_NAME}:local serve --host 0.0.0.0 --port 8000); \
	trap "docker stop $$CID >/dev/null 2>&1 || true; rm -rf $$DATA_DIR" EXIT; \
	for _ in $$(seq 1 40); do curl -fsS http://127.0.0.1:18082/health >/dev/null 2>&1 && break; sleep 0.25; done; \
	docker run --rm --network host -v "$(CURDIR):/work" -w /work/e2e -e VEDA_BASE_URL=http://127.0.0.1:18082 mcr.microsoft.com/playwright:v1.62.0-noble bash -lc 'npm install --no-audit --no-fund && npx playwright test'

lighthouse: ${PROD_DEP} ## Run Lighthouse CI mobile audit (performance >= 95, CLS = 0) against the prod container
	@DATA_DIR=$$(mktemp -d /tmp/veda-lhci-XXXXXX); \
	mkdir -p "$$DATA_DIR/blobs"; touch "$$DATA_DIR/veda.sqlite"; chmod -R a+rwX "$$DATA_DIR"; \
	docker run --rm -v "$$DATA_DIR:/data" -e APP_ENV=local -e DB_CONNECTION=sqlite -e DATABASE_URL=sqlite:///data/veda.sqlite -e VEDA_BLOB_DIR=/data/blobs ${IMAGE_FULL_NAME}:local migrate --force; \
	CID=$$(docker run -d --rm --memory=64m --cpus=0.5 -p 127.0.0.1:18083:8000 -v "$$DATA_DIR:/data" -e APP_ENV=local -e APP_KEY=base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= -e SESSION_DRIVER=memory -e CACHE_STORE=memory -e DB_CONNECTION=sqlite -e DATABASE_URL=sqlite:///data/veda.sqlite -e VEDA_BLOB_DIR=/data/blobs ${IMAGE_FULL_NAME}:local serve --host 0.0.0.0 --port 8000); \
	trap "docker stop $$CID >/dev/null 2>&1 || true; rm -rf $$DATA_DIR" EXIT; \
	for _ in $$(seq 1 40); do curl -fsS http://127.0.0.1:18083/health >/dev/null 2>&1 && break; sleep 0.25; done; \
	SID=$$(curl -fsS -X POST http://127.0.0.1:18083/api/v1/sessions -F "title=LHCI Session" -F "recording=@fixtures/sample_lsx9.tc;filename=sample_lsx9.tc" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])'); \
	docker run --rm --shm-size=512m --network host -v "$(CURDIR)/e2e:/work" -w /work mcr.microsoft.com/playwright:v1.62.0-noble bash -lc "CHROME_PATH=\$$(find /ms-playwright -path '*/chrome-linux*/chrome' -type f | head -n 1) npx --yes @lhci/cli@0.18.0 autorun --config=lighthouserc.json --collect.chromePath=\"\$$CHROME_PATH\" --collect.settings.chromeFlags='--no-sandbox --headless=new --disable-gpu --disable-dev-shm-usage' --collect.url=http://127.0.0.1:18083/ --collect.url=http://127.0.0.1:18083/sessions/$${SID} --collect.url=http://127.0.0.1:18083/inspector"

##@ Database Backups

BACKUP ?=
DB_VOLUME ?= veda_veda_app_data
DB_BACKUP_DIR := $(CURDIR)/.db-backup

backup-db: ## Back up veda.sqlite and blobs from the Docker volume into git-ignored .db-backup/
	@mkdir -p "$(DB_BACKUP_DIR)"
	@STAMP=$$(date +%Y%m%d-%H%M%S); \
	OUT="veda-$${STAMP}.tar.gz"; \
	docker run --rm -v "$(DB_VOLUME):/data:ro" -v "$(DB_BACKUP_DIR):/backup" debian:bookworm-slim \
		tar -czf "/backup/$${OUT}" -C /data .; \
	echo "Saved backup: .db-backup/$${OUT}"

restore-db: ## Restore veda.sqlite and blobs from .db-backup/ (override with BACKUP=.db-backup/file.tar.gz)
	@ARCHIVE="$(BACKUP)"; \
	if [ -z "$$ARCHIVE" ]; then \
		ARCHIVE=$$(ls -1t "$(DB_BACKUP_DIR)"/veda-*.tar.gz 2>/dev/null | head -n 1); \
	fi; \
	if [ -z "$$ARCHIVE" ] || [ ! -f "$$ARCHIVE" ]; then \
		echo "No backup archive found in .db-backup/ (run 'make backup-db' first or pass BACKUP=path)" >&2; \
		exit 1; \
	fi; \
	BASENAME=$$(basename "$$ARCHIVE"); \
	DIRNAME=$$(cd "$$(dirname "$$ARCHIVE")" && pwd); \
	echo "Restoring $$ARCHIVE into $(DB_VOLUME)..."; \
	docker compose --profile app stop veda-web >/dev/null 2>&1 || true; \
	docker run --rm -v "$(DB_VOLUME):/data" -v "$$DIRNAME:/backup:ro" debian:bookworm-slim \
		sh -c "rm -rf /data/* && tar -xzf /backup/$${BASENAME} -C /data && chmod -R a+rwX /data"; \
	docker compose --profile app up -d veda-web; \
	echo "Restored $$ARCHIVE and restarted veda-web."

##@ Applications

TUI_FILE ?=
TUI_REPORT ?=
TUI_DATA_DIR ?=

tui: ${DEV_DEP} ## Start the OpenTUI launcher (optional TUI_DATA_DIR=/path TUI_FILE=/data/log.tc TUI_REPORT=report.json)
	@docker run --rm -it --user ${UID}:${GID} \
		-v $(CURDIR):/workspace \
		$(if $(TUI_DATA_DIR),-v "$(TUI_DATA_DIR)":/data:ro) \
		$(CARGO_CACHE) \
		-e HOME=/tmp \
		${IMAGE_FULL_NAME}:local-dev mise exec -- cargo run -p veda-tui$(if $(TUI_FILE), -- "$(TUI_FILE)"$(if $(TUI_REPORT), --report "$(TUI_REPORT)"),$(if $(TUI_DATA_DIR), -- /data))

web: ${DEV_DEP} ## Start the Laravel Rust web app on port 8000 (SQLite default)
	@mkdir -p storage/app/blobs
	@docker run --rm -it --user ${UID}:${GID} \
		-p 8000:8000 \
		-v $(CURDIR):/workspace \
		$(CARGO_CACHE) \
		-e HOME=/tmp \
		-e APP_ENV=local \
		-e APP_URL=http://127.0.0.1:8000 \
		-e DB_CONNECTION=sqlite \
		-e DATABASE_URL=sqlite://storage/app/veda.sqlite?mode=rwc \
		-e VEDA_BLOB_DIR=/workspace/storage/app/blobs \
		${IMAGE_FULL_NAME}:local-dev sh -c 'mise exec -- cargo run -p veda-web -- migrate --force && mise exec -- cargo run -p veda-web -- serve --host 0.0.0.0 --port 8000'

mcp: ${DEV_DEP} ## Run the stdio MCP server (stdout is the MCP channel; logs go to stderr)
	@docker run --rm -i $(NAME_FLAG) --user ${UID}:${GID} \
		-v $(CURDIR):/workspace \
		$(CARGO_CACHE) \
		-e HOME=/tmp \
		${IMAGE_FULL_NAME}:local-dev mise exec -- cargo run -q -p veda-cli -- mcp

design-up: ## Start OpenDesign workspace in Docker (http://127.0.0.1:7456)
	@docker compose --profile design up -d
	@echo "OpenDesign running at http://127.0.0.1:$${OPEN_DESIGN_PORT:-7456} (DESIGN.md mounted at /workspace/DESIGN.md)"

design-down: ## Stop OpenDesign container
	@docker compose --profile design down

aspire-up: ## Start standalone Aspire Dashboard for OTLP telemetry (http://127.0.0.1:18888)
	@docker compose --profile aspire up -d
	@echo "Aspire Dashboard running at http://127.0.0.1:18888 (OTLP gRPC on 127.0.0.1:4317)"

aspire-down: ## Stop standalone Aspire Dashboard container
	@docker compose --profile aspire down

##@ Release & Hooks

install-hooks: ## Configure git to use tracked .githooks/
	@chmod +x .githooks/pre-commit .githooks/pre-push
	@git config core.hooksPath .githooks
	@echo "Git hooks enabled (.githooks/pre-commit and .githooks/pre-push)."

push: ## Push image to artifact registry
	@docker tag ${IMAGE_FULL_NAME}:local ${IMAGE_FULL_NAME}:${IMAGE_VERSION}
	@docker push ${IMAGE_FULL_NAME}:${IMAGE_VERSION}

release-image: ## Release CI-verified image to registry
	@docker pull ${IMAGE_FULL_NAME}:${IMAGE_VERSION}
	@docker tag ${IMAGE_FULL_NAME}:${IMAGE_VERSION} ${IMAGE_FULL_NAME}:${RELEASE_TAG}
	@docker push ${IMAGE_FULL_NAME}:${RELEASE_TAG}
	@docker tag ${IMAGE_FULL_NAME}:${IMAGE_VERSION} ${IMAGE_FULL_NAME}:latest
	@docker push ${IMAGE_FULL_NAME}:latest

release: ## Cut and push a GPG-signed release tag (VERSION=v0.1.0)
	@test -n "$(VERSION)" || (echo "Usage: make release VERSION=vX.Y.Z" >&2 && exit 1)
	@echo "$(VERSION)" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$$' || (echo "ERROR: VERSION '$(VERSION)' must match vX.Y.Z" >&2 && exit 1)
	@test "$$(git rev-parse --abbrev-ref HEAD)" = "main" || (echo "ERROR: must be on 'main' branch to cut a release." >&2 && exit 1)
	@test -z "$$(git status --porcelain)" || (echo "ERROR: working tree is not clean." >&2 && exit 1)
	@git fetch origin main --tags >/dev/null
	@test "$$(git rev-parse HEAD)" = "$$(git rev-parse origin/main)" || (echo "ERROR: local 'main' is not synced with 'origin/main'." >&2 && exit 1)
	@! git rev-parse -q --verify "refs/tags/$(VERSION)" >/dev/null || (echo "ERROR: tag '$(VERSION)' already exists." >&2 && exit 1)
	@git tag -s "$(VERSION)" -m "$(VERSION)"
	@git push origin "$(VERSION)"
	@echo "Signed tag $(VERSION) pushed — release.yml workflow triggered."
