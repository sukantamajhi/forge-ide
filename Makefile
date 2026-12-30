# Bracer: common tasks. Run `make` or `make help` to list them.
# On Windows use GNU make from Git Bash or WinGet (winget install ezwinports.make). On Linux, plain `make`.
#
# Building for both systems:
#   make release-windows   Windows build (run it on Windows)
#   make release-linux     Linux build (run it on Linux; on Windows it goes through WSL2)
#   make release-all       both, from a Windows machine with WSL2, or one at a time on each system
#   make package-linux     dist/bracer-<version>-linux-x86_64.tar.gz (for site/install.sh)
#   make package-deb       dist/bracer_<version>_amd64.deb
#   make package-all       all three
#   make set-version V=x   the version, before a release (see docs/RELEASING.md)

CARGO  ?= cargo
APP    := forge-app
# Folder or file to open with `make run`, e.g. `make run PATH_ARG=../my-project`.
PATH_ARG ?= .
SITE_PORT ?= 8099
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)

# Which system `make` itself is running on.
ifeq ($(OS),Windows_NT)
HOST := windows
EXE  := .exe
else
HOST := $(shell uname -s | tr '[:upper:]' '[:lower:]')
EXE  :=
endif

# Linux builds made from Windows (through WSL2) go in their own folder so they never mix with the Windows ones.
LINUX_TARGET_DIR ?= target-linux
# Where the Linux program ends up: seen from Windows (WSL2) or built in place.
ifeq ($(HOST),windows)
LINUX_BIN   := $(LINUX_TARGET_DIR)/release/bracer
else
LINUX_BIN   := $(or $(CARGO_TARGET_DIR),target)/release/bracer
endif
LINUX_NAME  := bracer-$(VERSION)-linux-x86_64
LINUX_STAGE := dist/$(LINUX_NAME)
# The Windows-style path of this folder, which `wsl --cd` wants.
WIN_DIR := $(shell pwd -W 2>/dev/null || pwd)

# Packages the Linux build needs on Ubuntu or Debian (other distributions have the same libraries under other names).
LINUX_DEPS := build-essential pkg-config clang cmake libfontconfig-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
              libx11-xcb-dev libxcb1-dev libssl-dev libzstd-dev libvulkan1 libasound2-dev

.DEFAULT_GOAL := help
.PHONY: help run build release release-windows release-linux release-all test check fmt fmt-check lint clean \
        installer package-windows package-linux package-deb package-all set-version docker-package-linux docker-package-windows docker-site linux-deps site site-docker-build site-docker-run

help: ## List the available tasks
	@grep -E '^[a-zA-Z_-]+:.*## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*## "} {printf "  make %-16s %s\n", $$1, $$2}'
	@echo ""
	@echo "  Running on: $(HOST).  Version: $(VERSION)."

run: ## Run Bracer on a folder or file (PATH_ARG=...)
	$(CARGO) run -p $(APP) -- $(PATH_ARG)

build: ## Build everything (dev profile)
	$(CARGO) build --workspace

release: ## Optimised build for this system (LTO, slow first time)
	$(CARGO) build --release -p $(APP)

release-windows: ## Optimised Windows build: target/release/bracer.exe (run on Windows)
ifeq ($(HOST),windows)
	$(CARGO) build --release -p $(APP)
else
	@echo "The Windows build has to be made on Windows (it needs the MSVC build tools). Run 'make release-windows' there." && false
endif

release-linux: ## Optimised Linux build (on Windows: through WSL2, into target-linux/)
ifeq ($(HOST),windows)
	wsl.exe --cd "$(WIN_DIR)" -e bash -lc 'CARGO_TARGET_DIR=$(LINUX_TARGET_DIR) cargo build --release -p $(APP)'
else ifeq ($(HOST),linux)
	$(CARGO) build --release -p $(APP)
else
	@echo "The Linux build has to be made on Linux or in WSL2 (this is $(HOST))." && false
endif

release-all: release-windows release-linux ## Windows and Linux builds (needs Windows with WSL2, or run each on its own system)

linux-deps: ## Install the libraries the Linux build needs (Ubuntu / Debian; asks for sudo; inside WSL on Windows)
ifeq ($(HOST),windows)
	wsl.exe --cd "$(WIN_DIR)" -e bash -lc 'sudo apt-get update && sudo apt-get install -y $(LINUX_DEPS) && (command -v cargo >/dev/null || echo "Install Rust inside WSL first: https://rustup.rs")'
else ifeq ($(HOST),linux)
	sudo apt-get update && sudo apt-get install -y $(LINUX_DEPS)
else
	@echo "Linux packages are only installed on Linux." && false
endif

test: ## Run the whole workspace's tests
	$(CARGO) test --workspace

