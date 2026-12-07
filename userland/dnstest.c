// /bin/dnstest — sonda dos caminhos de DNS real (correcao do teste
// manual, pre-requisito do item 22). ELF estatico, -nostdlib,
// syscalls Linux via instrucao `syscall` (mesmo estilo do nettest).
//
// NAO aborta no primeiro erro: tenta cada caminho e imprime o
// resultado, p/ decidir o desenho do resolver final:
//   1. DHCP (getsockname) + DNS da opcao 6 (getsockopt SO_ORRA_DNS)
//   2. DNS por UDP p/ o DNS do DHCP (10.0.2.3 no slirp)
//   3. DNS por TCP p/ o DNS do DHCP
//   4. DNS por UDP p/ 8.8.8.8
//   5. DNS por TCP p/ 8.8.8.8
//   6. HTTP GET p/ o primeiro IP resolvido (ve o que o sandbox faz
//      com TCP p/ a internet real)
// Saida: "DNSTEST <passo> OK <ip>" ou "DNSTEST <passo> FAIL <n>",
// e no fim "DNSTEST DONE ok=<n>/6". Exit 0 sempre (sonda, nao teste).

static long sys3(long num, long a1, long a2, long a3) {
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3)
                      : "rcx", "r11", "memory");
    return r;
}

static long sys6(long num, long a1, long a2, long a3, long a4, long a5, long a6) {
    register long r10 __asm__("r10") = a4;
    register long r8 __asm__("r8") = a5;
    register long r9 __asm__("r9") = a6;
    long r;
    __asm__ volatile ("syscall"
                      : "=a"(r)
                      : "a"(num), "D"(a1), "S"(a2), "d"(a3),
                        "r"(r10), "r"(r8), "r"(r9)
                      : "rcx", "r11", "memory");
    return r;
}

static void putstr(const char *s) {
    unsigned long n = 0;
    while (s[n]) n++;
    sys3(1, 1, (long)s, (long)n);
}

static void putnum(long v) {
    char buf[24];
    int i = 0;
    if (v == 0) { putstr("0"); return; }
    if (v < 0) { putstr("-"); v = -v; }
    char tmp[24];
    int t = 0;
    while (v > 0) { tmp[t++] = '0' + (v % 10); v /= 10; }
    while (t > 0) buf[i++] = tmp[--t];
    buf[i] = 0;
    putstr(buf);
}

static unsigned short htons(unsigned short v) {
    return (unsigned short)((v >> 8) | (v << 8));
}

static unsigned htonl(unsigned v) {
    return ((v & 0xFFu) << 24) | ((v & 0xFF00u) << 8) |
           ((v >> 8) & 0xFF00u) | (v >> 24);
}

struct sockaddr_in {
    unsigned short sin_family;
    unsigned short sin_port;
    unsigned sin_addr;
    unsigned char sin_zero[8];
};

static void mksin(struct sockaddr_in *a, unsigned ip_host_order, unsigned short port) {
    a->sin_family = 2;
    a->sin_port = htons(port);
    a->sin_addr = htonl(ip_host_order);
    for (int i = 0; i < 8; i++) a->sin_zero[i] = 0;
}

static void putip_net(unsigned ip_net_order) {
    unsigned char *b = (unsigned char *)&ip_net_order;
    putnum(b[0]); putstr(".");
    putnum(b[1]); putstr(".");
    putnum(b[2]); putstr(".");
    putnum(b[3]);
}

struct pollfd {
    int fd;
    short events;
    short revents;
};

static long poll_in(int fd, long timeout_ms) {
    struct pollfd pfd;
    pfd.fd = fd;
    pfd.events = 1; // POLLIN
    pfd.revents = 0;
    return sys3(7, (long)&pfd, 1, timeout_ms);
}

// Monta a query A p/ example.com em `q`; devolve o tamanho.
static unsigned build_query(unsigned char *q) {
    for (int i = 0; i < 256; i++) q[i] = 0;
    q[0] = 0x43; q[1] = 0x21; // id
    q[2] = 0x01; q[3] = 0x00; // RD
    q[4] = 0; q[5] = 1;       // QDCOUNT=1
    unsigned char *p = q + 12;
    const char *name = "example.com";
    const char *cur = name;
    while (*cur) {
        const char *dot = cur;
        while (*dot && *dot != '.') dot++;
        int len = (int)(dot - cur);
        *p++ = (unsigned char)len;
        for (int i = 0; i < len; i++) *p++ = (unsigned char)cur[i];
        cur = *dot ? dot + 1 : dot;
    }
    *p++ = 0;
    *p++ = 0; *p++ = 1; // QTYPE A
    *p++ = 0; *p++ = 1; // QCLASS IN
    return (unsigned)(p - q);
}

