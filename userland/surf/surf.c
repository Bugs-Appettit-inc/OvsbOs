/* surf.c - Navegador grafico minimo p/ o ORRA (WebKitGTK / GTK3).
 *
 * Caminho: userland/surf/surf.c, binario /bin/surf (base 0x34E00000).
 * Compilado com o g++ musl (ver userland/surf/Makefile); entra no
 * `make -C userland` pelo condicional SURFAPP do userland/Makefile
 * (so quando webkit2gtk-4.1 + GTK3 existirem no sysroot — libs da
 * Lia, item 20). Sem as libs, o build pula o surf em silencio e o
 * menu do fvwm esconde a entrada via `Test (x surf)`.
 *
 * Estilo suckless surf (2.1) portado p/ GTK3 + webkit2gtk-4.1 (o
 * caminho da Lia: WebKitGTK 2.42.x, GTK3, API 4.1; o 2.46.6 desta
 * copia expoe a mesma API 4.1 com USE_GTK4=OFF). GTK4 +
 * webkitgtk-6.0 continua disponivel com `make SURF_GTK4=1`.
 * Uma janela, uma barra de endereco e um WebKitWebView. Sem dmenu
 * (nao existe no ORRA): a barra de endereco e um GtkEntry embutido.
 *
 * Configuracao (runtime, nao config.h compilado): /etc/surf.conf
 * (fonte versionada: userland/surf.conf), formato chave=valor:
 * homepage, search_url (modelo com %s), zoom. `surf -c ARQUIVO`
 * usa outro arquivo; sem o arquivo, valem os padroes.
 *
 * Limites honestos (v1):
 * - So HTTP: o ORRA nao tem TLS ainda (o curl tambem e HTTP-only).
 *   A URL padrao e http://info.cern.ch (HTTP puro, a primeira
 *   pagina web da historia); https:// vai falhar no load ate o TLS
 *   existir — e a busca padrao (DuckDuckGo HTML) tambem redireciona
 *   p/ HTTPS.
 * - Sem abas, sem historico, sem downloads, sem adblock.
 * - Busca: palavra solta ou texto com espaco vai p/ o search_url;
 *   dominio sem esquema ganha http://.
 */

#include <gtk/gtk.h>
#ifdef SURF_GTK3
#include <webkit2/webkit2.h>
/* GTK3 chama o Alt de MOD1; no GTK4 o nome e ALT (mesmo bit, 1<<3). */
#define SURF_ALT_MASK GDK_MOD1_MASK
#else
#include <webkit/webkit.h>
#define SURF_ALT_MASK GDK_ALT_MASK
#endif
#include <string.h>
#include <stdlib.h>
#include <stdio.h>

#ifdef SURF_GTK3
#define SURF_VERSION "surf-orra 0.1 (WebKitGTK 4.1)"
#else
#define SURF_VERSION "surf-orra 0.1 (WebKitGTK 6.0)"
#endif
#define SURF_CONFIG_PATH "/etc/surf.conf"
#define SURF_DEFAULT_HOMEPAGE "http://info.cern.ch"
#define SURF_DEFAULT_SEARCH "http://duckduckgo.com/html/?q=%s"
#define SURF_DEFAULT_ZOOM 1.0
#define ZOOM_STEP 0.1
#define ZOOM_MIN 0.3
#define ZOOM_MAX 3.0

typedef struct {
	char *homepage;
	char *search_url; /* modelo de busca, com %s p/ a pesquisa */
	double zoom;
} SurfConfig;

typedef struct {
	GtkWidget *window;
	GtkWidget *entry;
	WebKitWebView *view;
	SurfConfig *cfg;
	gboolean fullscreen;
} Surf;

/* Config padrao (ainda sem arquivo lido). */
static SurfConfig surf_cfg = { NULL, NULL, SURF_DEFAULT_ZOOM };

static void
config_set(SurfConfig *cfg, const char *key, const char *val)
{
	if (!strcmp(key, "homepage")) {
		g_free(cfg->homepage);
		cfg->homepage = g_strdup(val);
	} else if (!strcmp(key, "search_url")) {
		g_free(cfg->search_url);
		cfg->search_url = g_strdup(val);
	} else if (!strcmp(key, "zoom")) {
		double z = g_ascii_strtod(val, NULL);
		if (z >= ZOOM_MIN && z <= ZOOM_MAX)
			cfg->zoom = z;
	}
	/* chave desconhecida: ignorada em silencio */
}

