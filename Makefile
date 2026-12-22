.DEFAULT_GOAL := help

# Homebrew Rust does not include the LLVM coverage tools, so use those of Homebrew LLVM.
# With a rustup toolchain, cargo-llvm-cov finds its own tools.
LLVM_BIN := /opt/homebrew/opt/llvm/bin
ifneq ($(findstring /homebrew/,$(shell rustc --print sysroot)),)
export LLVM_COV ?= $(LLVM_BIN)/llvm-cov
export LLVM_PROFDATA ?= $(LLVM_BIN)/llvm-profdata
endif

.PHONY: help build run app open install devices check fmt-check lint test fmt clean

help: ## Show this list
	@awk -F ':.*## ' '/^[a-z-]+:.*## / { printf "  %-10s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

build: ## Build the release binary
	cargo build --release

run: ## Start Vocodeur from this terminal
	cargo run --release

app: ## Build dist/Vocodeur.app
	./scripts/bundle.sh

open: app ## Build and start dist/Vocodeur.app
	open dist/Vocodeur.app

install: app ## Install in /Applications and start (stops a running Vocodeur)
	pkill -x vocodeur || true
	ditto dist/Vocodeur.app /Applications/Vocodeur.app
	open /Applications/Vocodeur.app

devices: ## List the audio devices
	cargo run --release --quiet -- devices

check: fmt-check lint test ## Run all checks (format, lint, tests)

fmt-check: ## Make sure that the code is formatted
	cargo fmt --check

lint: ## Run clippy, warnings are errors
	cargo clippy --all-targets -- -D warnings

# Test code always runs, so counting it would make the number look better than it is.
TEST_FILES := (tests|testing)\.rs$$|/tests/
MIN_COVERAGE := 95

test: ## Run the tests, fail below 95% line coverage
	@command -v cargo-llvm-cov >/dev/null || { echo "Install the coverage tool: brew install cargo-llvm-cov llvm"; exit 1; }
	cargo llvm-cov --ignore-filename-regex '$(TEST_FILES)' --fail-under-lines $(MIN_COVERAGE)

fmt: ## Format the code
	cargo fmt

clean: ## Delete the build results and dist/
	cargo clean
	rm -rf dist
