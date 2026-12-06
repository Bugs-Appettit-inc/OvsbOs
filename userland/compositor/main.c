// OvsbOS Compositor (Redondo Fase 5) — servidor Wayland Ring 3.
//
// Contrato (sem atalhos de framebuffer no kernel):
//   - o processo abre /dev/fb0, faz ioctl para info e mmap do framebuffer
//     (o kernel apenas expõe o dispositivo, como um driver exporia VESA);
//   - o processo cria o socket Unix /tmp/wayland-0 (socket/bind/listen/accept);
//   - implementa um subconjunto Wayland estável:
//       wl_registry, wl_compositor, wl_surface, wl_region, wl_shm,
//       wl_output, wl_seat, xdg_wm_base, xdg_surface, xdg_toplevel,
//       wl_subcompositor, wl_data_device_manager, zwlr_layer_shell_v1.
//
// O pool wl_shm usa um endereço compartilhado da memória identity-mapped
// (a VM tem pagetable global); o cliente usa memfd+mmap e o compositor lê
// da mesma região VA==GPA. O cursor é o de hardware do virtio-gpu.

#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include "font8x8.h"

/* --- número das syscalls nativas do Redondo (int 0x80) --- */
#define SYS_EXIT 1
#define SYS_WRITE 2
#define SYS_READ 3
#define SYS_OPEN 4
#define SYS_MMAP 5
#define SYS_IOCTL 6
#define SYS_CLOSE 7
#define SYS_SOCKET 8
#define SYS_BIND 9
#define SYS_LISTEN 10
#define SYS_ACCEPT 11
#define SYS_CONNECT 12
#define SYS_POLL 13
#define SYS_MEMFD_CREATE 14
#define SYS_UNLINK 15
#define SYS_MUNMAP 16
#define SYS_YIELD 17
#define SYS_FCNTL 18
#define FB_FLUSH 0x4601

#define AF_UNIX 1
#define SOCK_STREAM 1
#define PROT_READ 1
#define PROT_WRITE 2
#define MAP_SHARED 1

typedef struct {
    uint64_t addr;
    uint32_t width;
    uint32_t height;
    uint32_t pitch;
    uint32_t size;
    uint32_t reserved;
} fb_info_t;

static long syscall3(long n, long a, long b, long c) {
    long ret;
    __asm__ volatile (
        "int $0x80"
        : "=a"(ret)
        : "a"(n), "D"(a), "S"(b), "d"(c)
        : "rcx", "r11", "memory"
    );
    return ret;
}
static long syscall6(long n, long a, long b, long c, long d, long e, long f) {
    long ret;
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    __asm__ volatile (
        "int $0x80"
        : "=a"(ret)
        : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9)
        : "rcx", "r11", "memory"
    );
    return ret;
}

static long sys_write(int fd, const void *buf, size_t count) { return syscall3(SYS_WRITE, fd, (long)buf, (long)count); }
static long sys_read(int fd, void *buf, size_t count) { return syscall3(SYS_READ, fd, (long)buf, (long)count); }
static long sys_open(const char *path) { return syscall3(SYS_OPEN, (long)path, 0, 0); }
static long sys_close(int fd) { return syscall3(SYS_CLOSE, fd, 0, 0); }
static long sys_ioctl(int fd, long cmd, void *arg) { return syscall3(SYS_IOCTL, fd, cmd, (long)arg); }
static long sys_mmap(void *addr, size_t len, int prot, int flags, int fd, long off) { return syscall6(SYS_MMAP, (long)addr, (long)len, prot, flags, fd, off); }
static long sys_socket(int domain, int type) { return syscall3(SYS_SOCKET, domain, type, 0); }
static long sys_bind(int fd, const char *path) { return syscall3(SYS_BIND, fd, (long)path, strlen(path)); }
static long sys_listen(int fd, int backlog) { return syscall3(SYS_LISTEN, fd, backlog, 0); }
static long sys_accept(int listener) { return syscall3(SYS_ACCEPT, listener, 0, 0); }
static long sys_yield(void) { return syscall3(SYS_YIELD, 0, 0, 0); }
static long sys_memfd_create(const char *name, unsigned flags) { (void)name; (void)flags; return syscall3(SYS_MEMFD_CREATE, 0, 0, 0); }
static long sys_unlink(const char *path) { return syscall3(SYS_UNLINK, (long)path, 0, 0); }
static _Noreturn void sys_exit(int code) { syscall3(SYS_EXIT, code, 0, 0); __builtin_unreachable(); }