static void
load_config(SurfConfig *cfg, const char *path)
{
	FILE *f = fopen(path, "r");
	if (!f)
		return; /* sem arquivo: padroes */
	char line[1024];
	while (fgets(line, sizeof line, f)) {
		char *p = line;
		while (*p == ' ' || *p == '\t')
			p++;
		if (*p == '#' || *p == '\n' || *p == '\0')
			continue;
		char *eq = strchr(p, '=');
		if (!eq) {
			g_printerr("surf: linha invalida em %s: %s", path, line);
			continue;
		}
		*eq = '\0';
		char *key = p, *val = eq + 1;
		char *end = key + strlen(key);
		while (end > key && (end[-1] == ' ' || end[-1] == '\t'))
			*--end = '\0';
		while (*val == ' ' || *val == '\t')
			val++;
		end = val + strlen(val);
		while (end > val && (end[-1] == ' ' || end[-1] == '\t' ||
		                     end[-1] == '\n' || end[-1] == '\r'))
			*--end = '\0';
		if (*key && *val)
			config_set(cfg, key, val);
	}
	fclose(f);
}

/* Palavra solta ("wikipedia") ou texto com espaco ("gta 6") e busca;
 * o resto sem esquema e dominio (ganha http://). */
static gboolean
looks_like_search(const char *input)
{
	if (strchr(input, ' '))
		return TRUE;
	if (!strchr(input, '.') && !strchr(input, '/') && !strchr(input, ':'))
		return TRUE;
	return FALSE;
}

static char *
search_uri(const char *templ, const char *query)
{
	const char *ph = strstr(templ, "%s");
	if (!ph)
		return g_strdup_printf("%s%s", templ, query);
	GString *s = g_string_new(NULL);
	g_string_append_len(s, templ, ph - templ);
	g_string_append(s, query);
	g_string_append(s, ph + 2);
	return g_string_free(s, FALSE);
}

static char *
normalize_uri(SurfConfig *cfg, const char *input)
{
	if (!input)
		return g_strdup(cfg->homepage);
	while (*input == ' ' || *input == '\t')
		input++;
	if (!*input)
		return g_strdup(cfg->homepage);
	if (!strcmp(input, "about:home"))
		return g_strdup(cfg->homepage);
	if (strstr(input, "://"))
		return g_strdup(input);
	if (looks_like_search(input)) {
		char *q = g_uri_escape_string(input, NULL, TRUE);
		char *uri = search_uri(cfg->search_url, q);
		g_free(q);
		return uri;
	}
	return g_strdup_printf("http://%s", input);
}

static void
on_entry_activate(GtkEntry *entry, gpointer data)
{
	Surf *s = (Surf *)data;
	const char *text = gtk_entry_buffer_get_text(gtk_entry_get_buffer(entry));
	char *uri = normalize_uri(s->cfg, text);
	webkit_web_view_load_uri(s->view, uri);
	g_free(uri);
}

static void
on_load_changed(WebKitWebView *view, WebKitLoadEvent event, gpointer data)
{
	Surf *s = (Surf *)data;
	(void)view;
	if (event == WEBKIT_LOAD_STARTED) {
		gtk_window_set_title(GTK_WINDOW(s->window), "Carregando... - Surf");
		return;
	}
	if (event != WEBKIT_LOAD_FINISHED)
		return;
	const char *uri = webkit_web_view_get_uri(view);
	if (uri)
		gtk_entry_buffer_set_text(gtk_entry_get_buffer(GTK_ENTRY(s->entry)), uri, -1);
}

static void
on_title_changed(GObject *obj, GParamSpec *pspec, gpointer data)
{
	Surf *s = (Surf *)data;
	(void)obj;
	(void)pspec;
	const char *title = webkit_web_view_get_title(s->view);
	if (title && *title) {
		char *full = g_strdup_printf("%s - Surf", title);
		gtk_window_set_title(GTK_WINDOW(s->window), full);
		g_free(full);
	} else {
		gtk_window_set_title(GTK_WINDOW(s->window), "Surf");
	}
}

