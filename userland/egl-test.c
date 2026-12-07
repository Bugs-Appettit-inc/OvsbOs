// egl-test.c — cliente EGL/GLES2 minimo p/ validar o Mesa virgl no ORRA (Fase 7).
//
// EGL surfaceless (sem X): pbuffer 256x256, clear vermelho, glReadPixels
// e confere os pixels. Imprime o renderer (deve conter "virgl").
//
// Build: musl estatico com as libs do Mesa (ver userland/Makefile,
// alvo egl-test.elf). Nao usa libdrm direto — so EGL + GLES2.
// Base 0x02900000.
//
// Saida: 0 = OK (pixels vermelhos + renderer virgl); 1 = falha
// (imprime o passo + erro EGL/GL); 3 = sem virgl (eglInitialize falhou).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/mman.h>
#include <sys/ioctl.h>

#define FBIOGET_VSCREENINFO 0x4600
#define FBIOGET_FSCREENINFO 0x4602
#define FBIOPAN_DISPLAY 0x4606
// ATENCAO: o 0x4600 na ABI Linux e FBIOGET_VSCREENINFO (160 bytes),
// NAO o FB_INFO do ORRA nativo (24 bytes, so p/ int 0x80). Usar o
// struct errado aqui corrompe a stack (o kernel escreve 160 bytes).

#include <xf86drm.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>

static void fail(int step, const char *what) {
    printf("egl-test: FAIL passo %d: %s (egl err 0x%x)\n", step, what,
           (unsigned)eglGetError());
    fflush(stdout);
    exit(1);
}

// Diagnostico da camada libdrm (passo 0): enumera o device antes do EGL.
static void drm_probe(void) {
    // Primeiro o /sys cru (sem libdrm): isola onde a enumeracao quebra.
    static const char *sysfiles[] = {
        "/sys/dev/char/226:0/device/uevent",
        "/sys/dev/char/226:0/device/vendor",
        "/sys/dev/char/226:0/device/device",
        "/sys/dev/char/226:0/device/subsystem_vendor",
        "/sys/dev/char/226:0/device/subsystem_device",
        "/sys/dev/char/226:0/device/revision",
    };
    for (int i = 0; i < 6; i++) {
        int sfd = open(sysfiles[i], O_RDONLY);
        if (sfd < 0) {
            printf("egl-test: sys open %s -> -1\n", sysfiles[i]);
            continue;
        }
        char b[64];
        int n = read(sfd, b, sizeof(b) - 1);
        if (n < 0)
            n = 0;
        b[n] = 0;
        printf("egl-test: sys %s -> [%s]\n", sysfiles[i], b);
        close(sfd);
    }
    char linkbuf[64];
    int lr = readlink("/bin/sh", linkbuf, sizeof(linkbuf) - 1);
    if (lr < 0)
        printf("egl-test: sys readlink /bin/sh -> -1 errno=%d\n", errno);
    else {
        linkbuf[lr] = 0;
        printf("egl-test: sys readlink /bin/sh -> [%s]\n", linkbuf);
    }
    lr = readlink("/sys/dev/char/226:0/device/subsystem", linkbuf,
                  sizeof(linkbuf) - 1);
    if (lr < 0)
        printf("egl-test: sys readlink subsystem -> -1 errno=%d\n", errno);
    else {
        linkbuf[lr] = 0;
        printf("egl-test: sys readlink subsystem -> [%s]\n", linkbuf);
    }
    char rp[256];
    if (realpath("/sys/dev/char/226:0/device", rp))
        printf("egl-test: sys realpath device -> [%s]\n", rp);
    else
        printf("egl-test: sys realpath device -> NULL\n");
    fflush(stdout);

    int fd = open("/dev/dri/card0", O_RDWR);
    printf("egl-test: open card0 -> %d\n", fd);
    if (fd < 0)
        return;
    drmVersionPtr v = drmGetVersion(fd);
    if (v) {
        printf("egl-test: drm version: %s %d.%d.%d\n", v->name,
               v->version_major, v->version_minor, v->version_patchlevel);
        drmFreeVersion(v);
    } else {
        printf("egl-test: drmGetVersion falhou\n");
    }
    drmDevicePtr devs[8];
    int n = drmGetDevices2(0, devs, 8);
    printf("egl-test: drmGetDevices2 -> %d\n", n);
    for (int i = 0; i < n && i < 8; i++) {
        printf("egl-test: dev %d: bustype=%d avail=0x%x primary=%s render=%s\n",
               i, devs[i]->bustype, devs[i]->available_nodes,
               devs[i]->nodes[DRM_NODE_PRIMARY],
               devs[i]->nodes[DRM_NODE_RENDER]);
        if (devs[i]->bustype == DRM_BUS_PCI && devs[i]->businfo.pci &&
            devs[i]->deviceinfo.pci)
            printf("egl-test: dev %d: pci %04x:%02x:%02x.%u vendor=0x%04x device=0x%04x\n",
                   i, devs[i]->businfo.pci->domain, devs[i]->businfo.pci->bus,
                   devs[i]->businfo.pci->dev, devs[i]->businfo.pci->func,
                   devs[i]->deviceinfo.pci->vendor_id,
                   devs[i]->deviceinfo.pci->device_id);
        drmFreeDevice(&devs[i]);
    }
    drmDevicePtr d2 = NULL;
    int r = drmGetDevice2(fd, 0, &d2);
    printf("egl-test: drmGetDevice2 -> %d\n", r);
    if (r == 0 && d2) {
        printf("egl-test: device2: bustype=%d avail=0x%x primary=%s\n",
               d2->bustype, d2->available_nodes, d2->nodes[DRM_NODE_PRIMARY]);
        drmFreeDevice(&d2);
    }
    close(fd);
    fflush(stdout);
}