check: ## Type-check without building
	$(CARGO) check --workspace

fmt: ## Format the code
	$(CARGO) fmt --all

fmt-check: ## Fail if the code is not formatted
	$(CARGO) fmt --all -- --check

lint: ## Clippy, warnings as errors
	$(CARGO) clippy --workspace -- -D warnings

installer: package-windows ## Same as package-windows

package-windows: ## Build dist/Bracer-Setup-<version>.exe (Windows, needs Inno Setup 6)
ifeq ($(HOST),windows)
	powershell -NoProfile -ExecutionPolicy Bypass -File installer/build.ps1
else
	@echo "The installer is built on Windows with Inno Setup 6." && false
endif

# The Linux package is a folder with the program, a desktop entry, the icon and an install script, as a .tar.gz.
package-linux: release-linux ## Build dist/bracer-<version>-linux-x86_64.tar.gz (needs a Linux build)
	rm -rf "$(LINUX_STAGE)" && mkdir -p "$(LINUX_STAGE)" dist
	cp "$(LINUX_BIN)" "$(LINUX_STAGE)/bracer"
	cp installer/linux/bracer.desktop installer/linux/install.sh assets/bracer-logo.svg README.md "$(LINUX_STAGE)/"
	chmod +x "$(LINUX_STAGE)/bracer" "$(LINUX_STAGE)/install.sh"
	tar -C dist -czf "dist/$(LINUX_NAME).tar.gz" "$(LINUX_NAME)"
	cd dist && sha256sum "$(LINUX_NAME).tar.gz" > "$(LINUX_NAME).tar.gz.sha256"
	rm -rf "$(LINUX_STAGE)"
	@echo "Built dist/$(LINUX_NAME).tar.gz (and .sha256: upload both to the release; site/install.sh checks it)"

package-deb: release-linux ## Build dist/bracer_<version>_amd64.deb for Debian/Ubuntu (needs a Linux build and dpkg-deb)
ifeq ($(HOST),windows)
	wsl.exe --cd "$(WIN_DIR)" -e sh installer/linux/build-deb.sh "$(VERSION)" "$(LINUX_BIN)" dist
else
	sh installer/linux/build-deb.sh "$(VERSION)" "$(LINUX_BIN)" dist
endif
	cd dist && for f in bracer_$(VERSION)_*.deb; do sha256sum "$$f" > "$$f.sha256"; done

package-all: package-windows package-linux package-deb ## Windows installer, Linux archive and .deb (Windows with WSL2)

set-version: ## Set the version for the next release, everywhere it is written (V=0.4.0)
	@echo "$(V)" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$$' || { echo "Give a version: make set-version V=0.4.0"; false; }
	sed -i 's/^version = ".*"/version = "$(V)"/' Cargo.toml
	sed -i -E 's/"softwareVersion": "[0-9.]+"/"softwareVersion": "$(V)"/; s/(v|Setup-|bracer_|bracer-|[Vv]ersion )$(subst .,\.,$(VERSION))/\1$(V)/g' site/index.html site/features/index.html site/install/index.html
	$(CARGO) update --workspace --offline
	@echo "Next: write docs/releases/$(V).md, then follow docs/RELEASING.md."

docker-package-linux: ## Build the Linux .tar.gz and .deb in a clean Ubuntu 22.04 container (needs Docker): dist/
	HOST_UID=$$(id -u) HOST_GID=$$(id -g) docker compose run --rm package-linux

docker-package-windows: ## Build the Windows installer in a Windows container (Windows host, Windows containers mode)
	@test "$$(docker info --format '{{.OSType}}')" = windows || { echo "Docker is in Linux containers mode. Switch to Windows containers first (Docker Desktop tray icon, 'Switch to Windows containers...')."; false; }
	docker compose --profile windows run --rm package-windows

docker-site: ## Run the landing page in Docker at http://localhost:8080
	docker compose up --build site

site: ## Serve the landing page on port 8099 (SITE_PORT=...)
	cd site && python -m http.server $(SITE_PORT) --bind 127.0.0.1

SITE_IMAGE ?= forge-site
SITE_DOCKER_PORT ?= 8080

site-docker-build: ## Build the landing page image (Dockerfile.site)
	docker build -f Dockerfile.site -t $(SITE_IMAGE) .

site-docker-run: site-docker-build ## Run the landing page image at http://localhost:$(SITE_DOCKER_PORT)
	docker run --rm -p $(SITE_DOCKER_PORT):8080 $(SITE_IMAGE)

clean: ## Remove build output (including the WSL Linux build folder)
	$(CARGO) clean
	rm -rf "$(LINUX_TARGET_DIR)" "$(LINUX_STAGE)"