static void
zoom_step(Surf *s, double delta)
{
	double z = webkit_web_view_get_zoom_level(s->view) + delta;
	if (z < ZOOM_MIN)
		z = ZOOM_MIN;
	if (z > ZOOM_MAX)
		z = ZOOM_MAX;
	webkit_web_view_set_zoom_level(s->view, z);
}

static gboolean
on_key_pressed(GtkEventControllerKey *controller, guint keyval,
               guint keycode, GdkModifierType state, gpointer data)
{
	Surf *s = (Surf *)data;
	(void)controller;
	(void)keycode;
	if (state & GDK_CONTROL_MASK) {
		switch (keyval) {
		case GDK_KEY_r: /* Ctrl+R: recarregar */
			webkit_web_view_reload(s->view);
			return TRUE;
		case GDK_KEY_l: /* Ctrl+L: focar a barra de endereco */
			gtk_widget_grab_focus(s->entry);
			return TRUE;
		case GDK_KEY_q: /* Ctrl+Q: fechar */
			gtk_window_close(GTK_WINDOW(s->window));
			return TRUE;
		case GDK_KEY_plus:  /* Ctrl++: zoom in */
		case GDK_KEY_equal: /* Ctrl+=: zoom in (mesma tecla sem Shift) */
			zoom_step(s, +ZOOM_STEP);
			return TRUE;
		case GDK_KEY_minus: /* Ctrl+-: zoom out */
			zoom_step(s, -ZOOM_STEP);
			return TRUE;
		case GDK_KEY_0: /* Ctrl+0: zoom do config */
			webkit_web_view_set_zoom_level(s->view, s->cfg->zoom);
			return TRUE;
		default:
			return FALSE;
		}
	}
	if (state & SURF_ALT_MASK) { /* Alt */
		switch (keyval) {
		case GDK_KEY_Left: /* Alt+Left: voltar */
			if (webkit_web_view_can_go_back(s->view))
				webkit_web_view_go_back(s->view);
			return TRUE;
		case GDK_KEY_Right: /* Alt+Right: avancar */
			if (webkit_web_view_can_go_forward(s->view))
				webkit_web_view_go_forward(s->view);
			return TRUE;
		case GDK_KEY_Home: /* Alt+Home: pagina inicial */
			webkit_web_view_load_uri(s->view, s->cfg->homepage);
			return TRUE;
		default:
			return FALSE;
		}
	}
	if (keyval == GDK_KEY_F11) { /* F11: tela cheia */
		if (s->fullscreen)
			gtk_window_unfullscreen(GTK_WINDOW(s->window));
		else
			gtk_window_fullscreen(GTK_WINDOW(s->window));
		s->fullscreen = !s->fullscreen;
		return TRUE;
	}
	return FALSE;
}

static void
on_activate(GtkApplication *app, gpointer data)
{
	const char *start_url = data ? (const char *)data : surf_cfg.homepage;
	Surf *s = g_new0(Surf, 1);
	s->cfg = &surf_cfg;

	s->window = gtk_application_window_new(app);
	gtk_window_set_title(GTK_WINDOW(s->window), "Surf");
	gtk_window_set_default_size(GTK_WINDOW(s->window), 1024, 768);

	GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
#ifdef SURF_GTK3
	gtk_container_add(GTK_CONTAINER(s->window), box);
#else
	gtk_window_set_child(GTK_WINDOW(s->window), box);
#endif

	s->entry = gtk_entry_new();
	gtk_entry_set_placeholder_text(GTK_ENTRY(s->entry), "URL ou pesquisa");
	gtk_entry_buffer_set_text(gtk_entry_get_buffer(GTK_ENTRY(s->entry)),
	                          start_url, -1);
	g_signal_connect(s->entry, "activate", G_CALLBACK(on_entry_activate), s);
#ifdef SURF_GTK3
	gtk_box_pack_start(GTK_BOX(box), s->entry, FALSE, FALSE, 0);
#else
	gtk_box_append(GTK_BOX(box), s->entry);
#endif

#ifdef SURF_GTK3
	GtkWidget *scrolled = gtk_scrolled_window_new(NULL, NULL);
#else
	GtkWidget *scrolled = gtk_scrolled_window_new();
#endif
	gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scrolled),
	                               GTK_POLICY_AUTOMATIC, GTK_POLICY_AUTOMATIC);
	s->view = WEBKIT_WEB_VIEW(webkit_web_view_new());
	gtk_widget_set_hexpand(GTK_WIDGET(s->view), TRUE);
	gtk_widget_set_vexpand(GTK_WIDGET(s->view), TRUE);
	webkit_web_view_set_zoom_level(s->view, surf_cfg.zoom);
