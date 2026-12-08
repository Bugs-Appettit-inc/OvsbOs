// OvsbOS ORRA - Emulador Game Boy (frontend Peanut-GB sobre /dev/fb0).
//
// ELF Linux x86-64 estatico (musl), compilado fora como o Xfbdev/BusyBox:
//   $MUSL_CC -static -no-pie -O2 -o userland/build/gb userland/gameboy/gb.c
// Roda no ORRA via compatibilidade Linux (§8) e e o TESTE da §8:
//   carregador ELF, open/read de arquivo (a ROM), mmap + ioctl de /dev/fb0,
//   read de /dev/input/event0 (teclado PS/2), brk/mmap anonimo do musl.
//
// Core: Peanut-GB (MIT, single-header, DMG) — sem SDL, sem audio, sem
// threads. O frontend implementa os callbacks do core e desenha o LCD
// 160x144 escalado 5x (800x720) no centro do fb 1280x800, paleta DMG.
//
// Uso:
//   gb /roms/dmg-acid2.gb        (teste de PPU, imagem estatica)
//   gb /roms/tobu.gb            (jogo, quando a ROM existir)
// O proprio `gb` despacha p/ o /bin/gbx (janela X) quando o display
// esta reivindicado pelo X (ver o ioctl FB_OWNER_QUERY em main, e o
// despacho do shell em shell/main.c) — o `gb` digitado no ash (o
// shell do console e do st) NAO passa pelo shell ovsb, entao o
// despacho tem que viver aqui p/ valer de verdade.
//
// Teclado (scancodes PS/2 set 1 em /dev/input/event0):
//   setas = direcional, Z = A, X = B, Enter = Start, Shift = Select,
//   Esc = sair.
//
// Limitacoes conhecidas (2026-12-04):
// - Sem audio: o ORRA nao tem dispositivo de som; o core roda mudo.
// - Sem relogio real: clock_gettime/nanosleep do kernel retornam 0, entao
//   o pacing e um busy-loop calibrado a mao (argumento `delay` = iteracoes
//   de spin por frame; padrao 2000000). Para dmg-acid2 (estatico) tanto faz.
// - O flush do display e feito por ioctl FBIOPAN_DISPLAY (0x4606) e pelo
//   flush periodico do kernel (main.rs) — sem ele o screendump nao atualiza.
//
// ROMs de teste (homebrew livre, nunca comercial):
// - dmg-acid2.gb (MIT, Matt Currie): teste de PPU, desenha um rosto.
// - Tobu Tobu Girl (MIT/CC BY 4.0, Tangram Games): jogo DMG.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/mman.h>
#include <sys/ioctl.h>
#include <sys/stat.h>

#include "peanut_gb.h"

// --- framebuffer (Linux fbdev) ---
#define FBIOGET_VSCREENINFO 0x4600
#define FBIOGET_FSCREENINFO 0x4602
#define FBIOPAN_DISPLAY     0x4606
// FB_OWNER_QUERY (ORRA-privado, correcao gb/gbx 2026-12-08): devolve
// o pid do dono do display no retorno do ioctl (0 = livre).
#define FB_OWNER_QUERY      0x460A

// fb_var_screeninfo (linux/fb.h): xres@0, yres@4, bits_per_pixel@24.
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

static uint32_t *g_fb = NULL;      // pixels do fb (B8G8R8A8, 32bpp)
static uint32_t g_fb_w = 0, g_fb_h = 0, g_fb_pitch = 0; // pitch em pixels
static int g_fb_fd = -1;

// Paleta DMG (verde classico), em B8G8R8A8: (A<<24)|(R<<16)|(G<<8)|B.
static const uint32_t PALETTE[4] = {
    0xFF9BBC0Fu, 0xFF8BAC0Fu, 0xFF306230u, 0xFF0F380Fu,
};

// Frame do LCD (indices de paleta 0..3), 160x144.
static uint8_t g_frame[160 * 144];
static struct gb_s g_gb;
static uint8_t *g_rom = NULL;
static uint32_t g_rom_size = 0;
static uint8_t g_cart_ram[128 * 1024]; // 128 KiB (max do MBC)

// --- callbacks do Peanut-GB ---
static uint8_t gb_rom_read(struct gb_s *gb, const uint_fast32_t addr) {
    (void)gb;
    if (addr < g_rom_size) return g_rom[addr];
    return 0xFF;
}
static uint8_t gb_cart_ram_read(struct gb_s *gb, const uint_fast32_t addr) {
    (void)gb;
    return g_cart_ram[addr & (sizeof(g_cart_ram) - 1)];
}
static void gb_cart_ram_write(struct gb_s *gb, const uint_fast32_t addr, const uint8_t val) {
    (void)gb;
    g_cart_ram[addr & (sizeof(g_cart_ram) - 1)] = val;
}
static void gb_error(struct gb_s *gb, const enum gb_error_e err, const uint16_t addr) {
    (void)gb;
    printf("gb: erro %d em 0x%04x\n", (int)err, addr);
}

