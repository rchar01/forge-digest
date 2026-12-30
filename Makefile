SHELL := /bin/sh
.DEFAULT_GOAL := help

.PHONY: help shell build dist test test-desktop lint fmt verify lock

## Show available commands
help:
	@printf '%s\n' 'Usage: make <target>'
	@awk '/^## / { help = substr($$0, 4); next } \
		/^[a-z-]+:/ && help { sub(/:.*/, "", $$1); printf "  %-16s %s\n", $$1, help; help = "" }' $(MAKEFILE_LIST)

## Open Bash in the development container
shell:
	@./scripts/devshell

## Build target/release/forge-digest
build:
	@./scripts/in-container ./scripts/build

## Prepare a Linux binary and its SHA-256 checksum in dist/
dist:
	@./scripts/in-container ./scripts/dist

## Run the offline test suite
test:
	@./scripts/in-container ./scripts/test

## Deliver a notification to Mako in an isolated headless Wayland session
test-desktop:
	@./scripts/in-container --desktop ./scripts/test-desktop

## Check formatting, Clippy and shell scripts
lint:
	@./scripts/in-container ./scripts/lint

## Format the Rust sources
fmt:
	@./scripts/in-container cargo fmt --all

## Run lint and tests
verify:
	@./scripts/in-container ./scripts/verify

## Regenerate Cargo.lock from the registry (network required)
lock:
	@./scripts/in-container --update-lock