#ifdef SURF_GTK3
	gtk_container_add(GTK_CONTAINER(scrolled), GTK_WIDGET(s->view));
	gtk_box_pack_start(GTK_BOX(box), scrolled, TRUE, TRUE, 0);
#else
	gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scrolled),
	                              GTK_WIDGET(s->view));
	gtk_box_append(GTK_BOX(box), scrolled);
#endif

	g_signal_connect(s->view, "load-changed", G_CALLBACK(on_load_changed), s);
	g_signal_connect(s->view, "notify::title", G_CALLBACK(on_title_changed), s);

#ifdef SURF_GTK3
	GtkEventController *keys = gtk_event_controller_key_new(s->window);
#else
	GtkEventController *keys = gtk_event_controller_key_new();
	gtk_widget_add_controller(s->window, keys);
#endif
	g_signal_connect(keys, "key-pressed", G_CALLBACK(on_key_pressed), s);

	webkit_web_view_load_uri(s->view, start_url);
	gtk_window_present(GTK_WINDOW(s->window));
}

static void
print_usage(void)
{
	g_print("uso: surf [-c ARQUIVO] [url]\n"
	        "  sem url: abre a pagina inicial (%s)\n"
	        "  -c, --config ARQUIVO  arquivo de config (padrao %s)\n"
	        "  -v, --version         versao\n"
	        "  -h, --help            esta ajuda\n"
	        "\nAtalhos:\n"
	        "  Ctrl+L  focar a barra de endereco   Ctrl+R  recarregar\n"
	        "  Alt+Left / Alt+Right  voltar / avancar\n"
	        "  Alt+Home  pagina inicial            F11  tela cheia\n"
	        "  Ctrl++ / Ctrl+-  zoom               Ctrl+0  zoom padrao\n"
	        "  Ctrl+Q  fechar\n",
	        SURF_DEFAULT_HOMEPAGE, SURF_CONFIG_PATH);
}

int
main(int argc, char **argv)
{
	const char *config_path = SURF_CONFIG_PATH;
	const char *url = NULL;
	for (int i = 1; i < argc; i++) {
		if (!strcmp(argv[i], "-v") || !strcmp(argv[i], "--version")) {
			g_print("%s\n", SURF_VERSION);
			return 0;
		}
		if (!strcmp(argv[i], "-h") || !strcmp(argv[i], "--help")) {
			print_usage();
			return 0;
		}
		if ((!strcmp(argv[i], "-c") || !strcmp(argv[i], "--config")) &&
		    i + 1 < argc) {
			config_path = argv[++i];
			continue;
		}
		if (argv[i][0] == '-') {
			g_printerr("surf: opcao desconhecida: %s\n", argv[i]);
			return 1;
		}
		if (!url)
			url = argv[i];
	}

	surf_cfg.homepage = g_strdup(SURF_DEFAULT_HOMEPAGE);
	surf_cfg.search_url = g_strdup(SURF_DEFAULT_SEARCH);
	surf_cfg.zoom = SURF_DEFAULT_ZOOM;
	load_config(&surf_cfg, config_path);

	char *start = normalize_uri(&surf_cfg, url);

	GtkApplication *app = gtk_application_new("org.orra.surf",
	                                          G_APPLICATION_DEFAULT_FLAGS);
	g_signal_connect(app, "activate", G_CALLBACK(on_activate), start);
	/* Args ja parseados acima: o GApplication nao precisa ve-los
	 * (evita ele tratar a URL como arquivo a abrir). */
	char *run_argv[] = { argv[0], NULL };
	int status = g_application_run(G_APPLICATION(app), 1, run_argv);
	g_object_unref(app);
	g_free(start);
	g_free(surf_cfg.homepage);
	g_free(surf_cfg.search_url);
	return status;
}
