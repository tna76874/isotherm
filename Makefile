# Isotherm – einfach `make` eingeben, dann wird erklärt, was es gibt.
#
# Alles baut sich bei Bedarf selbst: `make run` installiert fehlende
# Pakete, baut Oberfläche und Server und startet dann.

SHELL       := /bin/bash
.SHELLFLAGS := -eu -o pipefail -c
.DEFAULT_GOAL := help
MAKEFLAGS   += --no-print-directory

# ---- Einstellungen (überschreibbar, z. B. `make run PORT=9000`) ------------
PORT    ?= 8080
LISTEN  ?= 0.0.0.0:$(PORT)
DATA    ?= data
DEVICE  ?=
CLIP    ?= clip.yuyv
SECONDS ?= 3

# In ./dmake (Docker) liegen die Rust-Builds in target/docker.
TARGET_DIR := $(or $(CARGO_TARGET_DIR),target)
BIN        := $(TARGET_DIR)/release/isotherm
STATIC_BIN := $(TARGET_DIR)/x86_64-unknown-linux-musl/release/isotherm
PI_BIN     := $(TARGET_DIR)/aarch64-unknown-linux-gnu/release/isotherm
WEB_STAMP  := web/dist/index.html
GAME_STAMP := web/dist-game/index.html
FEATURES   := --features isotherm-server/embed
VERSION    ?= $(shell git describe --tags --always 2>/dev/null || echo dev)

RUST_SRC := Cargo.toml Cargo.lock $(shell find crates -name '*.rs' -o -name Cargo.toml 2>/dev/null)
WEB_SRC  := web/package.json web/index.html web/vite.config.ts \
            $(shell find web/src web/public -type f 2>/dev/null)

SERVE_ARGS := --listen $(LISTEN) --data $(DATA)
ifneq ($(DEVICE),)
SERVE_ARGS += --device $(DEVICE)
endif

