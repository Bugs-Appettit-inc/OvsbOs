// OvsbOS ORRA - pkg, gerenciador de pacotes (Fase 8 item 22).
//
// O que o usuario pediu ("dar curl e instalar um pacote"):
//   pkg install <nome|url|arquivo>  baixa do repositorio e instala
//   pkg remove <nome>               desinstala (apaga os arquivos)
//   pkg list                        pacotes instalados
//   pkg search <texto>              busca no INDEX do repositorio
//   pkg files <nome>                arquivos de um pacote instalado
//   pkg repo [url]                  mostra/troca o repositorio
//
// Formato do pacote `.orra` (decisao deste item, ver PROGRESS.md):
// tar ustar SEM compressao (sem gzip no ORRA ainda), primeira
// entrada `PKGINFO` (texto: name=, version=, desc=) e as demais
// com caminhos relativos a /home (ex.: `bin/hello`,
// `share/hello.txt`). O instalador grava o banco em
// /home/etc/pkgdb/<nome> (nome/versao + um caminho instalado por
// linha) — e o `remove` apaga exatamente esses arquivos.
//
// Onde instala: /home (ext2 gravavel no disco virtio-blk; o
// initramfs e so-leitura). O `pkg` monta /dev/vda em /home sozinho
// se ainda nao estiver montado (EBUSY = ja montado, ok). Binarios
// vao p/ /home/bin — o PATH do desktop (xstart/init/shell) inclui
// /home/bin, entao o programa instalado roda pelo nome.
//
// Repositorio: um servidor HTTP simples com `INDEX` (uma linha por
// pacote: `nome versao arquivo tamanho`) + os `.orra`. URL padrao:
// http://10.0.2.2:18081/repo/ (o host do QEMU slirp, porta do
// harness — o usuario serve o repo no proprio PC). Troca com
// `pkg repo <url>` (persiste em /home/etc/pkg-repo) ou pela
// variavel ORRA_REPO. Sem HTTPS (sem TLS — https:// e rejeitado).
// Sem dependencias transitivas (o INDEX nao as descreve —
// limitacao honesta, ver PROGRESS.md, item 22).
//
// Download: apps/http_get.h (mesmo cliente do `curl`).
// Ferramenta de host p/ montar pacotes: tools/mkpkg.py.
//
// Base 0x35A00000 (livre: curl 0x35800000, pkgtest 0x35C00000).
// Compilado como o mixer (ver userland/Makefile).

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
#include <fcntl.h>
#include <errno.h>
#include <dirent.h>
#include <sys/stat.h>
#include <sys/mount.h>

#include "http_get.h"

#define PKG_HOME "/home"
#define PKG_BIN "/home/bin"
#define PKG_DB_DIR "/home/etc/pkgdb"
#define PKG_CACHE_DIR "/home/.pkg-cache"
#define PKG_REPO_FILE "/home/etc/pkg-repo"
#define PKG_REPO_TMP "/tmp/pkg-repo"
#define PKG_DEFAULT_REPO "http://10.0.2.2:18081/repo/"
#define PKG_MAX_PATH 512
#define PKG_MAX_FILES 512

static char g_repo[ORRA_HTTP_MAX_URL];

// --- /home ---

// Garante /home montado (ext2) + diretorios do pkg. Devolve 0 ou -1.
static int ensure_home(void) {
    if (mount("/dev/vda", "/home", "ext2", 0, NULL) != 0 &&
        errno != EBUSY) {
        fprintf(stderr,
            "pkg: nao montei /home (/dev/vda): %s\n", strerror(errno));
        return -1;
    }
    mkdir("/home/etc", 0755);
    mkdir(PKG_DB_DIR, 0755);
    mkdir(PKG_BIN, 0755);
    mkdir(PKG_CACHE_DIR, 0755);
    return 0;
}

// --- repositorio ---