// lcd_draw_line: o core entrega 160 indices de paleta da linha `line`.
static void lcd_draw_line(struct gb_s *gb, const uint8_t *pixels, const uint_fast8_t line) {
    (void)gb;
    if (line >= 144) return;
    memcpy(&g_frame[(size_t)line * 160], pixels, 160);
}

// --- blit 5x no fb ---
static void blit_frame(void) {
    if (!g_fb) return;
    const int scale = 5;
    const int ox = (int)((g_fb_w - 160u * scale) / 2);
    const int oy = (int)((g_fb_h - 144u * scale) / 2);
    // Fundo: cinza escuro ao redor da tela do GB.
    for (uint32_t y = 0; y < g_fb_h; y++)
        for (uint32_t x = 0; x < g_fb_w; x++)
            g_fb[(size_t)y * g_fb_pitch + x] = 0xFF202028u;
    for (int ly = 0; ly < 144; ly++) {
        for (int lx = 0; lx < 160; lx++) {
            uint32_t c = PALETTE[g_frame[ly * 160 + lx] & 3];
            for (int dy = 0; dy < scale; dy++)
                for (int dx = 0; dx < scale; dx++)
                    g_fb[(size_t)(oy + ly * scale + dy) * g_fb_pitch
                         + (ox + lx * scale + dx)] = c;
        }
    }
    // Publica o scanout no host (virtio-gpu: TRANSFER+FLUSH).
    if (g_fb_fd >= 0) ioctl(g_fb_fd, FBIOPAN_DISPLAY, 0);
}

// --- teclado: scancodes PS/2 set 1 de /dev/input/event0 ---
// joypad do Peanut-GB: bit 1 = NAO pressionado, 0 = pressionado
// (gb_reset poe 0xFF). JOYPAD_* sao os bits (ver peanut_gb.h).
static uint8_t g_joy = 0xFF;
static int g_quit = 0;

static void joy_set(uint8_t bit, int pressed) {
    if (pressed) g_joy &= (uint8_t)~bit;
    else g_joy |= bit;
}

static void poll_keyboard(int kbd_fd) {
    static int ext = 0; // 0xE0 pendente (setas)
    uint8_t buf[64];
    ssize_t n = read(kbd_fd, buf, sizeof(buf));
    if (n <= 0) return;
    for (ssize_t i = 0; i < n; i++) {
        uint8_t sc = buf[i];
        if (sc == 0xE0) { ext = 1; continue; }
        int pressed = (sc & 0x80) == 0;
        uint8_t code = sc & 0x7F;
        if (ext) {
            switch (code) {
            case 0x48: joy_set(JOYPAD_UP, pressed); break;
            case 0x50: joy_set(JOYPAD_DOWN, pressed); break;
            case 0x4B: joy_set(JOYPAD_LEFT, pressed); break;
            case 0x4D: joy_set(JOYPAD_RIGHT, pressed); break;
            }
            ext = 0;
            continue;
        }
        switch (code) {
        case 0x2C: joy_set(JOYPAD_A, pressed); break;      // Z
        case 0x2D: joy_set(JOYPAD_B, pressed); break;      // X
        case 0x1C: joy_set(JOYPAD_START, pressed); break;  // Enter
        case 0x2A: case 0x36: joy_set(JOYPAD_SELECT, pressed); break; // Shift
        case 0x01: if (pressed) g_quit = 1; break;         // Esc = sair
        }
    }
}

static void spin_delay(uint32_t iters) {
    for (volatile uint32_t i = 0; i < iters; i++) { }
}

