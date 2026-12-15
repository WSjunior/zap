# Onde o `make install` põe o programa. Para o sistema inteiro: make install PREFIX=/usr/local
PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
UNITDIR := $(PREFIX)/share/systemd/user
APPDIR := $(PREFIX)/share/applications
ICONDIR := $(PREFIX)/share/icons/hicolor/64x64/apps
TARGET := target/release

# Units copiadas pelo install, sem ligar nenhuma. As do exemplo semanal ficam só como modelo.
UNITS := $(filter-out systemd/zap-exemplo-%,$(wildcard systemd/*.service systemd/*.timer))

.PHONY: build install uninstall test

# O zap (comandos, serviços e bandeja) e o zap-cliente (a janela), em target/release/.
build:
	cargo build --release --locked -p zap -p zap-cliente

# Põe binários, units, atalho e ícone no PREFIX: nada do que roda fica na pasta do código. O
# install troca o arquivo mesmo com os serviços no ar; eles só usam o novo depois do restart.
install: build
	install -Dm755 -t $(BINDIR) $(TARGET)/zap $(TARGET)/zap-cliente
	install -Dm644 crates/zap-tray/icones/base.png $(ICONDIR)/zappessoal.png
	install -d $(UNITDIR) $(APPDIR)
	for f in $(UNITS); do sed 's|@BIN@|$(BINDIR)|g' $$f > $(UNITDIR)/$$(basename $$f) || exit 1; done
	sed 's|@BIN@|$(BINDIR)|g' desktop/zap.desktop > $(APPDIR)/zap.desktop
	-systemctl --user daemon-reload

# Tira o programa; os dados e a configuração ficam.
uninstall:
	rm -f $(BINDIR)/zap $(BINDIR)/zap-cliente $(ICONDIR)/zappessoal.png $(APPDIR)/zap.desktop
	rm -f $(addprefix $(UNITDIR)/,$(notdir $(UNITS)))

# Testes de um crate, com filtro opcional: make test CRATE=zap-servico FILTRO=inventario
# Sem CRATE o alvo falha: ele nunca roda os testes do workspace inteiro.
test:
ifndef CRATE
	$(error Informe o crate: make test CRATE=<crate> [FILTRO=<filtro>])
endif
	cargo nextest run -p $(CRATE) $(FILTRO)