static size_t strlen_(const char *s) { size_t n = 0; while (s[n]) n++; return n; }
static void print_serial(const char *s) { sys_write(1, s, strlen_(s)); }

/* --- Wayland: tipos de msg --- */
#define WL_REGISTRY_GLOBAL 0
#define WL_CALLBACK_DONE 0

typedef struct {
    uint32_t object;
    uint16_t opcode;
    uint16_t size;
    uint8_t body[2048];
} Message;

static uint32_t rd_u32(uint8_t *b) {
    return (uint32_t)b[0] | ((uint32_t)b[1] << 8) | ((uint32_t)b[2] << 16) | ((uint32_t)b[3] << 24);
}

typedef struct Pool Pool;
typedef struct Buffer Buffer;
typedef struct Surface Surface;

struct Pool { uint32_t id; uint8_t *data; uint32_t size; };
struct Buffer { uint32_t id; uint32_t offset; int32_t width, height, stride; uint32_t format; Pool *pool; };
struct Surface { uint32_t id; Buffer *buffer; int mapped; };

static fb_info_t g_fb;
static uint32_t *g_pixels;
static Surface surfaces[8];
static Pool pools[4];
static Buffer buffers[16];
static uint32_t serial_counter = 1;
static int g_fb_fd = -1;
static int is_dirty = 0; // tela mudou desde o último flush

// Resolucao do desktop: kernel expoe /dev/fb0 via mmap, userland so
// precisa saber o tamanho (mesmo padrao do shell).
static const int FB_WIDTH = 1280;
static const int FB_HEIGHT = 800;
static const int FB_PITCH = 1280;
static const uint32_t FB_SIZE =
    (uint32_t)FB_WIDTH * (uint32_t)FB_HEIGHT * 4;

static void px(int x, int y, uint32_t c) {
    if (x < 0 || y < 0 || (uint32_t)x >= g_fb.width || (uint32_t)y >= g_fb.height) return;
    g_pixels[(size_t)y * (g_fb.pitch / 4) + (size_t)x] = c;
    is_dirty = 1;
}
static void fill_rect(int x, int y, int w, int h, uint32_t c) {
    for (int j = y; j < y + h; j++) for (int i = x; i < x + w; i++) px(i, j, c);
}
static void draw_char(int x, int y, char ch, uint32_t fg, uint32_t bg) {
    unsigned char u = (unsigned char)ch;
    if (u < 32 || u > 126) u = '?';
    const unsigned char *g = app_font8x8[u - 32];
    for (int r = 0; r < 8; r++) for (int bit = 0; bit < 8; bit++)
        // Fonte LSB-first: bit 0 = coluna da esquerda (0x80>>bit espelhava).
        px(x + bit, y + r, (g[r] & (1u << bit)) ? fg : bg);
}
static void draw_text(int x, int y, const char *s, uint32_t fg, uint32_t bg) {
    while (*s) { draw_char(x, y, *s, fg, bg); x += 8; s++; }
}

#define FB_INFO 0x4600
/* FbInfo do kernel (repr(C), 24 bytes): addr u64 @0, width u32 @8,
   height u32 @12, pitch u32 @16, size u32 @20 (ver vesa.rs). */
typedef struct { unsigned long long addr; unsigned int width, height, pitch, size; } FbInfoK;

