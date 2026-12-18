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

BIN        := target/release/isotherm
STATIC_BIN := target/x86_64-unknown-linux-musl/release/isotherm
PI_BIN     := target/aarch64-unknown-linux-gnu/release/isotherm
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
	@printf "Beispiele: make run DEVICE=/dev/video2   make export SESSION=2026-12-18_153012_test\n"

# ---- Abhängigkeiten --------------------------------------------------------
.PHONY: check-tools
check-tools:
	$(call need,cargo,Rust installieren: https://rustup.rs)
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

# ---- Qualität --------------------------------------------------------------
.PHONY: test
test: setup $(WEB_STAMP) $(GAME_STAMP) ## Alle Tests und Prüfungen
	cargo test --quiet $(FEATURES)
	cd web && npm run check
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

.PHONY: release
release: ## Release taggen und pushen: make release VERSION=v0.2.0 (baut alles auf GitHub)
	@case "$(VERSION)" in v[0-9]*) ;; *) printf "$(R)Fehler:$(N) VERSION=v1.2.3 angeben.\n" >&2; exit 1;; esac
	git tag -a $(VERSION) -m "Isotherm $(VERSION)"
	git push origin $(VERSION)
	@printf "$(G)✓ Tag $(VERSION) gepusht.$(N) Die Pipeline baut jetzt APK und Linux-Pakete:\n  https://github.com/tna76874/isotherm/actions\n"

# ---- Aufräumen -------------------------------------------------------------
.PHONY: clean
clean: ## Build-Ergebnisse löschen (Messungen bleiben erhalten)
	cargo clean
	rm -rf web/dist web/dist-game dist android/app/build android/app/src/main/jniLibs
	@printf "$(G)✓ Aufgeräumt.$(N) Messungen in $(DATA)/ wurden nicht angerührt.\n"