// Extrai o primeiro A da resposta DNS em `ans` (n bytes).
// Devolve o IP em host order, ou 0.
static unsigned parse_a(unsigned char *ans, unsigned n) {
    if (n < 12) return 0;
    if (ans[0] != 0x43 || ans[1] != 0x21) return 0;
    unsigned ancount = (unsigned)((ans[6] << 8) | ans[7]);
    if (ancount == 0) return 0;
    unsigned o = 12;
    while (o < n && ans[o] != 0) o += 1 + ans[o];
    o += 1 + 4; // fim do QNAME + QTYPE/QCLASS
    for (unsigned k = 0; k < ancount && o + 10 <= n; k++) {
        if ((ans[o] & 0xC0) == 0xC0) o += 2;
        else {
            while (o < n && ans[o] != 0) o += 1 + ans[o];
            o += 1;
        }
        if (o + 10 > n) break;
        unsigned type = (unsigned)((ans[o] << 8) | ans[o + 1]);
        unsigned rdlen = (unsigned)((ans[o + 8] << 8) | ans[o + 9]);
        o += 10;
        if (type == 1 && rdlen == 4 && o + 4 <= n) {
            return (unsigned)((ans[o] << 24) | (ans[o + 1] << 16) |
                              (ans[o + 2] << 8) | ans[o + 3]);
        }
        o += rdlen;
    }
    return 0;
}

static long recv_exact(long fd, unsigned char *buf, unsigned n) {
    unsigned got = 0;
    for (int i = 0; i < 20 && got < n; i++) {
        long r = poll_in((int)fd, 5000);
        if (r <= 0) return -1;
        long m = sys6(45, fd, (long)(buf + got), n - got, 0, 0, 0);
        if (m <= 0) return -2;
        got += (unsigned)m;
    }
    return (got == n) ? (long)got : -3;
}

// DNS por UDP p/ `server` (host order):53. Devolve o A ou 0.
static unsigned dns_udp(unsigned server) {
    long s = sys3(41, 2, 2, 0); // socket(AF_INET, SOCK_DGRAM, 0)
    if (s < 0) return 0;
    struct sockaddr_in dst;
    mksin(&dst, server, 53);
    unsigned char q[256];
    unsigned qlen = build_query(q);
    long r = sys6(44, s, (long)q, qlen, 0, (long)&dst, 16); // sendto
    if (r != (long)qlen) { sys3(3, s, 0, 0); return 0; }
    r = poll_in((int)s, 5000);
    if (r <= 0) { sys3(3, s, 0, 0); return 0; }
    unsigned char ans[512];
    struct sockaddr_in from;
    unsigned flen = 16;
    r = sys6(45, s, (long)ans, 512, 0, (long)&from, (long)&flen); // recvfrom
    sys3(3, s, 0, 0);
    if (r < 12) return 0;
    return parse_a(ans, (unsigned)r);
}

// DNS por TCP p/ `server` (host order):53. Devolve o A ou 0.
static unsigned dns_tcp(unsigned server) {
    long s = sys3(41, 2, 1, 0); // socket(AF_INET, SOCK_STREAM, 0)
    if (s < 0) return 0;
    struct sockaddr_in a;
    mksin(&a, server, 53);
    long r = sys3(42, s, (long)&a, 16); // connect
    if (r != 0) { sys3(3, s, 0, 0); return 0; }
    unsigned char q[256];
    unsigned qlen = build_query(q);
    unsigned char dlen[2] = { (unsigned char)(qlen >> 8),
                              (unsigned char)(qlen & 0xFF) };
    if (sys6(44, s, (long)dlen, 2, 0, 0, 0) != 2 ||
        sys6(44, s, (long)q, qlen, 0, 0, 0) != (long)qlen) {
        sys3(3, s, 0, 0);
        return 0;
    }
    unsigned char rlen[2];
    if (recv_exact(s, rlen, 2) != 2) { sys3(3, s, 0, 0); return 0; }
    unsigned anslen = (unsigned)((rlen[0] << 8) | rlen[1]);
    if (anslen > 512) { sys3(3, s, 0, 0); return 0; }
    unsigned char ans[512];
    if (recv_exact(s, ans, anslen) != (long)anslen) {
        sys3(3, s, 0, 0);
        return 0;
    }
    sys3(3, s, 0, 0);
    return parse_a(ans, anslen);
}