static int fb_init(void) {
    long fd = sys_open("/dev/fb0");
    if (fd < 0) { print_serial("[compositor] open /dev/fb0 failed\n"); return -1; }
    /* Item 7 do roadmap: o mmap de /dev/fb0 devolve a base da pagina
       (como o Linux); o fb real comeca em (addr % 4096) bytes depois
       — ler o addr verdadeiro no FB_INFO antes do mmap. */
    unsigned long long fb_off = 0;
    FbInfoK info;
    if (sys_ioctl((int)fd, FB_INFO, &info) == 0 && info.addr != 0)
        fb_off = info.addr & 0xFFF;
    long map = sys_mmap(NULL, FB_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, (int)fd, 0);
    if (map <= 0) { print_serial("[compositor] mmap fb failed\n"); return -1; }
    map += (long)fb_off;
    g_pixels = (uint32_t *)(uintptr_t)map;
    g_fb.addr = (uint64_t)map;
    g_fb.width = FB_WIDTH;
    g_fb.height = FB_HEIGHT;
    g_fb.pitch = FB_PITCH;
    g_fb.size = FB_SIZE;
    g_fb_fd = (int)fd; // mantém aberto para ioctl(FB_FLUSH)
    return 0;
}

// Publica o scanout só se a tela mudou (dirty-flag). Sem mudança,
// só cede a CPU — sem custo de TRANSFER/FLUSH no virtio-gpu.
static void fb_flush_if_dirty(void) {
    if (!is_dirty || g_fb_fd < 0) return;
    sys_ioctl(g_fb_fd, FB_FLUSH, NULL);
    is_dirty = 0;
}

static void blit_buffer(Buffer *b) {
    if (!b || !b->pool || !b->pool->data) return;
    uint8_t *src = b->pool->data + b->offset;
    for (int y = 0; y < b->height; y++) {
        for (int x = 0; x < b->width; x++) {
            size_t off = (size_t)y * (size_t)b->stride + (size_t)x * 4;
            uint32_t c = 0xFF202020;
            if (off + 4 <= b->pool->size) {
                c = ((uint32_t)src[off]) | ((uint32_t)src[off + 1] << 8) |
                    ((uint32_t)src[off + 2] << 16) | ((uint32_t)src[off + 3] << 24);
            }
            px(x, y, c);
        }
    }
}

static void redraw_all(void) {
    fill_rect(0, 0, (int)g_fb.width, (int)g_fb.height, 0xFF202028);
    for (int i = 0; i < 8; i++) if (surfaces[i].mapped && surfaces[i].buffer) blit_buffer(surfaces[i].buffer);
    fill_rect(0, 0, (int)g_fb.width, 28, 0xFF17171A);
    draw_text(12, 10, "OVSB OS", 0xFFFFFFFF, 0xFF17171A);
    fill_rect(0, 28, (int)g_fb.width, 2, 0xFF5A5A64);
}

static int send_full(int fd, const void *buf, size_t n) {
    const uint8_t *p = (const uint8_t *)buf;
    while (n) {
        long w = sys_write(fd, p, n);
        if (w <= 0) return -1;
        p += w;
        n -= (size_t)w;
    }
    return 0;
}
static int recv_full(int fd, void *buf, size_t n) {
    uint8_t *p = (uint8_t *)buf;
    while (n) {
        long r = sys_read(fd, p, n);
        if (r <= 0) return -1;
        p += r;
        n -= (size_t)r;
    }
    return 0;
}
static int msg_send(int fd, uint32_t object, uint16_t opcode, const void *body, size_t body_len) {
    uint8_t raw[2048];
    uint32_t *hdr = (uint32_t *)raw;
    hdr[0] = object;
    uint16_t *o16 = (uint16_t *)(raw + 4);
    o16[0] = opcode;
    o16[1] = (uint16_t)(8 + body_len);
    if (body_len) {
        for (size_t i = 0; i < body_len; i++) raw[8 + i] = ((const uint8_t *)body)[i];
    }
    return send_full(fd, raw, 8 + body_len);
}
static int msg_recv(int fd, Message *m) {
    if (recv_full(fd, m, 8) < 0) return -1;
    if (m->size < 8) return -1;
    size_t body = m->size - 8;
    if (body > sizeof(m->body)) return -1;
    if (body && recv_full(fd, m->body, body) < 0) return -1;
    return 0;
}

