CARGO ?= cargo
APP := dist/Tailscale Host Monitor.app

.PHONY: build test lint bundle release run icon clean

## build: debug build of the whole workspace
build:
	$(CARGO) build --workspace

## test: run every workspace test
test:
	$(CARGO) test --workspace

## lint: clippy on all targets, warnings are errors
lint:
	$(CARGO) clippy --workspace --all-targets -- -D warnings

## bundle: release build → "dist/Tailscale Host Monitor.app" (stripped, ad-hoc signed)
bundle:
	CARGO="$(CARGO)" scripts/bundle.sh

## release: Developer ID signed, notarized and stapled zip in dist/ (needs ASC_KEY_PATH, ASC_KEY_ID, ASC_ISSUER_ID)
release:
	scripts/release.sh

## run: build the bundle and open it
run: bundle
	open "$(APP)"

## icon: regenerate packaging/AppIcon.icns
icon:
	scripts/make-icon.sh

## clean: remove cargo build output and dist/
clean:
	$(CARGO) clean
	rm -rf dist