__attribute__((used)) static long run(void) {
    int ok = 0;
    putstr("DNSTEST start\n");

    // 1. DHCP + DNS da opcao 6.
    long s = sys3(41, 2, 1, 0);
    if (s < 0) { putstr("DNSTEST dhcp FAIL socket\n"); goto done; }
    struct sockaddr_in mine;
    unsigned alen = 16;
    long r = sys3(51, s, (long)&mine, (long)&alen); // getsockname
    if (r != 0 || mine.sin_addr == 0) {
        putstr("DNSTEST dhcp FAIL getsockname\n");
        sys3(3, s, 0, 0);
        goto done;
    }
    putstr("DNSTEST dhcp IP ");
    putip_net(mine.sin_addr);
    putstr("\n");
    unsigned dns_net = 0;
    unsigned optlen = 4;
    r = sys6(55, s, 1, 1000, (long)&dns_net, (long)&optlen, 0); // getsockopt SO_ORRA_DNS
    sys3(3, s, 0, 0);
    if (r != 0) {
        putstr("DNSTEST dhcp-dns FAIL getsockopt got=");
        putnum(r);
        putstr("\n");
        goto done;
    }
    putstr("DNSTEST dhcp-dns ");
    putip_net(dns_net);
    putstr("\n");
    if (dns_net == 0) {
        putstr("DNSTEST dhcp-dns FAIL zero\n");
        goto done;
    }
    ok++;
    unsigned dhcp_dns = ((dns_net & 0xFFu) << 24) | ((dns_net & 0xFF00u) << 8) |
                        ((dns_net >> 8) & 0xFF00u) | (dns_net >> 24);

    // 2. UDP p/ o DNS do DHCP.
    unsigned ip = dns_udp(dhcp_dns);
    if (ip) {
        putstr("DNSTEST udp-dhcp OK ");
        putnum((ip >> 24) & 0xFF); putstr(".");
        putnum((ip >> 16) & 0xFF); putstr(".");
        putnum((ip >> 8) & 0xFF); putstr(".");
        putnum(ip & 0xFF); putstr("\n");
        ok++;
    } else {
        putstr("DNSTEST udp-dhcp FAIL\n");
    }

    // 3. TCP p/ o DNS do DHCP.
    ip = dns_tcp(dhcp_dns);
    if (ip) {
        putstr("DNSTEST tcp-dhcp OK ");
        putnum((ip >> 24) & 0xFF); putstr(".");
        putnum((ip >> 16) & 0xFF); putstr(".");
        putnum((ip >> 8) & 0xFF); putstr(".");
        putnum(ip & 0xFF); putstr("\n");
        ok++;
    } else {
        putstr("DNSTEST tcp-dhcp FAIL\n");
    }

    // 4. UDP p/ 8.8.8.8.
    ip = dns_udp(0x08080808u);
    if (ip) {
        putstr("DNSTEST udp-8888 OK ");
        putnum((ip >> 24) & 0xFF); putstr(".");
        putnum((ip >> 16) & 0xFF); putstr(".");
        putnum((ip >> 8) & 0xFF); putstr(".");
        putnum(ip & 0xFF); putstr("\n");
        ok++;
    } else {
        putstr("DNSTEST udp-8888 FAIL\n");
    }

    // 5. TCP p/ 8.8.8.8.
    ip = dns_tcp(0x08080808u);
    if (ip) {
        putstr("DNSTEST tcp-8888 OK ");
        putnum((ip >> 24) & 0xFF); putstr(".");
        putnum((ip >> 16) & 0xFF); putstr(".");
        putnum((ip >> 8) & 0xFF); putstr(".");
        putnum(ip & 0xFF); putstr("\n");
        ok++;
    } else {
        putstr("DNSTEST tcp-8888 FAIL\n");
    }

    // 6. HTTP GET p/ o primeiro IP resolvido (qualquer caminho que
    // tenha funcionado): mostra o que o sandbox faz com TCP real.
    {
        unsigned rip = dns_tcp(dhcp_dns);
        if (!rip) rip = dns_udp(dhcp_dns);
        if (!rip) rip = dns_tcp(0x08080808u);
        if (rip) {
            long st = sys3(41, 2, 1, 0);
            struct sockaddr_in a;
            mksin(&a, rip, 80);
            r = sys3(42, st, (long)&a, 16);
            if (r == 0) {
                const char *req = "GET / HTTP/1.0\r\nHost: example.com\r\n\r\n";
                unsigned rl = 0;
                while (req[rl]) rl++;
                sys6(44, st, (long)req, rl, 0, 0, 0);
                char hb[256];
                long m = 0;
                if (poll_in((int)st, 5000) > 0)
                    m = sys6(45, st, (long)hb, 200, 0, 0, 0);
                if (m > 0) {
                    hb[m < 200 ? m : 200] = 0;
                    putstr("DNSTEST http-real OK got=");
                    putnum(m);
                    putstr(" [");
                    putstr(hb);
                    putstr("]\n");
                    ok++;
                } else {
                    putstr("DNSTEST http-real FAIL recv got=");
                    putnum(m);
                    putstr("\n");
                }
            } else {
                putstr("DNSTEST http-real FAIL connect got=");
                putnum(r);
                putstr("\n");
            }
            sys3(3, st, 0, 0);
        } else {
            putstr("DNSTEST http-real FAIL sem-ip\n");
        }
    }

done:
    putstr("DNSTEST DONE ok=");
    putnum(ok);
    putstr("/6\n");
    return 0;
}

// _start naked (padrao do nettest.c): o compilador NAO pode emitir
// prologo antes de ler o RSP de entrada.
__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov %%rsp, %%rdi\n"
        "call run\n"
        "mov %%rax, %%rdi\n"
        "mov $231, %%rax\n"  // exit_group
        "syscall\n"
        "1: jmp 1b\n"
        :
        :
        : "memory"
    );
}