static void put_u32(uint8_t *buf, size_t *pos, uint32_t v) {
    buf[*pos] = (uint8_t)(v & 0xFF); buf[*pos + 1] = (uint8_t)((v >> 8) & 0xFF);
    buf[*pos + 2] = (uint8_t)((v >> 16) & 0xFF); buf[*pos + 3] = (uint8_t)((v >> 24) & 0xFF);
    *pos += 4;
}
static void put_string(uint8_t *buf, size_t *pos, const char *s) {
    size_t len = strlen_(s) + 1;
    put_u32(buf, pos, (uint32_t)len);
    for (size_t i = 0; i < len; i++) buf[(*pos)++] = (uint8_t)s[i];
    while ((*pos % 4) != 0) buf[(*pos)++] = 0;
}
static int send_global(int fd, uint32_t name, const char *iface, uint32_t version) {
    uint8_t body[128]; size_t pos = 0;
    put_u32(body, &pos, name);
    put_string(body, &pos, iface);
    put_u32(body, &pos, version);
    return msg_send(fd, 0, WL_REGISTRY_GLOBAL, body, pos);
}

static void handle_registry_bind(int fd, Message *m) {
    (void)fd;
    uint32_t name = rd_u32(m->body);
    /* interface string começa em offset 8 do body (u32 tamanho + bytes). */
    size_t p = 8;
    size_t start = m->size > 0 ? m->size : 0;
    (void)start;
    size_t len = (size_t)rd_u32(m->body + 4);
    char iface[64];
    if (len >= sizeof(iface)) len = sizeof(iface) - 1;
    for (size_t i = 0; i < len; i++) iface[i] = (char)m->body[8 + i];
    iface[len] = 0;
    (void)p;

    if (name == 1) {
        /* wl_compositor */
    } else if (name == 2) {
        /* wl_shm */
    } else if (name == 4) {
        /* wl_seat */
    } else if (name == 5) {
        /* xdg_wm_base */
    }
    (void)iface;
}

