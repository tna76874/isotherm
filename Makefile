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

RUST_SRC := Cargo.toml Cargo.lock $(shell find crates -name '*.rs' -o -name Cargo.toml 2>/dev/null)
WEB_SRC  := web/package.json web/index.html web/vite.config.ts \
            $(shell find web/src web/public -type f 2>/dev/null)

SERVE_ARGS := --listen $(LISTEN) --data $(DATA) --web web/dist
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
	@printf "$(B)Schnellstart:$(N)  make run      dann http://localhost:$(PORT) öffnen\n\n"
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

$(BIN): $(RUST_SRC) | check-tools
	@printf "$(Y)→ Baue Server …$(N)\n"
	cargo build --release
	@touch $@

.PHONY: build
build: $(WEB_STAMP) $(BIN) ## Oberfläche und Server bauen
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
test: setup ## Alle Tests und Prüfungen
	cargo test --quiet
	cd web && npm run check
	@printf "$(G)✓ Alle Tests bestanden.$(N)\n"

.PHONY: fmt
fmt: ## Code formatieren
	cargo fmt

# ---- Für andere Rechner ----------------------------------------------------
.PHONY: static
static: $(WEB_STAMP) ## Statisches Binary für beliebige x86_64-Linux-Rechner
	@rustup target list --installed 2>/dev/null | grep -q x86_64-unknown-linux-musl || { \
	  printf "$(Y)→ Installiere Rust-Ziel x86_64-unknown-linux-musl …$(N)\n"; \
	  rustup target add x86_64-unknown-linux-musl; }
	cargo build --release --target x86_64-unknown-linux-musl
	@$(MAKE) _package BINARY=$(STATIC_BIN) NAME=isotherm-x86_64

.PHONY: pi
pi: $(WEB_STAMP) ## Binary für Raspberry Pi (64 bit)
	@command -v aarch64-linux-gnu-gcc >/dev/null || { \
	  printf "$(R)Fehler:$(N) Cross-Linker fehlt. Installieren mit:\n  sudo apt install gcc-aarch64-linux-gnu\n" >&2; exit 1; }
	@rustup target list --installed 2>/dev/null | grep -q aarch64-unknown-linux-gnu || rustup target add aarch64-unknown-linux-gnu
	CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
	  cargo build --release --target aarch64-unknown-linux-gnu
	@$(MAKE) _package BINARY=$(PI_BIN) NAME=isotherm-pi

.PHONY: _package
_package:
	rm -rf dist/$(NAME) && mkdir -p dist/$(NAME)
	cp $(BINARY) dist/$(NAME)/isotherm
	cp -r web/dist dist/$(NAME)/web
	tar -C dist -czf dist/$(NAME).tar.gz $(NAME)
	@printf "$(G)✓ Paket:$(N) dist/$(NAME).tar.gz\n"
	@printf "  Auf dem Zielrechner: tar xzf $(NAME).tar.gz && cd $(NAME) && ./isotherm --web web\n"

# ---- Aufräumen -------------------------------------------------------------
.PHONY: clean
clean: ## Build-Ergebnisse löschen (Messungen bleiben erhalten)
	cargo clean
	rm -rf web/dist dist
	@printf "$(G)✓ Aufgeräumt.$(N) Messungen in $(DATA)/ wurden nicht angerührt.\n"