// URL do repo (com '/' no fim): ORRA_REPO, /home/etc/pkg-repo,
// /tmp/pkg-repo, ou o padrao. Devolve ponteiro estatico.
static const char *repo_url(void) {
    const char *e = getenv("ORRA_REPO");
    const char *src = NULL;
    static char filebuf[ORRA_HTTP_MAX_URL];
    if (e && e[0]) {
        src = e;
    } else {
        FILE *f = fopen(PKG_REPO_FILE, "r");
        if (!f) f = fopen(PKG_REPO_TMP, "r");
        if (f) {
            if (fgets(filebuf, sizeof(filebuf), f)) {
                char *nl = strchr(filebuf, '\n');
                if (nl) *nl = 0;
                if (filebuf[0]) src = filebuf;
            }
            fclose(f);
        }
        if (!src) src = PKG_DEFAULT_REPO;
    }
    snprintf(g_repo, sizeof(g_repo), "%s", src);
    size_t n = strlen(g_repo);
    if (n > 0 && g_repo[n - 1] != '/' && n + 1 < sizeof(g_repo)) {
        g_repo[n] = '/';
        g_repo[n + 1] = 0;
    }
    return g_repo;
}

// Baixa uma URL p/ um arquivo. Devolve 0 (HTTP 200) ou -1.
static int download(const char *url, const char *outpath) {
    int fd = open(outpath, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) {
        fprintf(stderr, "pkg: nao abro %s (%s)\n", outpath,
                strerror(errno));
        return -1;
    }
    int code = 0;
    long bytes = 0;
    int r = orra_http_get_to_fd(url, fd, &code, &bytes);
    close(fd);
    if (r != 0) {
        fprintf(stderr, "pkg: download falhou %s\n", url);
        unlink(outpath);
        return -1;
    }
    if (code != 200) {
        fprintf(stderr, "pkg: HTTP %d p/ %s\n", code, url);
        unlink(outpath);
        return -1;
    }
    return 0;
}

// --- tar ustar ---

struct tar_hdr {
    char name[100];
    char mode[8];
    char uid[8];
    char gid[8];
    char size[12];
    char mtime[12];
    char chksum[8];
    char typeflag;
    char linkname[100];
    char magic[6];
    char version[2];
    char uname[32];
    char gname[32];
    char devmajor[8];
    char devminor[8];
    char prefix[155];
    char pad[12];
};

static long tar_octal(const char *s, int n) {
    long v = 0;
    int i = 0;
    while (i < n && (s[i] == ' ' || s[i] == 0)) i++;
    while (i < n && s[i] >= '0' && s[i] <= '7') {
        v = v * 8 + (s[i] - '0');
        i++;
    }
    return v;
}

static int read_exact(int fd, char *buf, long n) {
    long done = 0;
    while (done < n) {
        long m = read(fd, buf + done, (size_t)(n - done));
        if (m <= 0) return -1;
        done += m;
    }
    return 0;
}

static int write_all(int fd, const char *buf, long n) {
    long done = 0;
    while (done < n) {
        long m = write(fd, buf + done, (size_t)(n - done));
        if (m <= 0) return -1;
        done += m;
    }
    return 0;
}

// Caminho seguro p/ instalar: relativo, sem ".." nem '/'
// inicial. Devolve 1 ou 0.
static int path_ok(const char *name) {
    if (!name[0] || name[0] == '/') return 0;
    if (strcmp(name, "..") == 0) return 0;
    if (strncmp(name, "../", 3) == 0) return 0;
    if (strstr(name, "/../")) return 0;
    size_t n = strlen(name);
    if (n >= 3 && strcmp(name + n - 3, "/..") == 0) return 0;
    return 1;
}

// Cria os diretorios pais de `path` ("/home/bin/hello" -> cria
// /home/bin). Ignora EEXIST. Devolve 0 ou -1.
static int mkdir_parents(const char *path) {
    char buf[PKG_MAX_PATH];
    snprintf(buf, sizeof(buf), "%s", path);
    for (char *p = buf + 1; *p; p++) {
        if (*p == '/') {
            *p = 0;
            if (mkdir(buf, 0755) != 0 && errno != EEXIST) return -1;
            *p = '/';
        }
    }
    return 0;
}