# Farben nur im Terminal
ifneq ($(shell test -t 1 && echo y),)
B := \033[1m
G := \033[32m
Y := \033[33m
R := \033[31m
N := \033[0m
endif

define need
	@command -v $(1) >/dev/null 2>&1 || { \
	  printf "$(R)Fehler:$(N) '$(1)' ist nicht installiert. $(2)\n" >&2; exit 1; }
endef

# ---------------------------------------------------------------------------
.PHONY: help
help: ## Diese Übersicht
	@printf "$(B)Isotherm$(N) – Wärmebildkamera im Browser\n\n"
	@printf "$(B)Schnellstart:$(N)  make run      dann http://localhost:$(PORT) öffnen\n"
	@printf "              make app      als Fenster    ·   make game   Wärmespiel im Vollbild\n\n"
	@awk 'BEGIN{FS=":.*## "} /^[a-z][a-z-]*:.*## /{printf "  $(G)make %-10s$(N) %s\n",$$1,$$2}' $(MAKEFILE_LIST)
	@printf "\n$(B)Optionen:$(N) PORT=$(PORT)  DEVICE=/dev/videoN  DATA=$(DATA)  CLIP=$(CLIP)  SESSION=<id>\n"
	@printf "$(B)Ohne Werkzeuge auf dem Rechner:$(N) ./dmake <ziel> baut im Container (Docker/Podman), z. B. ./dmake android\n"
	@printf "Beispiele: make run DEVICE=/dev/video2   make export SESSION=2026-12-18_153012_test\n"

# ---- Abhängigkeiten --------------------------------------------------------
.PHONY: check-tools
check-tools:
	$(call need,cargo,Rust installieren: https://rustup.rs)
	@v=$$(cargo --version | awk '{print $$2}'); \
	if [ "$$(printf '%s\n' 1.85 "$$v" | sort -V | head -1)" != 1.85 ]; then \
	  printf "$(R)✗ cargo $$v ($$(command -v cargo)) ist zu alt, gebraucht wird 1.85 oder neuer.$(N)\n"; \
	  printf "  Meist liegt ein altes cargo aus dem Paketmanager vor dem von rustup im PATH:\n"; \
	  printf "    which -a cargo        # alle gefundenen cargo\n"; \
	  printf "    rustup update stable && rustup default stable\n"; \
	  printf "    sudo apt remove cargo rustc   # das alte aus dem Paketmanager entfernen\n"; \
	  printf "  Danach ein neues Terminal öffnen (oder: source ~/.cargo/env).\n"; \
	  exit 1; \
	fi
	$(call need,npm,Node.js 20+ installieren: https://nodejs.org)

web/node_modules/.package-lock.json: web/package.json web/package-lock.json | check-tools
	@printf "$(Y)→ Installiere Pakete der Oberfläche …$(N)\n"
	cd web && npm ci --no-audit --no-fund
	@touch $@

.PHONY: setup
setup: check-tools web/node_modules/.package-lock.json ## Werkzeuge prüfen und Pakete installieren
	@printf "$(G)✓ Alles bereit.$(N)\n"

# ---- Bauen ---------------------------------------------------------------
$(WEB_STAMP): web/node_modules/.package-lock.json $(WEB_SRC)
	@printf "$(Y)→ Baue Oberfläche …$(N)\n"
	cd web && npm run build
	@touch $@

$(GAME_STAMP): web/node_modules/.package-lock.json $(WEB_SRC)
	@printf "$(Y)→ Baue Spiel …$(N)\n"
	cd web && npm run build:game
	@touch $@

# The web UI is built into the binary, so it depends on both builds.
$(BIN): $(RUST_SRC) $(WEB_STAMP) $(GAME_STAMP) | check-tools
	@printf "$(Y)→ Baue Server …$(N)\n"
	cargo build --release $(FEATURES)
	@touch $@

.PHONY: build
build: $(BIN) ## Oberfläche, Spiel und Server bauen (eine Datei: target/release/isotherm)
	@printf "$(G)✓ Gebaut:$(N) $(BIN)\n"

# ---- Starten ---------------------------------------------------------------
.PHONY: run
run: build ## Mit der Kamera starten
	@if [ -z "$(DEVICE)" ] && ! ls /dev/video* >/dev/null 2>&1; then \
	  printf "$(Y)Hinweis:$(N) Keine /dev/video*-Geräte gefunden. Kamera eingesteckt?\n"; \
	  printf "         Der Server wartet und verbindet sich, sobald sie da ist.\n"; \
	  printf "         Ohne Kamera ausprobieren: $(B)make demo$(N)\n\n"; \
	fi
	@printf "$(G)→ Öffne http://localhost:$(PORT)$(N)   (Beenden mit Strg+C)\n"
	$(BIN) $(SERVE_ARGS)

.PHONY: demo
demo: build ## Ohne Kamera starten (künstliche Bilder)
	@printf "$(G)→ Öffne http://localhost:$(PORT)$(N)   (Beenden mit Strg+C)\n"
	$(BIN) $(SERVE_ARGS) --demo

.PHONY: app
app: build ## Als Desktop-App im eigenen Fenster starten
	$(BIN) app $(if $(DEVICE),--device $(DEVICE))

.PHONY: game
game: build ## Das Wärmespiel im Vollbild starten (Kiosk)
	$(BIN) game $(if $(DEVICE),--device $(DEVICE))

.PHONY: game-demo
game-demo: build ## Wärmespiel ohne Kamera ausprobieren
	$(BIN) game --demo

.PHONY: usb
usb: build ## Kamera direkt per USB lesen (wie die Android-App) – zum Testen
	@printf "$(G)→ Öffne http://localhost:$(PORT)$(N)   (braucht Schreibrecht auf /dev/bus/usb, siehe packaging/linux/60-isotherm.rules)\n"
	$(BIN) $(SERVE_ARGS) --usb

.PHONY: replay
replay: build ## Mitschnitt (CLIP=datei.yuyv) oder Messung (SESSION=id) abspielen
	@if [ -n "$(SESSION)" ]; then src="$(DATA)/sessions/$(SESSION)"; else src="$(CLIP)"; fi; \
	if [ ! -e "$$src" ]; then \
	  printf "$(R)Fehler:$(N) '$$src' gibt es nicht.\n" >&2; \
	  printf "Mitschnitt aufnehmen: make clip   |  Messungen anzeigen: make sessions\n" >&2; exit 1; \
	fi; \
	printf "$(G)→ Spiele $$src ab, öffne http://localhost:$(PORT)$(N)\n"; \
	$(BIN) $(SERVE_ARGS) --replay "$$src"

.PHONY: dev
dev: setup ## Oberfläche mit Live-Neuladen entwickeln (Server muss laufen)
	@printf "$(Y)Hinweis:$(N) In einem zweiten Terminal 'make run' oder 'make demo' starten.\n"
	cd web && npm run dev

# ---- Daten -----------------------------------------------------------------
.PHONY: clip
clip: ## Rohmitschnitt der Kamera aufnehmen (CLIP=, SECONDS=, DEVICE=)
	$(call need,v4l2-ctl,Paket 'v4l-utils' installieren.)
	@dev="$(DEVICE)"; dev="$${dev:-/dev/video0}"; \
	if [ ! -e "$$dev" ]; then printf "$(R)Fehler:$(N) $$dev nicht gefunden. Kamera eingesteckt? Anderes Gerät: DEVICE=/dev/videoN\n" >&2; exit 1; fi; \
	printf "$(Y)→ Nehme $(SECONDS) s von $$dev auf …$(N)\n"; \
	v4l2-ctl -d "$$dev" --set-fmt-video=width=256,height=384,pixelformat=YUYV \
	  --stream-mmap --stream-skip=10 --stream-count=$$(( $(SECONDS) * 25 )) --stream-to="$(CLIP)" 2>/dev/null; \
	printf "$(G)✓ Gespeichert:$(N) $(CLIP)   Abspielen: make replay CLIP=$(CLIP)\n"

.PHONY: sessions
sessions: ## Aufgezeichnete Messungen auflisten
	@if ! ls -d $(DATA)/sessions/*/ >/dev/null 2>&1; then \
	  printf "Noch keine Messungen in $(DATA)/sessions.\n"; exit 0; fi; \
	for d in $(DATA)/sessions/*/; do \
	  id=$$(basename "$$d"); size=$$(du -sh "$$d" | cut -f1); \
	  printf "  $(G)%s$(N)  %s\n" "$$id" "$$size"; \
	done; \
	printf "\nExportieren: make export SESSION=<id>\n"

.PHONY: export
export: $(BIN) ## Messung nach NumPy/CSV exportieren (SESSION=id, CELSIUS=1)
	@if [ -z "$(SESSION)" ]; then \
	  printf "$(R)Fehler:$(N) Welche Messung? Beispiel: make export SESSION=<id>\n\n" >&2; \
	  $(MAKE) sessions >&2; exit 1; fi
	$(BIN) export --data $(DATA) $(if $(CELSIUS),--celsius) "$(SESSION)"

# ---- Web-Viewer (GitHub Pages) ----------------------------------------------
WASM := $(TARGET_DIR)/wasm32-unknown-unknown/wasm/isotherm_wasm.wasm

.PHONY: viewer-build
viewer-build: check-tools web/node_modules/.package-lock.json ## Web-Viewer bauen (web/dist-viewer, wie auf GitHub Pages)
	@printf "$(Y)→ Baue Auswertung als WebAssembly …$(N)\n"
	@rustup target list --installed 2>/dev/null | grep -q wasm32-unknown-unknown || rustup target add wasm32-unknown-unknown
	cargo build --quiet -p isotherm-wasm --target wasm32-unknown-unknown --profile wasm
	cp $(WASM) web/src/viewer/isotherm.wasm
	cd web && npm run build:viewer
	@printf "$(G)✓ Web-Viewer in web/dist-viewer/$(N)\n"

VIEWER_BIND ?= 127.0.0.1
.PHONY: viewer
viewer: viewer-build ## Web-Viewer bauen und unter http://localhost:8090 zeigen
	@printf "$(G)→ http://localhost:8090$(N) (Strg+C beendet)\n"
	cd web/dist-viewer && python3 -m http.server 8090 --bind $(VIEWER_BIND)

# ---- Qualität --------------------------------------------------------------
.PHONY: test
test: setup $(WEB_STAMP) $(GAME_STAMP) ## Alle Tests und Prüfungen
	cargo test --quiet $(FEATURES)
	cd web && npm run check
	cd web && npm test
	cd batch && { [ -d node_modules ] || npm ci --ignore-scripts --no-audit --no-fund; } && npm test
	@printf "$(G)✓ Alle Tests bestanden.$(N)\n"

.PHONY: fmt
fmt: ## Code formatieren
	cargo fmt

# ---- Für andere Rechner ----------------------------------------------------
.PHONY: install
install: build ## Für diesen Benutzer installieren (Startmenü: Isotherm, Wärmespiel)
	@$(MAKE) _package BINARY=$(BIN) NAME=isotherm-local
	cd dist/isotherm-local && ./install.sh

.PHONY: static
static: $(WEB_STAMP) $(GAME_STAMP) ## Statisches Paket für beliebige x86_64-Linux-Rechner
	@rustup target list --installed 2>/dev/null | grep -q x86_64-unknown-linux-musl || { \
	  printf "$(Y)→ Installiere Rust-Ziel x86_64-unknown-linux-musl …$(N)\n"; \
	  rustup target add x86_64-unknown-linux-musl; }
	cargo build --release --target x86_64-unknown-linux-musl -p isotherm-server $(FEATURES:isotherm-server/%=%)
	@$(MAKE) _package BINARY=$(STATIC_BIN) NAME=isotherm-$(VERSION)-linux-x86_64

.PHONY: pi
pi: $(WEB_STAMP) $(GAME_STAMP) ## Paket für Raspberry Pi (64 bit)
	@command -v aarch64-linux-gnu-gcc >/dev/null || { \
	  printf "$(R)Fehler:$(N) Cross-Linker fehlt. Installieren mit:\n  sudo apt install gcc-aarch64-linux-gnu\n" >&2; exit 1; }
	@rustup target list --installed 2>/dev/null | grep -q aarch64-unknown-linux-gnu || rustup target add aarch64-unknown-linux-gnu
	CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
	  cargo build --release --target aarch64-unknown-linux-gnu -p isotherm-server $(FEATURES:isotherm-server/%=%)
	@$(MAKE) _package BINARY=$(PI_BIN) NAME=isotherm-$(VERSION)-linux-arm64

.PHONY: _package
_package:
	rm -rf dist/$(NAME) && mkdir -p dist/$(NAME)
	cp $(BINARY) dist/$(NAME)/isotherm
	cp packaging/linux/* LICENSE README.md dist/$(NAME)/
	tar -C dist -czf dist/$(NAME).tar.gz $(NAME)
	@printf "$(G)✓ Paket:$(N) dist/$(NAME).tar.gz\n"
	@printf "  Auf dem Zielrechner: tar xzf $(NAME).tar.gz && cd $(NAME) && ./install.sh\n"

# ---- Android ---------------------------------------------------------------
ANDROID_ABIS ?= arm64-v8a armeabi-v7a x86_64

.PHONY: android
CHROME ?= $(firstword $(wildcard $(HOME)/.cache/ms-playwright/chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell) $(shell command -v chromium chromium-browser google-chrome 2>/dev/null))

.PHONY: e2e
e2e: build ## Kamera-Überlagerung und FLIR ONE Ende-zu-Ende prüfen (Handy hochkant, simulierte Kameras; braucht Chromium)
	@test -n "$(CHROME)" || { echo "Chromium nicht gefunden: CHROME=/pfad/zu/chrome angeben"; exit 1; }
	node web/test/e2e/overlay.e2e.ts $(BIN) "$(CHROME)" target/e2e
	node web/test/e2e/flirone.e2e.ts $(BIN) "$(CHROME)" target/e2e-flirone

.PHONY: flatpak
flatpak: $(WEB_STAMP) $(GAME_STAMP) ## Flatpak bauen und für diesen Benutzer installieren (braucht flatpak-builder)
	$(call need,flatpak-builder,Installieren: sudo apt install flatpak-builder)
	flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
	flatpak-builder --user --install-deps-from=flathub --force-clean --install flatpak-build packaging/flatpak/io.github.tna76874.isotherm.yml
	@printf "$(G)✓ Installiert.$(N) Starten: flatpak run io.github.tna76874.isotherm (Spiel: … game)\n"

.PHONY: windows-check
windows-check: ## Prüfen, ob der Windows-Build kompiliert (ohne Windows)
	$(call need,x86_64-w64-mingw32-gcc,Paket 'gcc-mingw-w64-x86-64' installieren.)
	rustup target add x86_64-pc-windows-gnu
	cargo check --target x86_64-pc-windows-gnu -p isotherm-server --features window

android: $(WEB_STAMP) ## Android-APK bauen (braucht ANDROID_HOME, NDK, cargo-ndk, gradle)
	@test -n "$${ANDROID_HOME:-}" || { printf "$(R)Fehler:$(N) ANDROID_HOME ist nicht gesetzt (Android-SDK).\n" >&2; exit 1; }
	$(call need,cargo-ndk,Installieren: cargo install cargo-ndk)
	$(call need,gradle,Gradle 8.11+ installieren oder die GitHub-Pipeline nutzen.)
	cargo ndk $(foreach a,$(ANDROID_ABIS),-t $(a)) -P 26 -o android/app/src/main/jniLibs build --release -p isotherm-android
	cd android && ISOTHERM_VERSION=$(VERSION) gradle --no-daemon assembleRelease
	@printf "$(G)✓ APK:$(N) android/app/build/outputs/apk/release/app-release.apk\n"
	@test -n "$${ISOTHERM_KEYSTORE:-}" || printf "$(Y)Hinweis:$(N) ohne ISOTHERM_KEYSTORE mit dem Debug-Schlüssel signiert (nicht über Releases aktualisierbar).\n"

.PHONY: keystore
keystore: ## Android-Signierschlüssel einmalig erzeugen (für GitHub-Secrets)
	packaging/android/make-keystore.sh

.PHONY: bump
bump: ## Version erhöhen, committen, taggen: make bump [BUMP=patch|minor|major]
	@test -z "$$(git status --porcelain --untracked-files=no)" || { printf "$(R)Fehler:$(N) Erst alle Änderungen committen.\n" >&2; exit 1; }
	@last=$$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || echo v0.0.0); \
	set -- $$(echo "$${last#v}" | tr '.-' '  '); ma=$${1:-0}; mi=$${2:-0}; pa=$${3:-0}; \
	case "$(BUMP)" in \
	  major) ma=$$((ma+1)); mi=0; pa=0;; \
	  minor) mi=$$((mi+1)); pa=0;; \
	  patch|"") pa=$$((pa+1));; \
	  *) printf "$(R)Fehler:$(N) BUMP=patch, minor oder major.\n" >&2; exit 1;; \
	esac; \
	new="$$ma.$$mi.$$pa"; \
	sed -i "0,/^version = \".*\"/s//version = \"$$new\"/" Cargo.toml; \
	(cd web && npm version "$$new" --no-git-tag-version --allow-same-version >/dev/null); \
	awk -v v="$$new" '/^name = "isotherm/{f=1} f && /^version = /{$$0="version = \"" v "\""; f=0} {print}' Cargo.lock > Cargo.lock.tmp && mv Cargo.lock.tmp Cargo.lock; \
	git add Cargo.toml Cargo.lock web/package.json web/package-lock.json; \
	git commit -q -m "Version v$$new"; \
	git tag -a "v$$new" -m "Isotherm v$$new"; \
	printf "$(G)✓ $$last → v$$new$(N) (Commit und Tag lokal). Veröffentlichen: $(B)make release$(N)\n"

.PHONY: release
release: ## Branch und Release-Tag pushen (Standard: Tag des letzten bump) – baut alles auf GitHub
	@tag="$(TAG)"; [ -n "$$tag" ] || tag=$$(git describe --tags --exact-match --match 'v[0-9]*' HEAD 2>/dev/null); \
	case "$$tag" in v[0-9]*) ;; *) printf "$(R)Fehler:$(N) Kein Versions-Tag auf HEAD: erst $(B)make bump$(N) oder TAG=v1.2.3 angeben.\n" >&2; exit 1;; esac; \
	git rev-parse -q --verify "refs/tags/$$tag" >/dev/null || git tag -a "$$tag" -m "Isotherm $$tag"; \
	git push origin HEAD && git push origin "$$tag" && \
	printf "$(G)✓ Tag $$tag gepusht.$(N) Die Pipeline baut jetzt APK und Linux-Pakete:\n  https://github.com/tna76874/isotherm/actions\n"

.PHONY: retag
retag: ## Bestehenden Tag auf den aktuellen Commit setzen und neu pushen (Standard: letzter Tag, sonst TAG=v1.2.3)
	@test -z "$$(git status --porcelain --untracked-files=no)" || { printf "$(R)Fehler:$(N) Erst alle Änderungen committen.\n" >&2; exit 1; }
	@tag="$(TAG)"; [ -n "$$tag" ] || tag=$$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null); \
	case "$$tag" in v[0-9]*) ;; *) printf "$(R)Fehler:$(N) Kein Versions-Tag gefunden: TAG=v1.2.3 angeben.\n" >&2; exit 1;; esac; \
	old=$$(git rev-parse --short "$$tag^{commit}" 2>/dev/null || echo neu); \
	git tag -f -a "$$tag" -m "Isotherm $$tag" >/dev/null && \
	git push origin HEAD && git push --force origin "refs/tags/$$tag" && \
	printf "$(G)✓ $$tag: $$old → $$(git rev-parse --short HEAD), neu gepusht.$(N) Die Pipeline baut das Release neu.\n"

# ---- Aufräumen -------------------------------------------------------------
.PHONY: clean
clean: ## Build-Ergebnisse löschen (Messungen bleiben erhalten)
	cargo clean
	rm -rf web/dist web/dist-game web/dist-viewer web/src/viewer/isotherm.wasm dist android/app/build android/app/src/main/jniLibs
	@printf "$(G)✓ Aufgeräumt.$(N) Messungen in $(DATA)/ wurden nicht angerührt.\n"