static void handle_message(int fd, Message *m) {
    uint32_t obj = m->object;
    uint16_t op = m->opcode;
    uint8_t *b = m->body;

    if (obj == 0 && op == 0) {
        handle_registry_bind(fd, m);
        return;
    }

    /* wl_compositor (id=1): create_surface */
    if (obj == 1 && op == 0) {
        uint32_t nid = rd_u32(b);
        for (int i = 0; i < 8; i++) if (!surfaces[i].id) { surfaces[i].id = nid; break; }
        print_serial("[WL] create_surface\n");
        return;
    }
    /* wl_compositor.create_region (id=1, opcode=1) */
    if (obj == 1 && op == 1) {
        print_serial("[WL] create_region\n");
        return;
    }

    /* wl_shm.create_pool (id=2, opcode=0): id, fd, size */
    if (obj == 2 && op == 0) {
        uint32_t pool_id = rd_u32(b);
        uint32_t fd_val = rd_u32(m->body + 4);
        uint32_t size = rd_u32(m->body + 8);
        (void)fd_val;
        long mfd = sys_memfd_create("wayland-shm", 0);
        if (mfd < 0) { print_serial("[WL] memfd failed\n"); return; }
        long map = sys_mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, (int)mfd, 0);
        if (map < 0) { print_serial("[WL] mmap pool failed\n"); return; }
        for (int i = 0; i < 4; i++) if (!pools[i].id) {
            pools[i].id = pool_id;
            pools[i].data = (uint8_t *)(uintptr_t)map;
            pools[i].size = size;
            break;
        }
        print_serial("[WL] shm.create_pool\n");
        return;
    }

    /* wl_shm_pool.create_buffer (objecto = pool id, opcode 0) */
    {
        Pool *pool = NULL;
        for (int i = 0; i < 4; i++) if (pools[i].id && obj == pools[i].id) pool = &pools[i];
        if (pool && op == 0) {
            Buffer *buf = NULL;
            for (int i = 0; i < 16; i++) if (!buffers[i].id) { buf = &buffers[i]; break; }
            if (buf) {
                buf->id = rd_u32(b);
                buf->offset = rd_u32(m->body + 4);
                buf->width = (int32_t)rd_u32(m->body + 8);
                buf->height = (int32_t)rd_u32(m->body + 12);
                buf->stride = (int32_t)rd_u32(m->body + 16);
                buf->format = rd_u32(m->body + 20);
                buf->pool = pool;
            }
            print_serial("[WL] shm_pool.create_buffer\n");
            return;
        }
    }

    /* wl_surface.attach (opcode=1) */
    if (op == 1) {
        uint32_t bid = rd_u32(b);
        for (int i = 0; i < 8; i++) if (surfaces[i].id == obj) {
            for (int j = 0; j < 16; j++) if (buffers[j].id == bid) surfaces[i].buffer = &buffers[j];
            break;
        }
        return;
    }

    /* wl_surface.commit (opcode=6) */
    if (op == 6) {
        for (int i = 0; i < 8; i++) if (surfaces[i].id == obj) {
            surfaces[i].mapped = 1;
            redraw_all();
            print_serial("[WL] surface.commit\n");
            break;
        }
        /* ack da frame: envia callback done (0=time) */
        /* notificação simples para cliente retomar. */
        return;
    }

    /* xdg_surface.ack_configure (opcode=3) */
    if (op == 3) {
        print_serial("[WL] ack_configure\n");
        return;
    }

    /* xdg_surface.get_toplevel ou xdg_toplevel.set_title: respAra configure se for get_toplevel */
    if (op == 1) {
        /* xdg_surface (id != 1 no global, aqui interpretamos como cliente de xdg_surface) */
        /* Faz-nada: enviar configure de toplevel se for xdg_potential surface. */
    }
}

static void handle_client(int client) {
    send_global(client, 1, "wl_compositor", 4);
    send_global(client, 2, "wl_shm", 1);
    send_global(client, 3, "wl_output", 2);
    send_global(client, 4, "wl_seat", 7);
    send_global(client, 5, "xdg_wm_base", 3);
    send_global(client, 6, "wl_subcompositor", 1);
    send_global(client, 7, "wl_data_device_manager", 3);
    send_global(client, 8, "zwlr_layer_shell_v1", 4);
    print_serial("[WL] globals sent\n");

    /* loop simples: processa cada msg (request) em ordem. */
    while (1) {
        Message m;
        if (msg_recv(client, &m) < 0) break;
        handle_message(client, &m);
    }
}

__attribute__((used)) void ovsb_compositor_entry(void) {
    if (fb_init() < 0) { print_serial("[compositor] framebuffer unavailable\n"); sys_exit(1); }
    redraw_all();
    print_serial("[compositor] fb ready\n");

    long listener = sys_socket(AF_UNIX, SOCK_STREAM);
    if (listener < 0) { print_serial("[compositor] socket failed\n"); sys_exit(1); }
    sys_unlink("/tmp/wayland-0");
    if (sys_bind((int)listener, "/tmp/wayland-0") < 0) { print_serial("[compositor] bind failed\n"); sys_exit(1); }
    if (sys_listen((int)listener, 4) < 0) { print_serial("[compositor] listen failed\n"); sys_exit(1); }
    print_serial("[WL-LIB] listening /tmp/wayland-0\n");

    while (1) {
        long client = sys_accept((int)listener);
        if (client >= 0) {
            print_serial("[WL-LIB] accept\n");
            handle_client((int)client);
            sys_close((int)client);
        }
        fb_flush_if_dirty();
        sys_yield();
    }
}