// Le o PKGINFO (conteudo, NUL-terminado) em `out`. Devolve 0 ou -1.
static int pkginfo_field(const char *info, const char *key,
                         char *out, size_t outsz) {
    size_t klen = strlen(key);
    const char *p = info;
    while (*p) {
        if (strncmp(p, key, klen) == 0 && p[klen] == '=') {
            const char *v = p + klen + 1;
            const char *eol = strchr(v, '\n');
            size_t n = eol ? (size_t)(eol - v) : strlen(v);
            if (n >= outsz) n = outsz - 1;
            memcpy(out, v, n);
            out[n] = 0;
            return 0;
        }
        const char *eol = strchr(p, '\n');
        if (!eol) break;
        p = eol + 1;
    }
    return -1;
}

// --- banco de pacotes ---

// Grava /home/etc/pkgdb/<name>: name=/version= + arquivos.
static int db_write(const char *name, const char *version,
                    char files[][PKG_MAX_PATH], int nfiles) {
    char path[PKG_MAX_PATH];
    snprintf(path, sizeof(path), "%s/%s", PKG_DB_DIR, name);
    FILE *f = fopen(path, "w");
    if (!f) return -1;
    fprintf(f, "name=%s\nversion=%s\n", name, version);
    for (int i = 0; i < nfiles; i++) fprintf(f, "%s\n", files[i]);
    fclose(f);
    return 0;
}

// Le o db de `name`: versao em `version` + arquivos em `files`.
// Devolve o nº de arquivos, ou -1 (nao instalado).
static int db_read(const char *name, char *version, size_t vsz,
                   char files[][PKG_MAX_PATH], int maxfiles) {
    char path[PKG_MAX_PATH];
    snprintf(path, sizeof(path), "%s/%s", PKG_DB_DIR, name);
    FILE *f = fopen(path, "r");
    if (!f) return -1;
    char line[PKG_MAX_PATH];
    version[0] = 0;
    int n = 0;
    while (fgets(line, sizeof(line), f)) {
        char *nl = strchr(line, '\n');
        if (nl) *nl = 0;
        if (strncmp(line, "version=", 8) == 0) {
            snprintf(version, vsz, "%s", line + 8);
        } else if (line[0] == '/') {
            if (n < maxfiles) snprintf(files[n++], PKG_MAX_PATH, "%s", line);
        }
    }
    fclose(f);
    return n;
}

// --- instalacao ---