int main(void) {
    // Logs de debug do Mesa/libdrm (o EGL so avisa "failed to create
    // screen" por padrao; com estes, o loader imprime o passo que falha).
    setenv("EGL_LOG_LEVEL", "debug", 1);
    setenv("LIBGL_DEBUG", "verbose", 1);
    // Desabilita o shader disk cache do Mesa: o disk_cache_create
    // trava no ORRA (em diagnostico) e o cache nao e necessario p/
    // validar a renderizacao acelerada.
    setenv("MESA_SHADER_CACHE_DISABLE", "1", 1);
    printf("egl-test: EGL surfaceless + virgl\n");
    fflush(stdout);
    drm_probe();

    // 1. Display surfaceless (sem X — o Xfbdev nao esta rodando aqui).
    EGLDisplay dpy = eglGetPlatformDisplay(EGL_PLATFORM_SURFACELESS_MESA,
                                            EGL_DEFAULT_DISPLAY, NULL);
    if (dpy == EGL_NO_DISPLAY)
        fail(1, "eglGetPlatformDisplay");
    if (!eglInitialize(dpy, NULL, NULL)) {
        printf("egl-test: host sem virgl (eglInitialize falhou)\n");
        fflush(stdout);
        return 3;
    }
    printf("egl-test: EGL %s\n", eglQueryString(dpy, EGL_VERSION));
    printf("egl-test: vendor %s\n", eglQueryString(dpy, EGL_VENDOR));
    fflush(stdout);

    // 2. Config RGBA8888 p/ pbuffer.
    static const EGLint cfg_attribs[] = {
        EGL_SURFACE_TYPE, EGL_PBUFFER_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT,
        EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8,
        EGL_NONE,
    };
    EGLConfig cfg;
    EGLint ncfg = 0;
    if (!eglChooseConfig(dpy, cfg_attribs, &cfg, 1, &ncfg) || ncfg < 1)
        fail(2, "eglChooseConfig");
    printf("egl-test: passo 2 ok (eglChooseConfig ncfg=%d)\n", (int)ncfg);
    fflush(stdout);

    // 3. Pbuffer 256x256.
    static const EGLint pb_attribs[] = {
        EGL_WIDTH, 256, EGL_HEIGHT, 256, EGL_NONE,
    };
    EGLSurface surf = eglCreatePbufferSurface(dpy, cfg, pb_attribs);
    if (surf == EGL_NO_SURFACE)
        fail(3, "eglCreatePbufferSurface");
    printf("egl-test: passo 3 ok (eglCreatePbufferSurface)\n");
    fflush(stdout);

    // 4. Contexto GLES2.
    static const EGLint ctx_attribs[] = {
        EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE,
    };
    EGLContext ctx = eglCreateContext(dpy, cfg, EGL_NO_CONTEXT, ctx_attribs);
    if (ctx == EGL_NO_CONTEXT)
        fail(4, "eglCreateContext");
    printf("egl-test: passo 4 ok (eglCreateContext)\n");
    fflush(stdout);
    if (!eglMakeCurrent(dpy, surf, surf, ctx))
        fail(5, "eglMakeCurrent");
    printf("egl-test: passo 5 ok (eglMakeCurrent)\n");
    fflush(stdout);

    // 5. Renderer (prova de aceleracao: deve ser o virgl).
    const char *renderer = (const char *)glGetString(GL_RENDERER);
    const char *version = (const char *)glGetString(GL_VERSION);
    printf("egl-test: GL renderer: %s\n", renderer ? renderer : "(null)");
    printf("egl-test: GL version: %s\n", version ? version : "(null)");
    fflush(stdout);
    if (!renderer || !strstr(renderer, "virgl"))
        fail(6, "renderer nao e virgl");

    // 6. Clear vermelho + readback.
    glClearColor(1.0f, 0.0f, 0.0f, 1.0f);
    glClear(GL_COLOR_BUFFER_BIT);
    GLenum glerr = glGetError();
    if (glerr != GL_NO_ERROR) {
        printf("egl-test: FAIL passo 7: glClear errou 0x%x\n", (unsigned)glerr);
        fflush(stdout);
        return 1;
    }
    static unsigned char px[256 * 256 * 4];
    glReadPixels(0, 0, 256, 256, GL_RGBA, GL_UNSIGNED_BYTE, px);
    glerr = glGetError();
    if (glerr != GL_NO_ERROR) {
        printf("egl-test: FAIL passo 8: glReadPixels errou 0x%x\n",
               (unsigned)glerr);
        fflush(stdout);
        return 1;
    }
    long bad = 0;
    printf("egl-test: px[0]=%02x %02x %02x %02x px[1]=%02x %02x %02x %02x px[mid]=%02x %02x %02x %02x px[last]=%02x %02x %02x %02x\n",
           px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7],
           px[128 * 256 * 4 + 128 * 4 + 0], px[128 * 256 * 4 + 128 * 4 + 1],
           px[128 * 256 * 4 + 128 * 4 + 2], px[128 * 256 * 4 + 128 * 4 + 3],
           px[65535 * 4 + 0], px[65535 * 4 + 1], px[65535 * 4 + 2], px[65535 * 4 + 3]);
    fflush(stdout);
    for (int i = 0; i < 256 * 256; i++) {
        if (px[i * 4 + 0] != 255 || px[i * 4 + 1] != 0 ||
            px[i * 4 + 2] != 0 || px[i * 4 + 3] != 255)
            bad++;
    }
    printf("egl-test: pixels fora do esperado: %ld / 65536\n", bad);
    fflush(stdout);
    if (bad != 0)
        fail(9, "pixels nao sao vermelho opaco");

    // 9. Triangulo verde sobre o fundo vermelho (prova de geometria +
    //    shaders, nao so clear). Vertices em NDC: base em y=-0.5,
    //    apice em (0, 0.5). O centro da tela (128,128) fica dentro do
    //    triangulo; o canto (0,0) fica fora.
    static const char *vs_src =
        "attribute vec2 pos;\n"
        "void main() { gl_Position = vec4(pos, 0.0, 1.0); }\n";
    static const char *fs_src =
        "precision mediump float;\n"
        "uniform vec4 color;\n"
        "void main() { gl_FragColor = color; }\n";
    GLuint vs = glCreateShader(GL_VERTEX_SHADER);
    glShaderSource(vs, 1, &vs_src, NULL);
    glCompileShader(vs);
    GLuint fs = glCreateShader(GL_FRAGMENT_SHADER);
    glShaderSource(fs, 1, &fs_src, NULL);
    glCompileShader(fs);
    GLuint prog = glCreateProgram();
    glAttachShader(prog, vs);
    glAttachShader(prog, fs);
    glLinkProgram(prog);
    GLint ok = 0;
    glGetProgramiv(prog, GL_LINK_STATUS, &ok);
    if (!ok) {
        printf("egl-test: FAIL passo 9: link do programa falhou\n");
        fflush(stdout);
        return 1;
    }
    glUseProgram(prog);
    GLint cloc = glGetUniformLocation(prog, "color");
    glUniform4f(cloc, 0.0f, 1.0f, 0.0f, 1.0f);
    static const float verts[] = { -0.5f, -0.5f, 0.5f, -0.5f, 0.0f, 0.5f };
    GLuint vbo = 0;
    glGenBuffers(1, &vbo);
    glBindBuffer(GL_ARRAY_BUFFER, vbo);
    glBufferData(GL_ARRAY_BUFFER, sizeof(verts), verts, GL_STATIC_DRAW);
    GLint aloc = glGetAttribLocation(prog, "pos");
    glEnableVertexAttribArray((GLuint)aloc);
    glVertexAttribPointer((GLuint)aloc, 2, GL_FLOAT, GL_FALSE, 0, 0);
    glClearColor(1.0f, 0.0f, 0.0f, 1.0f);
    glClear(GL_COLOR_BUFFER_BIT);
    glDrawArrays(GL_TRIANGLES, 0, 3);
    glerr = glGetError();
    if (glerr != GL_NO_ERROR) {
        printf("egl-test: FAIL passo 9: draw do triangulo errou 0x%x\n",
               (unsigned)glerr);
        fflush(stdout);
        return 1;
    }
    printf("egl-test: passo 9 ok (triangulo desenhado)\n");
    fflush(stdout);

    // 10. Readback do triangulo: centro verde, canto vermelho.
    glReadPixels(0, 0, 256, 256, GL_RGBA, GL_UNSIGNED_BYTE, px);
    glerr = glGetError();
    if (glerr != GL_NO_ERROR) {
        printf("egl-test: FAIL passo 10: glReadPixels errou 0x%x\n",
               (unsigned)glerr);
        fflush(stdout);
        return 1;
    }
    long green = 0, red = 0;
    for (int i = 0; i < 256 * 256; i++) {
        if (px[i * 4 + 0] == 0 && px[i * 4 + 1] == 255 &&
            px[i * 4 + 2] == 0 && px[i * 4 + 3] == 255)
            green++;
        else if (px[i * 4 + 0] == 255 && px[i * 4 + 1] == 0 &&
                 px[i * 4 + 2] == 0 && px[i * 4 + 3] == 255)
            red++;
    }
    unsigned char *c = &px[(128 * 256 + 128) * 4];
    unsigned char *k = &px[0];
    printf("egl-test: triangulo centro=%02x %02x %02x %02x canto=%02x %02x %02x %02x verdes=%ld vermelhos=%ld\n",
           c[0], c[1], c[2], c[3], k[0], k[1], k[2], k[3], green, red);
    fflush(stdout);
    // Area esperada: 0.5*1.0*1.0 NDC^2 de 4 NDC^2 = 8192 px (+-20%).
    if (!(c[1] == 255 && c[0] == 0 && k[0] == 255 && k[1] == 0) ||
        green < 6500 || green > 10000 || red < 50000) {
        printf("egl-test: FAIL passo 10: triangulo nao confere\n");
        fflush(stdout);
        return 1;
    }
    printf("egl-test: passo 10 ok (triangulo conferido)\n");
    fflush(stdout);

    // 11. Mostra o frame no display: copia o readback (256x256) p/ o
    // /dev/fb0 (u32 0xAARRGGBB), centralizado, e da flush via
    // FBIOPAN_DISPLAY. Prova visual: o dump do fb (tests/dbg-fb.py)
    // mostra o triangulo. Dimensoes via ABI Linux do fb (var/fix
    // screeninfo), nao via FB_INFO nativo do ORRA.
    int fbfd = open("/dev/fb0", O_RDWR);
    if (fbfd >= 0) {
        static unsigned char varinfo[160];
        static unsigned char fixinfo[80];
        memset(varinfo, 0, sizeof(varinfo));
        memset(fixinfo, 0, sizeof(fixinfo));
        unsigned int fw = 0, fh = 0, fpitch = 0, fsize = 0;
        if (ioctl(fbfd, FBIOGET_VSCREENINFO, varinfo) == 0) {
            fw = *(unsigned int *)(varinfo + 0);   // xres
            fh = *(unsigned int *)(varinfo + 4);   // yres
        }
        unsigned long long fsmem = 0;
        if (ioctl(fbfd, FBIOGET_FSCREENINFO, fixinfo) == 0) {
            fsmem = *(unsigned long long *)(fixinfo + 16); // smem_start
            fsize = *(unsigned int *)(fixinfo + 24); // smem_len
            fpitch = *(unsigned int *)(fixinfo + 48); // line_length
        }
        if (fw >= 256 && fh >= 256 && fpitch >= 256 * 4 && fsize > 0) {
            unsigned char *fb = (unsigned char *)mmap(NULL, fsize, PROT_READ | PROT_WRITE,
                                     MAP_SHARED, fbfd, 0);
            if (fb == MAP_FAILED) {
                // Fase 6 item 35: com o display reivindicado pelo X,
                // o mmap do fb0 e barrado com EBUSY — o passo 11 (a
                // copia do frame p/ o fb, prova VISUAL) e pulado. O
                // veredito nao depende dele: o triangulo continua
                // provado pelo readback do passo 10.
                printf("egl-test: passo 11 pulado (fb0 indisponivel — display reivindicado pelo X)\n");
                fflush(stdout);
            }
            if (fb != MAP_FAILED) {
                /* Item 7 do roadmap: o mmap devolve a base da pagina
                   (como o Linux); o fb real comeca em
                   (smem_start % 4096) bytes depois. */
                fb += (fsmem & 0xFFF);
                unsigned int ox = (fw - 256) / 2;
                unsigned int oy = (fh - 256) / 2;
                for (unsigned int y = 0; y < 256; y++) {
                    // glReadPixels: origem embaixo; fb: origem em cima.
                    unsigned char *src = &px[(255 - y) * 256 * 4];
                    unsigned int *dst = (unsigned int *)(fb + (oy + y) * fpitch) + ox;
                    for (unsigned int x = 0; x < 256; x++)
                        dst[x] = (0xFFu << 24) | ((unsigned int)src[x * 4 + 0] << 16) |
                                 ((unsigned int)src[x * 4 + 1] << 8) | src[x * 4 + 2];
                }
                ioctl(fbfd, FBIOPAN_DISPLAY, NULL);
                printf("egl-test: passo 11 ok (frame no fb %ux%u)\n", fw, fh);
                fflush(stdout);
            }
        }
        close(fbfd);
    }

    eglDestroySurface(dpy, surf);
    eglDestroyContext(dpy, ctx);
    eglTerminate(dpy);
    printf("egl-test OK\n");
    fflush(stdout);
    return 0;
}
