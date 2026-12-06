# Openbox (programa opcional, fora da ISO)

O Openbox 3.6.1 (musl estático) foi removido do projeto em 2026-12-06 a
pedido do usuário — o fvwm é o WM do sistema e o Openbox era bloat
(7,6 MB + pango/cairo, com crash sem diagnóstico).

Ele continua aqui no repositório como programa opcional: não é embarcado
no initramfs nem aparece nos comandos do shell (`openbox`/`xob`/`xobs`
foram removidos).

- `openbox` — binário 3.6.1 (ET_EXEC, -no-pie, stripped)
- `openbox-3.6.1/rc.xml` — config default de fábrica
- `openbox-3.6.1/Clearlooks/openbox-3/themerc` — tema Clearlooks

Para voltar a usar: re-adicionar as entradas em
`kernel/src/kernel/initramfs.rs` (`/bin/openbox`,
`/usr/share/themes/Clearlooks/openbox-3/themerc`,
`/etc/xdg/openbox/rc.xml`) e rebuildar a ISO.