// Extrai um .orra em /home. Devolve 0 ou -1 (imprime o motivo).
static int install_file(const char *orrapath) {
    int fd = open(orrapath, O_RDONLY);
    if (fd < 0) {
        fprintf(stderr, "pkg: nao abro %s (%s)\n", orrapath,
                strerror(errno));
        return -1;
    }
    char name[128] = "";
    char version[64] = "";
    char files[PKG_MAX_FILES][PKG_MAX_PATH];
    int nfiles = 0;
    int first = 1;
    char hdrbuf[512];
    char chunk[8192];
    for (;;) {
        if (read_exact(fd, hdrbuf, 512) != 0) {
            fprintf(stderr, "pkg: tar truncado\n");
            close(fd);
            return -1;
        }
        struct tar_hdr *h = (struct tar_hdr *)hdrbuf;
        if (h->name[0] == 0) break; // fim do tar (bloco zero)
        char entry[PKG_MAX_PATH];
        if (h->prefix[0]) {
            snprintf(entry, sizeof(entry), "%s/%s", h->prefix, h->name);
        } else {
            snprintf(entry, sizeof(entry), "%s", h->name);
        }
        long size = tar_octal(h->size, 12);
        long mode = tar_octal(h->mode, 8);
        if (size < 0 || size > (256L * 1024 * 1024)) {
            fprintf(stderr, "pkg: tamanho invalido em %s\n", entry);
            close(fd);
            return -1;
        }
        long pad = (512 - (size % 512)) % 512;
        if (first) {
            first = 0;
            if (strcmp(entry, "PKGINFO") != 0) {
                fprintf(stderr,
                    "pkg: pacote sem PKGINFO (primeira entrada: %s)\n",
                    entry);
                close(fd);
                return -1;
            }
            if (size >= 2048) {
                fprintf(stderr, "pkg: PKGINFO grande demais\n");
                close(fd);
                return -1;
            }
            char info[2048];
            if (read_exact(fd, info, size) != 0) {
                close(fd);
                return -1;
            }
            info[size] = 0;
            if (pkginfo_field(info, "name", name, sizeof(name)) != 0 ||
                pkginfo_field(info, "version", version,
                              sizeof(version)) != 0) {
                fprintf(stderr,
                    "pkg: PKGINFO sem name= ou version=\n");
                close(fd);
                return -1;
            }
            if (lseek(fd, pad, SEEK_CUR) < 0) { close(fd); return -1; }
            continue;
        }
        if (!path_ok(entry)) {
            fprintf(stderr, "pkg: caminho inseguro no pacote: %s\n",
                    entry);
            close(fd);
            return -1;
        }
        if (h->typeflag == '5') { // diretorio
            char dir[PKG_MAX_PATH];
            snprintf(dir, sizeof(dir), "%s/%s", PKG_HOME, entry);
            mkdir_parents(dir);
            mkdir(dir, 0755);
            continue;
        }
        if (h->typeflag != '0' && h->typeflag != 0) {
            // link/simbolico/outro: pula o conteudo.
            if (lseek(fd, size + pad, SEEK_CUR) < 0) {
                close(fd);
                return -1;
            }
            continue;
        }
        char dst[PKG_MAX_PATH];
        snprintf(dst, sizeof(dst), "%s/%s", PKG_HOME, entry);
        if (mkdir_parents(dst) != 0) {
            fprintf(stderr, "pkg: nao crio diretorio p/ %s\n", dst);
            close(fd);
            return -1;
        }
        // Binario em bin/ (ou sbin/) sempre executavel — o tar
        // de um pacote montado a mao pode vir com modo 0644.
        if (mode <= 0) mode = 0644;
        if (strncmp(entry, "bin/", 4) == 0 ||
            strncmp(entry, "sbin/", 5) == 0)
            mode = 0755;
        int out = open(dst, O_WRONLY | O_CREAT | O_TRUNC, (mode_t)mode);
        if (out < 0) {
            fprintf(stderr, "pkg: nao escrevo %s (%s)\n", dst,
                    strerror(errno));
            close(fd);
            return -1;
        }
        long left = size;
        while (left > 0) {
            long want = left > (long)sizeof(chunk) ? (long)sizeof(chunk)
                                                   : left;
            if (read_exact(fd, chunk, want) != 0) {
                fprintf(stderr, "pkg: tar truncado em %s\n", entry);
                close(out);
                close(fd);
                return -1;
            }
            if (write_all(out, chunk, want) != 0) {
                fprintf(stderr, "pkg: falha escrevendo %s\n", dst);
                close(out);
                close(fd);
                return -1;
            }
            left -= want;
        }
        close(out);
        chmod(dst, (mode_t)mode);
        if (nfiles < PKG_MAX_FILES)
            snprintf(files[nfiles++], PKG_MAX_PATH, "%s", dst);
        if (lseek(fd, pad, SEEK_CUR) < 0) { close(fd); return -1; }
    }
    close(fd);
    if (!name[0]) {
        fprintf(stderr, "pkg: tar vazio\n");
        return -1;
    }
    if (db_write(name, version, files, nfiles) != 0) {
        fprintf(stderr, "pkg: nao gravo o banco de %s\n", name);
        return -1;
    }
    sync();
    printf("pkg: %s %s instalado (%d arquivos)\n", name, version,
           nfiles);
    return 0;
}