int main(int argc, char **argv) {
    const char *rom_path = argc > 1 ? argv[1] : "/roms/dmg-acid2.gb";
    uint32_t delay = argc > 2 ? (uint32_t)strtoul(argv[2], NULL, 0) : 2000000u;
    printf("gb: ORRA Game Boy (Peanut-GB) - rom %s\n", rom_path);

    // --- despacho gb/gbx (correcao gb/gbx, 2026-12-08) ---
    // Com o display reivindicado pelo X, o /bin/gb em tela cheia
    // seria barrado pelo kernel no mmap (EBUSY) e nao desenharia
    // nada — foi o caso do usuario com o Pokemon Red. Pergunta ao
    // kernel quem e o dono do display (ioctl FB_OWNER_QUERY em
    // /dev/fb0): pid do X != 0 vira o /bin/gbx (janela X) com a
    // mesma ROM; 0 ou falha do ioctl (kernel antigo) segue no fb
    // (o comportamento antigo). O despacho tem que viver AQUI e nao
    // so no shell ovsb: o console e o st rodam o ash (/bin/sh), e o
    // `gb` digitado no ash executa o /bin/gb direto — o despacho do
    // shell nunca roda. O gbx precisa de DISPLAY=:0 no env (o ash
    // do console nao tem) — o execve monta um env novo com ele. Se
    // o execve falhar, volta e segue no fb.
    {
        int qfd = open("/dev/fb0", O_RDWR);
        long owner = -1;
        if (qfd >= 0) {
            owner = ioctl(qfd, FB_OWNER_QUERY, 0);
            close(qfd);
        }
        if (owner > 0) {
            extern char **environ;
            static char *new_envp[64];
            int n = 0;
            for (int i = 0; environ[i] && n < 62; i++) {
                if (strncmp(environ[i], "DISPLAY=", 8) == 0) continue;
                new_envp[n++] = environ[i];
            }
            new_envp[n++] = "DISPLAY=:0";
            new_envp[n] = NULL;
            char *xargv[] = { "/bin/gbx", (char *)rom_path, NULL };
            printf("gb: display reivindicado (dono pid=%ld), virando gbx\n", owner);
            execve("/bin/gbx", xargv, new_envp);
            printf("gb: execve /bin/gbx falhou, seguindo no fb\n");
        }
    }

    // --- carrega a ROM ---
    int fd = open(rom_path, O_RDONLY);
    if (fd < 0) { printf("gb: nao abriu %s\n", rom_path); return 1; }
    struct stat st;
    if (fstat(fd, &st) < 0 || st.st_size <= 0 || st.st_size > 8 * 1024 * 1024) {
        printf("gb: ROM invalida\n"); return 1;
    }
    g_rom_size = (uint32_t)st.st_size;
    g_rom = malloc(g_rom_size);
    if (!g_rom) { printf("gb: sem memoria p/ ROM\n"); return 1; }
    uint32_t got = 0;
    while (got < g_rom_size) {
        ssize_t r = read(fd, g_rom + got, g_rom_size - got);
        if (r <= 0) break;
        got += (uint32_t)r;
    }
    close(fd);
    if (got != g_rom_size) { printf("gb: ROM incompleta (%u/%u)\n", got, g_rom_size); return 1; }
    printf("gb: ROM %u bytes, titulo: %.16s\n", g_rom_size, (const char *)(g_rom + 0x134));

    // --- framebuffer ---
    g_fb_fd = open("/dev/fb0", O_RDWR);
    if (g_fb_fd < 0) { printf("gb: nao abriu /dev/fb0\n"); return 1; }
    struct fb_var_screeninfo vi;
    memset(&vi, 0, sizeof(vi));
    if (ioctl(g_fb_fd, FBIOGET_VSCREENINFO, &vi) < 0) {
        printf("gb: FBIOGET_VSCREENINFO falhou\n"); return 1;
    }
    g_fb_w = vi.xres; g_fb_h = vi.yres;
    if (g_fb_w == 0 || g_fb_h == 0 || vi.bits_per_pixel != 32) {
        printf("gb: fb %ux%u %ubpp nao suportado\n", g_fb_w, g_fb_h, vi.bits_per_pixel);
        return 1;
    }
    g_fb_pitch = g_fb_w; // pitch = width * 4 bytes (vesa.rs)
    size_t fb_size = (size_t)g_fb_w * g_fb_h * 4;
    /* Item 7 do roadmap: o mmap de /dev/fb0 devolve a base da pagina
       (como o Linux); o fb real comeca em (smem_start % 4096) bytes
       depois — ler o smem_start no fix screeninfo (0x4602, u64 @16). */
    unsigned long long fb_off = 0;
    {
        static unsigned char fixinfo[80];
        memset(fixinfo, 0, sizeof(fixinfo));
        if (ioctl(g_fb_fd, FBIOGET_FSCREENINFO, fixinfo) == 0)
            fb_off = *(unsigned long long *)(fixinfo + 16) & 0xFFF;
    }
    g_fb = mmap(NULL, fb_size, PROT_READ | PROT_WRITE, MAP_SHARED, g_fb_fd, 0);
    if (g_fb == MAP_FAILED) { printf("gb: mmap fb falhou\n"); return 1; }
    g_fb = (void *)((unsigned char *)g_fb + fb_off);
    printf("gb: fb %ux%u mmap ok\n", g_fb_w, g_fb_h);

    // --- teclado ---
    int kbd_fd = open("/dev/input/event0", O_RDONLY);
    if (kbd_fd < 0) printf("gb: aviso: sem /dev/input/event0 (sem input)\n");
    else printf("gb: teclado ok (setas/Z/X/Enter/Shift, Esc sai)\n");

    // --- core ---
    memset(g_cart_ram, 0, sizeof(g_cart_ram));
    enum gb_init_error_e err = gb_init(&g_gb, gb_rom_read, gb_cart_ram_read,
                                        gb_cart_ram_write, gb_error, NULL);
    if (err != GB_INIT_NO_ERROR) { printf("gb: gb_init falhou (%d)\n", (int)err); return 1; }
    g_gb.display.lcd_draw_line = lcd_draw_line;
    g_gb.direct.joypad = 0xFF;

    // --- loop principal ---
    uint64_t frames = 0;
    for (;;) {
        if (kbd_fd >= 0) poll_keyboard(kbd_fd);
        g_gb.direct.joypad = g_joy;
        gb_run_frame(&g_gb);
        blit_frame();
        frames++;
        if (frames % 600 == 0) printf("gb: %llu frames\n", (unsigned long long)frames);
        if (g_quit) { printf("gb: sair apos %llu frames\n", (unsigned long long)frames); break; }
        if (delay) spin_delay(delay);
    }
    return 0;
}
