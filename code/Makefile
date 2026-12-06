# Task Board: build and run commands.

-include .env

DATABASE_PATH ?= data/task-board.db
WASM_TARGET := wasm32-unknown-unknown

# Docker: the image on Docker Hub, its platforms, and the tag from Cargo.toml's version.
IMAGE ?= andreytkach/task-board
PLATFORMS ?= linux/amd64,linux/arm64

ifeq ($(OS),Windows_NT)
SHELL := pwsh.exe
.SHELLFLAGS := -NoProfile -NonInteractive -Command
COPY_ENV := if (-not (Test-Path .env)) { Copy-Item .env.example .env; 'Created .env from .env.example' }
VERSION := $(shell (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value)
REMOVE_DB := $$ErrorActionPreference = 'Stop'; foreach ($$f in '$(DATABASE_PATH)', '$(DATABASE_PATH)-wal', '$(DATABASE_PATH)-shm') { if (Test-Path $$f) { Remove-Item -Force $$f } }; 'Removed $(DATABASE_PATH)'
else
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
COPY_ENV := [ -f .env ] || { cp .env.example .env && echo "Created .env from .env.example"; }
REMOVE_DB := rm -f '$(DATABASE_PATH)' '$(DATABASE_PATH)-wal' '$(DATABASE_PATH)-shm' && echo "Removed $(DATABASE_PATH)"
endif

.DEFAULT_GOAL := help
.PHONY: help setup dev build run test fmt lint db-reset clean docker-build docker-local docker-run docker-push

help: ## List the targets
	@echo "setup     install tools and the wasm target, create .env"
	@echo "dev       run with live reload (cargo leptos watch)"
	@echo "build     release build (server + wasm + css)"
	@echo "run       build and run the release server"
	@echo "test      run the service tests"
	@echo "fmt       format the code"
	@echo "lint      clippy for server and browser builds; warnings fail"
	@echo "db-reset  delete the database; it is recreated on next start"
	@echo "clean     remove build output"
	@echo "docker-build  build the image for $(PLATFORMS) (tags $(VERSION) and latest; stays in the build cache)"
	@echo "docker-local  build the image for this machine only and load it as $(IMAGE):local"
	@echo "docker-run    run $(IMAGE):local at http://localhost:3344 (data in the task-board-local volume)"
	@echo "docker-push   build for $(PLATFORMS) and push $(IMAGE):$(VERSION) and :latest (docker login first)"

setup: ## Install required tools and the wasm target
	rustup target add $(WASM_TARGET)
	rustup component add rustfmt clippy
	cargo install cargo-leptos --locked
	$(COPY_ENV)

dev: ## Run with live reload
	cargo leptos watch

build: ## Release build
	cargo leptos build --release

run: ## Build and run the release server
	cargo leptos serve --release

test: ## Run the tests (server side, in-memory SQLite)
	cargo test --features ssr

fmt: ## Format the code
	cargo fmt --all

lint: ## Clippy for both builds; warnings are errors
	cargo fmt --all -- --check
	cargo clippy --features ssr --all-targets -- -D warnings
	cargo clippy --lib --no-default-features --features hydrate --target $(WASM_TARGET) -- -D warnings

db-reset: ## Delete the SQLite database (recreated and migrated on next start); stop the server first
	$(REMOVE_DB)

clean: ## Remove build output
	cargo clean

docker-build: ## Build the image for every platform (checks the build; pushes nothing)
	docker buildx build --platform $(PLATFORMS) -t $(IMAGE):$(VERSION) -t $(IMAGE):latest .

docker-local: ## Build the image for this machine and load it into Docker
	docker buildx build --load -t $(IMAGE):local .

docker-run: ## Run the local image at http://localhost:3344
	docker run --rm --name task-board-local -p 3344:3344 -v task-board-local:/data $(IMAGE):local

docker-push: ## Build for every platform and push both tags to Docker Hub
	docker buildx build --platform $(PLATFORMS) -t $(IMAGE):$(VERSION) -t $(IMAGE):latest --push .