// Busca `name` no INDEX do repo. Preenche file/size. Devolve 0/-1.
static int index_find(const char *name, char *file, size_t fsz,
                      long *size_out) {
    const char *repo = repo_url();
    char url[ORRA_HTTP_MAX_URL];
    char idxpath[PKG_MAX_PATH];
    snprintf(url, sizeof(url), "%sINDEX", repo);
    snprintf(idxpath, sizeof(idxpath), "%s/INDEX", PKG_CACHE_DIR);
    if (download(url, idxpath) != 0) {
        fprintf(stderr, "pkg: nao baixei o INDEX de %s\n", repo);
        return -1;
    }
    FILE *f = fopen(idxpath, "r");
    if (!f) return -1;
    char line[PKG_MAX_PATH];
    int found = 0;
    while (fgets(line, sizeof(line), f)) {
        char n[128], v[64], fn[256];
        long sz = 0;
        if (sscanf(line, "%127s %63s %255s %ld", n, v, fn, &sz) != 4)
            continue;
        if (strcmp(n, name) == 0) {
            snprintf(file, fsz, "%s", fn);
            *size_out = sz;
            found = 1;
            break;
        }
    }
    fclose(f);
    if (!found)
        fprintf(stderr, "pkg: pacote '%s' nao encontrado no repositorio\n",
                name);
    return found ? 0 : -1;
}

static int cmd_install(const char *arg) {
    if (ensure_home() != 0) return 1;
    if (strncmp(arg, "http://", 7) == 0) {
        // URL direta p/ um .orra.
        const char *base = strrchr(arg, '/');
        char fname[256];
        snprintf(fname, sizeof(fname), "%s",
                 base && base[1] ? base + 1 : "pkg.orra");
        char cache[PKG_MAX_PATH];
        snprintf(cache, sizeof(cache), "%s/%s", PKG_CACHE_DIR, fname);
        if (download(arg, cache) != 0) return 1;
        int r = install_file(cache);
        unlink(cache);
        return r == 0 ? 0 : 1;
    }
    if (strchr(arg, '/')) {
        // Arquivo local.
        return install_file(arg) == 0 ? 0 : 1;
    }
    // Nome: via INDEX do repo.
    char file[256];
    long want = 0;
    if (index_find(arg, file, sizeof(file), &want) != 0) return 1;
    const char *repo = repo_url();
    char url[ORRA_HTTP_MAX_URL];
    char cache[PKG_MAX_PATH];
    snprintf(url, sizeof(url), "%s%s", repo, file);
    snprintf(cache, sizeof(cache), "%s/%s", PKG_CACHE_DIR, file);
    if (download(url, cache) != 0) return 1;
    struct stat st;
    if (stat(cache, &st) != 0 || st.st_size != want) {
        fprintf(stderr,
            "pkg: tamanho divergente: baixado %ld, INDEX diz %ld\n",
            st.st_size, want);
        unlink(cache);
        return 1;
    }
    int r = install_file(cache);
    unlink(cache);
    return r == 0 ? 0 : 1;
}

static int cmd_remove(const char *name) {
    if (ensure_home() != 0) return 1;
    char version[64];
    char files[PKG_MAX_FILES][PKG_MAX_PATH];
    int n = db_read(name, version, sizeof(version), files,
                    PKG_MAX_FILES);
    if (n < 0) {
        fprintf(stderr, "pkg: %s nao instalado\n", name);
        return 1;
    }
    for (int i = 0; i < n; i++) unlink(files[i]);
    // Remove os diretorios pais vazios (melhor esforco).
    for (int i = 0; i < n; i++) {
        char dir[PKG_MAX_PATH];
        snprintf(dir, sizeof(dir), "%s", files[i]);
        char *slash = strrchr(dir, '/');
        while (slash && slash > dir + 6) { // nao sobe alem de /home
            *slash = 0;
            if (rmdir(dir) != 0) break;
            slash = strrchr(dir, '/');
        }
    }
    char dbpath[PKG_MAX_PATH];
    snprintf(dbpath, sizeof(dbpath), "%s/%s", PKG_DB_DIR, name);
    unlink(dbpath);
    sync();
    printf("pkg: %s removido (%d arquivos)\n", name, n);
    return 0;
}

static int cmd_list(void) {
    if (ensure_home() != 0) return 1;
    DIR *d = opendir(PKG_DB_DIR);
    if (!d) {
        fprintf(stderr, "pkg: nao abro %s\n", PKG_DB_DIR);
        return 1;
    }
    int n = 0;
    struct dirent *e;
    while ((e = readdir(d)) != NULL) {
        if (e->d_name[0] == '.') continue;
        char version[64];
        char files[1][PKG_MAX_PATH];
        int r = db_read(e->d_name, version, sizeof(version), files, 1);
        if (r < 0) {
            printf("%s ?\n", e->d_name);
        } else {
            printf("%s %s\n", e->d_name, version);
        }
        n++;
    }
    closedir(d);
    if (n == 0) printf("nenhum pacote instalado\n");
    return 0;
}

