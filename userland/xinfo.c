// xinfo — diagnostico X11 p/ o ORRA: lista a arvore de janelas do
// servidor X (:0) e verifica se ha um WM (openbox) gerenciando.
// Uso: rodar no shell ovsb apos `xstart` (comando `xinfo`).
// Saida vai p/ stdout (serial) e um marcador p/ stderr (fd 2).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <X11/Xlib.h>
#include <X11/Xatom.h>

// Handler de erro X que engole (o default do Xlib imprime e sai com
// exit(1) — a sonda SubstructureRedirect PRECISA falhar com BadAccess
// quando o openbox e o WM, sem matar o programa).
int xinfo_err_handler(Display *dpy, XErrorEvent *ev) {
    (void)dpy;
    fprintf(stderr, "xinfo: erro X (engolido): code=%d req=%d minor=%d\n",
            ev->error_code, ev->request_code, ev->minor_code);
    return 0;
}

static int g_max_depth = -1; // -1 = sem limite; "xinfo top" = so raiz + nivel 1

static void print_tree(Display *dpy, Window w, int depth) {
    Window root, parent, *children = NULL;
    unsigned int nchildren = 0;
    char *name = NULL;
    XWindowAttributes attr;

    if (!XQueryTree(dpy, w, &root, &parent, &children, &nchildren)) {
        printf("xinfo: XQueryTree falhou p/ 0x%lx\n", w);
        return;
    }
    XFetchName(dpy, w, &name);
    if (XGetWindowAttributes(dpy, w, &attr)) {
        printf("xinfo: %*s win=0x%lx name='%s' x=%d y=%d w=%d h=%d map=%s override=%d\n",
               depth * 2, "", w, name ? name : "",
               attr.x, attr.y, attr.width, attr.height,
               attr.map_state == IsViewable ? "viewable" :
               attr.map_state == IsUnmapped ? "unmapped" : "unviewable",
               attr.override_redirect);
    } else {
        printf("xinfo: %*s win=0x%lx name='%s' (sem attrs)\n",
               depth * 2, "", w, name ? name : "");
    }
    if (name) XFree(name);
    if (g_max_depth >= 0 && depth >= g_max_depth) {
        if (children) XFree(children);
        return;
    }
    for (unsigned int i = 0; i < nchildren; i++)
        print_tree(dpy, children[i], depth + 1);
    if (children) XFree(children);
}

