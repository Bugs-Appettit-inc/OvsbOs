# Makefile - Geany 2.1 p/ o ORRA (musl estatico, GTK3 do sysroot).
# Uso: make [-C userland/geany] (chamado pelo userland/Makefile,
# condicional GEANYAPP — so quando a arvore de fontes existe em
# ../geany-port/geany-2.1, fora do git como o xorg-build).
# Saida: userland/build/geany (binario estatico musl, base
# 0x37000000) + userland/geany-data/ (dados: .glade, filedefs,
# templates, icones). O build em si vive em
# ~/workspace/geany-port/build-geany.sh (configure autotools +
# make + install DESTDIR + strip + sync p/ o repo); este Makefile
# so o dispara. Sem a arvore de fontes, o `all` nem pede o alvo e
# o binario versionado em build/ continua sendo embutido.
ROOT := $(abspath ../..)
GEANY_PORT := $(abspath $(ROOT)/../geany-port)
BUILD_SCRIPT := $(GEANY_PORT)/build-geany.sh

.PHONY: all check clean
all: check ../build/geany

check:
	@test -x $(BUILD_SCRIPT) || { \
		echo "geany: falta $(BUILD_SCRIPT) — arvore geany-port ausente"; \
		exit 1; }

../build/geany: Makefile
	@mkdir -p $(dir $@)
	sh $(BUILD_SCRIPT)

clean:
	rm -f ../build/geany