static int cmd_search(const char *q) {
    if (ensure_home() != 0) return 1;
    const char *repo = repo_url();
    char url[ORRA_HTTP_MAX_URL];
    char idxpath[PKG_MAX_PATH];
    snprintf(url, sizeof(url), "%sINDEX", repo);
    snprintf(idxpath, sizeof(idxpath), "%s/INDEX", PKG_CACHE_DIR);
    if (download(url, idxpath) != 0) return 1;
    FILE *f = fopen(idxpath, "r");
    if (!f) return 1;
    char line[PKG_MAX_PATH];
    int n = 0;
    while (fgets(line, sizeof(line), f)) {
        char nm[128], v[64], fn[256];
        long sz = 0;
        if (sscanf(line, "%127s %63s %255s %ld", nm, v, fn, &sz) != 4)
            continue;
        if (strstr(nm, q)) {
            printf("%s %s (%s, %ld bytes)\n", nm, v, fn, sz);
            n++;
        }
    }
    fclose(f);
    if (n == 0) printf("nenhum pacote '%s' no repositorio\n", q);
    return 0;
}

static int cmd_files(const char *name) {
    if (ensure_home() != 0) return 1;
    char version[64];
    char files[PKG_MAX_FILES][PKG_MAX_PATH];
    int n = db_read(name, version, sizeof(version), files,
                    PKG_MAX_FILES);
    if (n < 0) {
        fprintf(stderr, "pkg: %s nao instalado\n", name);
        return 1;
    }
    printf("%s %s:\n", name, version);
    for (int i = 0; i < n; i++) printf("  %s\n", files[i]);
    return 0;
}

static int cmd_repo(const char *url) {
    if (!url) {
        printf("%s\n", repo_url());
        return 0;
    }
    if (strncmp(url, "https://", 8) == 0) {
        fprintf(stderr,
            "pkg: https nao suportado (sem TLS no ORRA ainda)\n");
        return 1;
    }
    if (ensure_home() != 0) return 1;
    FILE *f = fopen(PKG_REPO_FILE, "w");
    if (!f) {
        fprintf(stderr, "pkg: nao gravo %s\n", PKG_REPO_FILE);
        return 1;
    }
    fprintf(f, "%s\n", url);
    fclose(f);
    sync();
    printf("repo: %s\n", repo_url());
    return 0;
}

static void usage(void) {
    fprintf(stderr,
        "uso: pkg install <nome|url|arquivo>\n"
        "     pkg remove <nome>\n"
        "     pkg list\n"
        "     pkg search <texto>\n"
        "     pkg files <nome>\n"
        "     pkg repo [url]\n");
}

int main(int argc, char **argv) {
    if (argc < 2) { usage(); return 1; }
    if (strcmp(argv[1], "install") == 0) {
        if (argc < 3) { usage(); return 1; }
        return cmd_install(argv[2]);
    }
    if (strcmp(argv[1], "remove") == 0) {
        if (argc < 3) { usage(); return 1; }
        return cmd_remove(argv[2]);
    }
    if (strcmp(argv[1], "list") == 0) return cmd_list();
    if (strcmp(argv[1], "search") == 0) {
        if (argc < 3) { usage(); return 1; }
        return cmd_search(argv[2]);
    }
    if (strcmp(argv[1], "files") == 0) {
        if (argc < 3) { usage(); return 1; }
        return cmd_files(argv[2]);
    }
    if (strcmp(argv[1], "repo") == 0)
        return cmd_repo(argc >= 3 ? argv[2] : NULL);
    if (strcmp(argv[1], "--help") == 0 || strcmp(argv[1], "-h") == 0) {
        usage();
        return 0;
    }
    fprintf(stderr, "pkg: comando desconhecido %s\n", argv[1]);
    usage();
    return 1;
}
