/* statx.c — compatibilidade musl antigo (toolchain musl.cc, pre-1.2.3).
 *
 * O musl do toolchain NÃO tem o wrapper statx() (adicionado no musl
 * 1.2.3), mas o libgio-2.0.a do Alpine (glib 2.80.5, compilado contra
 * musl 1.2.5) referencia statx() — sem isso, qualquer programa que
 * linke gio (gdk-pixbuf, libsoup, ...) falha no link com
 * "undefined reference to `statx'".
 *
 * O KERNEL ORRA JÁ implementa o syscall statx (332 -> do_statx em
 * kernel/src/compat/linux/syscalls.rs:8127), então basta o wrapper via
 * syscall() cru. O struct statx é o layout ABI-estável do kernel
 * (256 bytes, linux/stat.h) — definido aqui porque o sys/stat.h do
 * toolchain antigo não o tem.
 *
 * Uso: compilado p/ statx.o e injetado na cópia do libgio-2.0.a do
 * sysroot (ver userland/webkit-libs/06-compat.sh) — assim todo
 * consumidor do gio já puxa o statx automaticamente, sem flag extra
 * no link do Kit.
 */
#include <sys/syscall.h>
#include <unistd.h>
#include <stdint.h>

#ifndef SYS_statx
#define SYS_statx 332
#endif

struct orra_statx_timestamp {
    int64_t sec;
    uint32_t nsec;
    int32_t __reserved;
};

struct orra_statx {
    uint32_t stx_mask;
    uint32_t stx_blksize;
    uint64_t stx_attributes;
    uint32_t stx_nlink;
    uint32_t stx_uid;
    uint32_t stx_gid;
    uint16_t stx_mode;
    uint16_t __spare0[1];
    uint64_t stx_ino;
    uint64_t stx_size;
    uint64_t stx_blocks;
    uint64_t stx_attributes_mask;
    struct orra_statx_timestamp stx_atime;
    struct orra_statx_timestamp stx_btime;
    struct orra_statx_timestamp stx_ctime;
    struct orra_statx_timestamp stx_mtime;
    uint32_t stx_rdev_major;
    uint32_t stx_rdev_minor;
    uint32_t stx_dev_major;
    uint32_t stx_dev_minor;
    uint64_t stx_mnt_id;
    uint32_t stx_dio_mem_align;
    uint32_t stx_dio_offset_align;
    uint64_t __spare3[12];
};

int statx(int dirfd, const char *path, int flags, unsigned int mask, void *buf)
{
    return (int)syscall(SYS_statx, dirfd, path, flags, mask, buf);
}
