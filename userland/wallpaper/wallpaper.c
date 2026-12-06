// OvsbOS ORRA - Wallpaper PNG (stb_image) sobre /dev/fb0.
//
// ELF Linux x86-64 estatico (musl), compilado fora como o Xfbdev:
//   $MUSL_CC -static -no-pie -O2 -o userland/build/wallpaper userland/wallpaper/wallpaper.c
//
// O Redondo NAO tinha PNG (verificado 2026-12-04: o compositor desenhava
// cor solida via fill_rect; o ORRA tambem nao tinha decodificador). Este
// programa traz o PNG: stb_image.h (dominio publico/MIT, single-header)
// decodifica PNG (8/16-bit, paleta, RGB/RGBA, interlaced, tRNS) e tambem
// JPEG/BMP/GIF de brinde. O blit vai para /dev/fb0 via mmap + ioctl
// FBIOPAN_DISPLAY (0x4606).
//
// Uso no shell do ORRA:
//   ovsb# wallpaper /wallpaper.png            (ajusta a tela, mantendo proporcao)
//   ovsb# wallpaper /wallpaper.png fill       (preenche cortando as bordas)
//   ovsb# wallpaper /wallpaper.png stretch    (esticar p/ 1280x800)
//
// Sem /dev/fb0 (ex.: rodando no host Linux), decodifica e imprime as
// informacoes da imagem (dry-run) — util para testar o decode sem o ORRA.

#define STB_IMAGE_IMPLEMENTATION
#include "stb_image.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/mman.h>
#include <sys/ioctl.h>

#define FBIOGET_VSCREENINFO 0x4600
#define FBIOGET_FSCREENINFO 0x4602
#define FBIOPAN_DISPLAY     0x4606

struct fb_var_screeninfo {
    uint32_t xres, yres, xres_virtual, yres_virtual;
    uint32_t xoffset, yoffset, bits_per_pixel, grayscale;
    uint32_t red_off, red_len, red_msb;
    uint32_t green_off, green_len, green_msb;
    uint32_t blue_off, blue_len, blue_msb;
    uint32_t transp_off, transp_len, transp_msb;
    uint32_t nonstd, activate, height, width, accel_flags;
    uint32_t pixclock, left_margin, right_margin, upper_margin, lower_margin;
    uint32_t hsync_len, vsync_len, sync, vmode, rotate, colorspace;
    uint32_t reserved[4];
};

int main(int argc, char **argv) {
    const char *path = argc > 1 ? argv[1] : "/wallpaper.png";
    const char *mode = argc > 2 ? argv[2] : "fit"; // fit | fill | stretch
    int w = 0, h = 0, comp = 0;
    // Forca 4 canais (RGBA8) na saida, qualquer que seja o PNG de entrada.
    unsigned char *img = stbi_load(path, &w, &h, &comp, 4);
    if (!img) {
        printf("wallpaper: nao decodificou %s (%s)\n", path, stbi_failure_reason());
        return 1;
    }
    printf("wallpaper: %s -> %dx%d, canais originais %d, modo %s\n", path, w, h, comp, mode);

    int fb_fd = open("/dev/fb0", O_RDWR);
    if (fb_fd < 0) {
        printf("wallpaper: sem /dev/fb0 (dry-run, decode ok)\n");
        stbi_image_free(img);
        return 0;
    }
    struct fb_var_screeninfo vi;
    memset(&vi, 0, sizeof(vi));
    if (ioctl(fb_fd, FBIOGET_VSCREENINFO, &vi) < 0 || vi.xres == 0 || vi.bits_per_pixel != 32) {
        printf("wallpaper: fb invalido\n");
        return 1;
    }
    uint32_t fw = vi.xres, fh = vi.yres;
    size_t fb_size = (size_t)fw * fh * 4;
    /* Item 7 do roadmap: o mmap de /dev/fb0 devolve a base da pagina
       (como o Linux); o fb real comeca em (smem_start % 4096) bytes
       depois — ler o smem_start no fix screeninfo (0x4602, u64 @16). */
    unsigned long long fb_off = 0;
    {
        static unsigned char fixinfo[80];
        memset(fixinfo, 0, sizeof(fixinfo));
        if (ioctl(fb_fd, FBIOGET_FSCREENINFO, fixinfo) == 0)
            fb_off = *(unsigned long long *)(fixinfo + 16) & 0xFFF;
    }
    uint32_t *fb = mmap(NULL, fb_size, PROT_READ | PROT_WRITE, MAP_SHARED, fb_fd, 0);
    if (fb == MAP_FAILED) { printf("wallpaper: mmap fb falhou\n"); return 1; }
    fb = (uint32_t *)((unsigned char *)fb + fb_off);

    // Geometria: fit (cabe inteiro, letterbox), fill (cobre, corta),
    // stretch (esticar p/ tela cheia). Mapeamento inverso: para cada
    // pixel de destino, calcula o pixel de origem correspondente.
    int is_stretch = strcmp(mode, "stretch") == 0;
    double sx = (double)fw / w, sy = (double)fh / h;
    double scale = is_stretch ? 0.0
        : (strcmp(mode, "fill") == 0 ? (sx > sy ? sx : sy) : (sx < sy ? sx : sy));
    int dw = is_stretch ? (int)fw : (int)(w * scale + 0.5);
    int dh = is_stretch ? (int)fh : (int)(h * scale + 0.5);
    int ox = (int)((fw - (uint32_t)dw) / 2);
    int oy = (int)((fh - (uint32_t)dh) / 2);
    // Fundo preto (letterbox).
    for (uint32_t i = 0; i < fw * fh; i++) fb[i] = 0xFF000000u;
    for (int dy = 0; dy < dh; dy++) {
        int dst_y = oy + dy;
        if (dst_y < 0 || dst_y >= (int)fh) continue;
        int src_y = is_stretch ? (int)((double)dy * h / dh) : (int)((double)dy / scale);
        if (src_y < 0) src_y = 0;
        if (src_y >= h) src_y = h - 1;
        for (int dx = 0; dx < dw; dx++) {
            int dst_x = ox + dx;
            if (dst_x < 0 || dst_x >= (int)fw) continue;
            int src_x = is_stretch ? (int)((double)dx * w / dw) : (int)((double)dx / scale);
            if (src_x < 0) src_x = 0;
            if (src_x >= w) src_x = w - 1;
            const unsigned char *p = img + ((size_t)src_y * w + src_x) * 4;
            // RGBA -> B8G8R8A8.
            fb[(size_t)dst_y * fw + dst_x] =
                0xFF000000u | ((uint32_t)p[0] << 16) | ((uint32_t)p[1] << 8) | p[2];
        }
    }
    stbi_image_free(img);
    ioctl(fb_fd, FBIOPAN_DISPLAY, 0);
    printf("wallpaper: ok, %ux%u na tela\n", fw, fh);
    return 0;
}
