// i915test.c — teste do driver i915 (HD 2500, Fase 12 passos 1-4)
// no ORRA. ELF estatico, -nostdlib, syscalls Linux via `syscall`,
// sem libdrm e sem Mesa: valida o lado do kernel em isolamento.
// Passos: open -> VERSION tem que ser "i915" -> GETPARAM CHIPSET_ID
// == 0x0152 -> GET_APERTURE (>= 128 MB) -> GEM_CREATE 1 MB ->
// GEM_MMAP_OFFSET -> mmap -> escreve padrao -> le de volta ->
// GEM_CLOSE -> "i915test OK".
// Saida: 0 = OK; 1 = falha (imprime passo + errno); 3 = sem i915
// (VERSION nao e "i915") — esperado no QEMU (sem 8086:0152).
// Base 0x30200000.
static long sys6(long num, long a1, long a2, long a3, long a4, long a5,
                 long a6) {
    long r;
    __asm__ volatile("syscall"
                     : "=a"(r)
                     : "a"(num), "D"(a1), "S"(a2), "d"(a3), "r"(a4), "r"(a5),
                       "r"(a6)
                     : "rcx", "r11", "memory");
    return r;
}
static long sys3(long num, long a1, long a2, long a3) {
    return sys6(num, a1, a2, a3, 0, 0, 0);
}
static long sys1(long num, long a1) {
    return sys6(num, a1, 0, 0, 0, 0, 0);
}

static void put(const char *s) {
    unsigned long n = 0;
    while (s[n])
        n++;
    sys3(1, 1, (long)s, (long)n);
}
static void put_num(long v) {
    char buf[24];
    int i = 0;
    unsigned long u;
    if (v < 0) {
        put("-");
        u = (unsigned long)(-v);
    } else {
        u = (unsigned long)v;
    }
    if (u == 0) {
        put("0");
        return;
    }
    while (u > 0) {
        buf[i++] = (char)('0' + (u % 10));
        u /= 10;
    }
    while (i > 0)
        sys3(1, 1, (long)&buf[--i], 1);
}
static void fail(int step, long e) {
    put("i915test FAIL step ");
    put_num(step);
    put(" errno=");
    put_num(e);
    put("\n");
    sys1(231, 1);
    __builtin_unreachable();
}

// Ioctls DRM (linux/drm.h; numeros i915 do header UAPI do Mesa
// 25.2.8 — include/drm-uapi/i915_drm.h; o kernel despacha so pelo
// byte baixo, mas o _IOC completo e o do Linux).
#define DRM_IOCTL_VERSION 0xC0406400UL
#define DRM_IOCTL_GEM_CLOSE 0x40086409UL
#define DRM_IOCTL_I915_GETPARAM 0xC0106446UL
#define DRM_IOCTL_I915_GEM_CREATE 0xC010645BUL
#define DRM_IOCTL_I915_GEM_MMAP_OFFSET 0xC0186464UL
#define DRM_IOCTL_I915_GEM_GET_APERTURE 0x80106463UL

// Parametros GETPARAM (i915_drm.h).
#define I915_PARAM_CHIPSET_ID 4

__attribute__((used)) void _start(void) {
    static char namebuf[32];
    // drm_version (64 bytes)
    static long ver[8];
    // drm_i915_getparam (16 bytes): param s32 @0, value int* @8
    static long gp[2];
    static unsigned int gp_val;
    // drm_i915_gem_get_aperture (16 bytes)
    static unsigned long aper[2];
    // drm_i915_gem_create (16 bytes): size u64 @0, handle u32 @8
    static long gc[2];
    // drm_i915_gem_mmap_offset (24 bytes): handle u32 @0, offset
    // u64 @8, flags u64 @16
    static long mo[3];
    long r;
    int fd;
    unsigned int handle;
    unsigned char *ptr;

    // 1. open("/dev/dri/card0", O_RDWR)
    r = sys6(257, -100, (long)"/dev/dri/card0", 2, 0, 0, 0);
    if (r < 0)
        fail(1, r);
    fd = (int)r;

    // 2. VERSION: name tem que ser "i915" (senao nao ha i915 —
    // esperado no QEMU, onde o no e o virtio-gpu).
    for (int i = 0; i < 8; i++)
        ver[i] = 0;
    ver[2] = 32; // name_len (offset 16)
    ver[3] = (long)namebuf; // name (offset 24)
    r = sys3(16, fd, (long)DRM_IOCTL_VERSION, (long)ver);
    if (r < 0)
        fail(2, r);
    if (namebuf[0] != 'i' || namebuf[1] != '9' || namebuf[2] != '1' ||
        namebuf[3] != '5') {
        put("i915test: sem i915 (VERSION=");
        put(namebuf);
        put(", esperado no QEMU)\n");
        sys1(231, 3);
        __builtin_unreachable();
    }

    // 3. GETPARAM CHIPSET_ID == 0x0152 (HD 2500)
    gp[0] = I915_PARAM_CHIPSET_ID;
    gp[1] = (long)&gp_val;
    gp_val = 0;
    r = sys3(16, fd, (long)DRM_IOCTL_I915_GETPARAM, (long)gp);
    if (r < 0)
        fail(3, r);
    if (gp_val != 0x0152)
        fail(3, -100);

    // 4. GET_APERTURE: >= 128 MB (a HD 2500 tem 256 MB)
    aper[0] = 0;
    aper[1] = 0;
    r = sys3(16, fd, (long)DRM_IOCTL_I915_GEM_GET_APERTURE, (long)aper);
    if (r < 0)
        fail(4, r);
    if (aper[0] < 128UL * 1024 * 1024)
        fail(4, -101);

    // 5. GEM_CREATE 1 MB
    gc[0] = 1024 * 1024;
    gc[1] = 0;
    r = sys3(16, fd, (long)DRM_IOCTL_I915_GEM_CREATE, (long)gc);
    if (r < 0)
        fail(5, r);
    handle = (unsigned int)gc[1];
    if (handle == 0)
        fail(5, -102);
    if ((unsigned long)gc[0] != 1024UL * 1024)
        fail(5, -103);

    // 6. GEM_MMAP_OFFSET + mmap SHARED + escreve o padrao e le de
    // volta (prova que o backing do GEM e mapeavel e coerente).
    mo[0] = handle;
    mo[1] = 0;
    mo[2] = 0;
    r = sys3(16, fd, (long)DRM_IOCTL_I915_GEM_MMAP_OFFSET, (long)mo);
    if (r < 0)
        fail(6, r);
    if (mo[1] == 0)
        fail(6, -104);
    r = sys6(9, 0, (long)(1024 * 1024), 3, 1, fd, mo[1]);
    if (r <= 0)
        fail(6, r);
    ptr = (unsigned char *)r;
    ((unsigned int *)ptr)[0] = 0xDEADBEEFU;
    ((unsigned int *)ptr)[1] = 0x12345678U;
    ((unsigned int *)ptr)[255] = 0xA5A5A5A5U;
    if (((unsigned int *)ptr)[0] != 0xDEADBEEFU ||
        ((unsigned int *)ptr)[1] != 0x12345678U ||
        ((unsigned int *)ptr)[255] != 0xA5A5A5A5U)
        fail(6, -105);

    // 7. GEM_CLOSE + close + OK
    {
        unsigned int cl[2];
        cl[0] = handle;
        cl[1] = 0;
        r = sys3(16, fd, (long)DRM_IOCTL_GEM_CLOSE, (long)cl);
        if (r < 0)
            fail(7, r);
    }
    sys1(3, fd);
    put("i915test OK\n");
    sys1(231, 0);
    __builtin_unreachable();
}