int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "top"))
        g_max_depth = 1;
    // stdout sem buffer: o serial nao e tty e a saida ficaria presa
    // no buffer se o programa travar no meio do XOpenDisplay.
    setvbuf(stdout, NULL, _IONBF, 0);
    fprintf(stderr, "xinfo: passo 1 (antes XOpenDisplay)\n");
    Display *dpy = XOpenDisplay(NULL);
    fprintf(stderr, "xinfo: passo 2 (depois XOpenDisplay dpy=%p)\n", (void *)dpy);
    if (!dpy) {
        printf("xinfo: FALHOU XOpenDisplay (DISPLAY=%s)\n",
               getenv("DISPLAY") ? getenv("DISPLAY") : "(null)");
        fflush(stdout);
        return 1;
    }
    printf("xinfo: display ok vendor='%s' proto=%d.%d\n",
           ServerVendor(dpy), ProtocolVersion(dpy), ProtocolRevision(dpy));
    // Handler de erro p/ o programa todo (Fase 2 item 10): sem ele,
    // um BadWindow no WM_CHECK (o openbox morreu e a janela de
    // suporte 0x20000e nao existe mais, mas a propriedade na raiz
    // continua apontando p/ ela — Ghost WM) mata o xinfo com o
    // handler default do Xlib (exit 1) antes da arvore.
    XSetErrorHandler(xinfo_err_handler);
    fprintf(stderr, "xinfo: passo 3 (display ok, antes QueryTree)\n");
    Window root = DefaultRootWindow(dpy);
    printf("xinfo: root=0x%lx %dx%d\n", root,
           DisplayWidth(dpy, 0), DisplayHeight(dpy, 0));

    // WM check: _NET_SUPPORTING_WM_CHECK na raiz.
    Atom wmcheck = XInternAtom(dpy, "_NET_SUPPORTING_WM_CHECK", False);
    Atom actual = None;
    int format = 0;
    unsigned long nitems = 0, after = 0;
    unsigned char *prop = NULL;
    if (XGetWindowProperty(dpy, root, wmcheck, 0, 1, False, XA_WINDOW,
                           &actual, &format, &nitems, &after, &prop) == Success
        && prop && nitems == 1) {
        Window wmwin = *(Window *)prop;
        char *wmname = NULL;
        XFetchName(dpy, wmwin, &wmname);
        printf("xinfo: WM_CHECK win=0x%lx nome='%s' -> OPENBOX VIVO\n",
               wmwin, wmname ? wmname : "");
        if (wmname) XFree(wmname);
        XFree(prop);
    } else {
        printf("xinfo: WM_CHECK ausente -> NENHUM WM RODANDO\n");
    }

    // Mascara de eventos da raiz: all_event_masks mostra se ALGUM
    // cliente selecionou SubstructureRedirect (o WM) — so leitura.
    {
        XWindowAttributes ra;
        if (XGetWindowAttributes(dpy, root, &ra)) {
            printf("xinfo: root all_event_masks=0x%lx your_event_mask=0x%lx (SubstructureRedirect=0x%lx)\n",
                   ra.all_event_masks, ra.your_event_mask,
                   (unsigned long)SubstructureRedirectMask);
        }
    }
    // Sonda: tentar selecionar SubstructureRedirect na raiz. Se o
    // openbox ja tem, o X devolve BadAccess (prova que ele E o WM e
    // o problema esta na entrega de eventos); se aceita, o openbox
    // NUNCA virou WM. Handler que engole o erro (o default do Xlib
    // imprime e da exit(1) — mataria o xinfo antes da arvore).
    // O handler ja esta instalado p/ o programa todo (acima).
    {
        XSelectInput(dpy, root, SubstructureRedirectMask | SubstructureNotifyMask);
        XSync(dpy, False);
        printf("xinfo: sonda SubstructureRedirect feita (BadAccess esperado se o openbox for o WM)\n");
    }
    // Foco: janela ativa (_NET_ACTIVE_WINDOW) e foco do X.
    {
        Atom act = XInternAtom(dpy, "_NET_ACTIVE_WINDOW", False);
        Atom actual2 = None;
        int fmt2 = 0;
        unsigned long n2 = 0, after2 = 0;
        unsigned char *p2 = NULL;
        if (XGetWindowProperty(dpy, root, act, 0, 1, False, XA_WINDOW,
                               &actual2, &fmt2, &n2, &after2, &p2) == Success
            && p2 && n2 == 1) {
            printf("xinfo: _NET_ACTIVE_WINDOW=0x%lx\n", *(Window *)p2);
            XFree(p2);
        } else {
            printf("xinfo: _NET_ACTIVE_WINDOW ausente\n");
        }
        Window focus = None;
        int revert = 0;
        XGetInputFocus(dpy, &focus, &revert);
        printf("xinfo: XGetInputFocus=0x%lx revert=%d\n", focus, revert);
    }

    // Lista de clientes (_NET_CLIENT_LIST).
    Atom clist = XInternAtom(dpy, "_NET_CLIENT_LIST", False);
    prop = NULL;
    if (XGetWindowProperty(dpy, root, clist, 0, 64, False, XA_WINDOW,
                           &actual, &format, &nitems, &after, &prop) == Success
        && prop) {
        printf("xinfo: _NET_CLIENT_LIST n=%lu:", nitems);
        for (unsigned long i = 0; i < nitems; i++)
            printf(" 0x%lx", ((Window *)prop)[i]);
        printf("\n");
        XFree(prop);
    } else {
        printf("xinfo: _NET_CLIENT_LIST ausente\n");
    }

    print_tree(dpy, root, 0);
    fprintf(stderr, "xinfo: passo 4 (fim QueryTree)\n");

    // Sonda do timestamp: o openbox trava em next_time(), esperando
    // um PropertyNotify com timestamp != 0. Se o servidor X mandar
    // time=0 (relogio do kernel retorna 0), o find_timestamp dele
    // nunca casa e ele fica bloqueado em XNextEvent p/ sempre.
    {
        Window w = XCreateSimpleWindow(dpy, root, 0, 0, 10, 10, 0, 0, 0);
        XSelectInput(dpy, w, PropertyChangeMask);
        XChangeProperty(dpy, w, XA_WM_NAME, XA_STRING, 8, PropModeReplace,
                        (unsigned char *)"x", 1);
        XFlush(dpy);
        // espera ate 3 s pelo evento (select no fd do X)
        int xfd = ConnectionNumber(dpy);
        // drena eventos ate achar o PropertyNotify (type 28); o
        // CreateNotify (16) da criacao da janela vem antes na fila.
        unsigned long ptime = 0;
        int got_prop = 0;
        for (int tries = 0; tries < 5 && !got_prop; tries++) {
            fd_set rfds;
            FD_ZERO(&rfds);
            FD_SET(xfd, &rfds);
            struct timeval tv = {3, 0};
            int r = select(xfd + 1, &rfds, NULL, NULL, &tv);
            if (r <= 0) break;
            while (XPending(dpy) > 0 && !got_prop) {
                XEvent e;
                XNextEvent(dpy, &e);
                printf("xinfo: sonda-timestamp evento type=%d\n", e.type);
                if (e.type == PropertyNotify) {
                    ptime = (unsigned long)e.xproperty.time;
                    got_prop = 1;
                }
            }
        }
        if (got_prop)
            printf("xinfo: sonda-timestamp PropertyNotify time=%lu (0 = servidor sem relogio)\n", ptime);
        else
            printf("xinfo: sonda-timestamp SEM PropertyNotify em 15 s\n");
        XDestroyWindow(dpy, w);
    }
    printf("xinfo: OK\n");
    fflush(stdout);
    XCloseDisplay(dpy);
    return 0;
}
