# Install, update and uninstall LunaMail on Linux from source.
#   make install        build and install to $(PREFIX) (default /usr/local)
#   make install USER=1 install to ~/.local instead (no sudo needed)
#   make uninstall

PREFIX ?= /usr/local
DESTDIR ?=
APP_ID = lunamail
VERSION = 0.1.0

ifeq ($(USER),1)
PREFIX := $(HOME)/.local
endif

.PHONY: build test install uninstall deb

build:
	cargo build --release --locked -p lunamail

test:
	cargo test --workspace --locked

install: build
	install -Dm0755 target/release/lunamail "$(DESTDIR)$(PREFIX)/bin/lunamail"
	install -Dm0644 assets/lunamail.desktop "$(DESTDIR)$(PREFIX)/share/applications/lunamail.desktop"
	install -Dm0644 assets/io.github.JaganSrinivasan.LunaMail.metainfo.xml \
		"$(DESTDIR)$(PREFIX)/share/metainfo/io.github.JaganSrinivasan.LunaMail.metainfo.xml"
	for size in 16 24 32 48 64 128 256 512; do \
		install -Dm0644 "assets/lunamail-$$size.png" "$(DESTDIR)$(PREFIX)/share/icons/hicolor/$${size}x$${size}/apps/lunamail.png"; \
	done
	install -Dm0644 LICENSE.md "$(DESTDIR)$(PREFIX)/share/doc/lunamail/LICENSE.md"
	@# Refresh icon and desktop caches so panels show the new icon without a shell restart.
	@if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -q -f -t "$(DESTDIR)$(PREFIX)/share/icons/hicolor" 2>/dev/null || true; fi
	@if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database -q "$(DESTDIR)$(PREFIX)/share/applications" 2>/dev/null || true; fi
	@echo "Installed LunaMail to $(DESTDIR)$(PREFIX). Run: lunamail"

uninstall:
	rm -f "$(DESTDIR)$(PREFIX)/bin/lunamail"
	rm -f "$(DESTDIR)$(PREFIX)/share/applications/lunamail.desktop"
	rm -f "$(DESTDIR)$(PREFIX)/share/metainfo/io.github.JaganSrinivasan.LunaMail.metainfo.xml"
	for size in 16 24 32 48 64 128 256 512; do \
		rm -f "$(DESTDIR)$(PREFIX)/share/icons/hicolor/$${size}x$${size}/apps/lunamail.png"; \
	done
	rm -f "$(DESTDIR)$(PREFIX)/share/doc/lunamail/LICENSE.md"
	@echo "Removed LunaMail binaries. Your local mail cache and settings were kept."

deb:
	bash packaging/debian/build-deb.sh $(VERSION)
