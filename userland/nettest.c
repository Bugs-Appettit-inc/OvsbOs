// /bin/nettest — teste da rede virtio-net + pilha TCP/IP (Fase 4 item 15).
// ELF estatico, -nostdlib, syscalls Linux via instrucao `syscall`:
//   write=1, close=3, poll=7, socket=41, connect=42, accept=43,
//   sendto=44, recvfrom=45, bind=49, listen=50, getsockname=51,
//   exit_group=231.
//
// Fases (em ordem; qualquer falha aborta com "NETTEST FAIL <passo>"):
//   1. DHCP: socket TCP + getsockname (dispara o DHCP) — imprime o IP.
//   2. PING: socket RAW/ICMP, echo request p/ 10.0.2.2, espera o reply.
//   3. TCP: HTTP GET p/ o servidor do host em 10.0.2.2:18081, espera "200".
//   4. UDP: eco "PING-UDP" p/ o proprio IP (hairpin pelo slirp).
//   5. DNS: query A p/ example.com com o resolver real (cadeia
//      DHCP-UDP -> DHCP-TCP -> 8.8.8.8-UDP -> 8.8.8.8-TCP; o DNS do
//      DHCP vem do getsockopt SO_ORRA_DNS). Aceita qualquer A
//      valido (o IP do example.com varia); imprime "DNS OK <ip>".
//   6. ACCEPT: listen em :8080; o proprio processo conecta em si
//      mesmo (loopback) e aceita; troca HELLO-NET / HELLO-BACK.
//
// Saida: stdout (no st, vai p/ a janela). Termina com "NETTEST PASS"
// (exit 0) ou "NETTEST FAIL <passo> got=<n>" (exit 1).
//
// O servidor do host (harness tests/dbg-net.py) serve o HTTP em
// 18081 e o echo UDP em 18082; o hostfwd 18080 -> 8080 e do QEMU.
// O DNS NAO depende mais do stub 10.0.2.2:15353 (correcao do teste
// manual, pre-requisito do item 22 — o harness dbg-dns.py roda sem
// ele; os servidores DNS do dbg-net.py ficaram como regressao).
//
// NOTA DO SANDBOX: a VM bloqueia TODO UDP de saida do host (EPERM
// ate no loopback 127.0.0.1), entao o slirp nao consegue entregar
// datagramas do guest ao host nem encaminhar DNS por UDP p/ fora.
// Por isso o UDP e validado por eco p/ o proprio IP (hairpin) e o
// DNS, aqui, resolve pelo TCP p/ o slirp (10.0.2.3:53 — o slirp
// encaminha por TCP ao resolver do host). Numa rede normal (ex.: o
// PC do usuario) o UDP p/ o slirp e o primeiro que responde.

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

static void fail(const char *step, long got) {
    putstr("NETTEST FAIL ");
    putstr(step);
    putstr(" got=");
    putnum(got);
    putstr("\n");
    sys3(231, 1, 0, 0);
    for (;;) {}
}

static void check(const char *step, long got, long want) {
    if (got != want) fail(step, got);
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

static void putip(unsigned ip_net_order) {
    // ip em network order (bytes na ordem do fio): imprime a.b.c.d.
    unsigned char *b = (unsigned char *)&ip_net_order;
    putnum(b[0]);
    putstr(".");
    putnum(b[1]);
    putstr(".");
    putnum(b[2]);
    putstr(".");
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

static unsigned short csum16(unsigned char *data, unsigned len) {
    unsigned sum = 0;
    unsigned i = 0;
    while (i + 1 < len) {
        sum += (unsigned)((data[i] << 8) | data[i + 1]);
        i += 2;
    }
    if (i < len) sum += (unsigned)(data[i] << 8);
    while (sum >> 16) sum = (sum & 0xFFFF) + (sum >> 16);
    return (unsigned short)~sum;
}

static int memeq(const char *a, const char *b, unsigned n) {
    for (unsigned i = 0; i < n; i++)
        if (a[i] != b[i]) return 0;
    return 1;
}

static int contains(const char *hay, unsigned hlen, const char *needle, unsigned nlen) {
    if (nlen > hlen) return 0;
    for (unsigned i = 0; i + nlen <= hlen; i++)
        if (memeq(hay + i, needle, nlen)) return 1;
    return 0;
}

#define GW_IP 0x0A000202u   // 10.0.2.2 (gateway/host do slirp)
#define HTTP_PORT 18081
#define UDP_PORT 18082
#define LISTEN_PORT 8080

// _start naked (padrao do ext2test.c/tmpfstest.c): o compilador NAO
// pode emitir prologo antes de ler o RSP de entrada.
// Le exatamente n bytes de um socket TCP (loop poll+recv).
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


// --- DNS real (correcao do teste manual, item 22): mesma cadeia
// do dns_resolve.h (web/appstest), com syscalls cruas ---

// Monta a query A p/ example.com em `q`; devolve o tamanho.
static unsigned dns_build_query(unsigned char *q) {
    for (int i = 0; i < 64; i++) q[i] = 0;
    q[0] = 0x43; q[1] = 0x21; // id
    q[2] = 0x01; q[3] = 0x00; // RD
    q[4] = 0; q[5] = 1;       // QDCOUNT=1
    unsigned char *p = q + 12;
    *p++ = 7;
    const char *ex = "example";
    for (int i = 0; i < 7; i++) *p++ = (unsigned char)ex[i];
    *p++ = 3;
    const char *cm = "com";
    for (int i = 0; i < 3; i++) *p++ = (unsigned char)cm[i];
    *p++ = 0;
    *p++ = 0; *p++ = 1; // QTYPE A
    *p++ = 0; *p++ = 1; // QCLASS IN
    return (unsigned)(p - q);
}

// Extrai o primeiro A da resposta DNS em `ans` (n bytes).
// Devolve o IP em host order, ou 0.
static unsigned dns_parse_a(unsigned char *ans, unsigned n) {
    if (n < 12) return 0;
    if (ans[0] != 0x43 || ans[1] != 0x21) return 0;
    unsigned ancount = (unsigned)((ans[6] << 8) | ans[7]);
    if (ancount == 0) return 0;
    unsigned o = 12;
    while (o < n && ans[o] != 0) o += 1 + ans[o];
    o += 1 + 4; // fim do QNAME + QTYPE/QCLASS
    for (unsigned a = 0; a < ancount && o + 10 <= n; a++) {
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

// DNS por UDP p/ `server` (host order):53. Devolve o A ou 0.
static unsigned dns_udp(unsigned server) {
    long s = sys3(41, 2, 2, 0); // socket(AF_INET, SOCK_DGRAM, 0)
    if (s < 0) return 0;
    struct sockaddr_in dst;
    mksin(&dst, server, 53);
    unsigned char q[64];
    unsigned qlen = dns_build_query(q);
    long r = sys6(44, s, (long)q, qlen, 0, (long)&dst, 16); // sendto
    if (r != (long)qlen) { sys3(3, s, 0, 0); return 0; }
    r = poll_in((int)s, 3000);
    if (r <= 0) { sys3(3, s, 0, 0); return 0; }
    unsigned char ans[512];
    struct sockaddr_in from;
    unsigned flen = 16;
    r = sys6(45, s, (long)ans, 512, 0, (long)&from, (long)&flen); // recvfrom
    sys3(3, s, 0, 0);
    if (r < 12) return 0;
    return dns_parse_a(ans, (unsigned)r);
}

// DNS por TCP p/ `server` (host order):53. Devolve o A ou 0.
static unsigned dns_tcp(unsigned server) {
    long s = sys3(41, 2, 1, 0); // socket(AF_INET, SOCK_STREAM, 0)
    if (s < 0) return 0;
    struct sockaddr_in a;
    mksin(&a, server, 53);
    long r = sys3(42, s, (long)&a, 16); // connect
    if (r != 0) { sys3(3, s, 0, 0); return 0; }
    unsigned char q[64];
    unsigned qlen = dns_build_query(q);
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
    return dns_parse_a(ans, anslen);
}

// Servidor DNS do DHCP (opcao 6, via getsockopt SO_ORRA_DNS),
// em host order. Devolve 1 ou 0 (sem DNS).
static int dns_dhcp_server(unsigned *out) {
    long s = sys3(41, 2, 1, 0);
    if (s < 0) return 0;
    unsigned dns_net = 0;
    unsigned optlen = 4;
    long r = sys6(55, s, 1, 1000, (long)&dns_net, (long)&optlen, 0);
    sys3(3, s, 0, 0);
    if (r != 0 || dns_net == 0) return 0;
    *out = ((dns_net & 0xFFu) << 24) | ((dns_net & 0xFF00u) << 8) |
           ((dns_net >> 8) & 0xFF00u) | (dns_net >> 24);
    return 1;
}

// Cadeia completa p/ example.com: DHCP-UDP -> DHCP-TCP ->
// 8.8.8.8-UDP -> 8.8.8.8-TCP. Devolve o A (host order) ou 0.
static unsigned dns_lookup_chain(void) {
    unsigned dhcp = 0;
    unsigned ip;
    if (dns_dhcp_server(&dhcp) && dhcp != 0) {
        ip = dns_udp(dhcp);
        if (ip) return ip;
        ip = dns_tcp(dhcp);
        if (ip) return ip;
    }
    ip = dns_udp(0x08080808u);
    if (ip) return ip;
    return dns_tcp(0x08080808u);
}

__attribute__((used)) static long run(void) {

    struct sockaddr_in addr;
    long r;

    putstr("NETTEST start\n");

    // 1. DHCP: getsockname dispara o DHCP e devolve o nosso IP.
    long s = sys3(41, 2, 1, 0); // socket(AF_INET, SOCK_STREAM, 0)
    if (s < 0) fail("socket-tcp", s);
    struct sockaddr_in mine;
    unsigned alen = 16;
    r = sys3(51, s, (long)&mine, (long)&alen); // getsockname
    if (r != 0) fail("getsockname", r);
    if (mine.sin_addr == 0) fail("dhcp-no-ip", 0);
    putstr("IP ");
    putip(mine.sin_addr);
    putstr("\n");
    sys3(3, s, 0, 0); // close

    // 2. PING: ICMP echo request p/ o gateway.
    long sraw = sys3(41, 2, 3, 1); // socket(AF_INET, SOCK_RAW, IPPROTO_ICMP)
    if (sraw < 0) fail("socket-raw", sraw);
    unsigned char icmp[32];
    for (int i = 0; i < 32; i++) icmp[i] = 0;
    icmp[0] = 8; // echo request
    icmp[1] = 0;
    icmp[4] = 0x12; icmp[5] = 0x34; // id
    icmp[6] = 0; icmp[7] = 1; // seq
    for (int i = 8; i < 32; i++) icmp[i] = (unsigned char)(i & 0xFF);
    unsigned short c = csum16(icmp, 32);
    icmp[2] = (unsigned char)(c >> 8);
    icmp[3] = (unsigned char)(c & 0xFF);
    mksin(&addr, GW_IP, 0);
    r = sys6(44, sraw, (long)icmp, 32, 0, (long)&addr, 16); // sendto
    if (r != 32) fail("ping-send", r);
    r = poll_in((int)sraw, 5000);
    if (r <= 0) fail("ping-poll", r);
    unsigned char rep[64];
    struct sockaddr_in from;
    unsigned flen = 16;
    r = sys6(45, sraw, (long)rep, 64, 0, (long)&from, (long)&flen); // recvfrom
    if (r < 8) fail("ping-recv", r);
    if (rep[0] != 0 || rep[4] != 0x12 || rep[5] != 0x34) fail("ping-reply", rep[0]);
    putstr("PING OK\n");
    sys3(3, sraw, 0, 0);

    // 3. TCP: HTTP GET p/ o servidor do host.
    long sTcp = sys3(41, 2, 1, 0);
    if (sTcp < 0) fail("socket-tcp2", sTcp);
    mksin(&addr, GW_IP, HTTP_PORT);
    r = sys3(42, sTcp, (long)&addr, 16); // connect
    if (r != 0) fail("tcp-connect", r);
    const char *req = "GET / HTTP/1.0\r\nHost: orra\r\n\r\n";
    unsigned reqlen = 0;
    while (req[reqlen]) reqlen++;
    r = sys6(44, sTcp, (long)req, reqlen, 0, 0, 0); // sendto sem destino = send
    if (r != (long)reqlen) fail("tcp-send", r);
    char hbuf[1024];
    unsigned hlen = 0;
    int got200 = 0;
    for (int i = 0; i < 10 && hlen < sizeof(hbuf); i++) {
        r = poll_in((int)sTcp, 5000);
        if (r <= 0) break;
        long m = sys6(45, sTcp, (long)(hbuf + hlen), sizeof(hbuf) - hlen, 0, 0, 0); // recvfrom
        if (m < 0) fail("tcp-recv", m);
        if (m == 0) break; // EOF (FIN do servidor)
        hlen += (unsigned)m;
        if (contains(hbuf, hlen, "200", 3)) { got200 = 1; break; }
    }
    if (!got200) fail("tcp-http", (long)hlen);
    putstr("TCP HTTP OK\n");
    sys3(3, sTcp, 0, 0);

    // 4. UDP: eco p/ o proprio IP (hairpin pelo slirp).
    // O sandbox bloqueia UDP de saida do host (EPERM), entao o eco
    // p/ o servidor do host e impossivel aqui. O eco p/ o proprio IP
    // exercita o mesmo caminho da pilha (UDP TX -> fio virtio-net ->
    // slirp devolve -> UDP RX -> demux por porta). O kernel usa o
    // proprio MAC como destino quando o IP e o nosso (ip_send_raw).
    long sUdp = sys3(41, 2, 2, 0);
    if (sUdp < 0) fail("socket-udp2", sUdp);
    mksin(&addr, 0, 0); // 0.0.0.0:0 — bind pega porta efemera
    r = sys3(49, sUdp, (long)&addr, 16); // bind
    if (r != 0) fail("udp-bind", r);
    struct sockaddr_in myudp;
    unsigned ulen = 16;
    r = sys3(51, sUdp, (long)&myudp, (long)&ulen); // getsockname
    if (r != 0) fail("udp-getsockname", r);
    struct sockaddr_in dst;
    dst.sin_family = 2;
    dst.sin_port = myudp.sin_port; // porta efemera (network order)
    dst.sin_addr = mine.sin_addr;  // nosso IP (10.0.2.15)
    for (int i = 0; i < 8; i++) dst.sin_zero[i] = 0;
    const char *ping = "PING-UDP";
    r = sys6(44, sUdp, (long)ping, 8, 0, (long)&dst, 16);
    if (r != 8) fail("udp-send", r);
    r = poll_in((int)sUdp, 5000);
    if (r <= 0) fail("udp-poll", r);
    char ubuf[32];
    r = sys6(45, sUdp, (long)ubuf, 32, 0, (long)&from, (long)&flen);
    if (r != 8 || !memeq(ubuf, "PING-UDP", 8)) fail("udp-echo", r);
    putstr("UDP OK\n");
    sys3(3, sUdp, 0, 0);

    // 5. DNS real p/ example.com (cadeia DHCP-UDP -> DHCP-TCP ->
    // 8.8.8.8-UDP -> 8.8.8.8-TCP). Qualquer A valido passa: o IP
    // do example.com varia (o stub antigo respondia sempre o fixo
    // 93.184.216.34 — nao existe mais esse acoplamento).
    unsigned dns_ip = dns_lookup_chain();
    if (dns_ip == 0) fail("dns", 0);
    putstr("DNS OK ");
    putip(htonl(dns_ip));
    putstr("\n");

    // 6. ACCEPT: listen em :8080; o proprio processo conecta em
    // si mesmo (loopback p/ o proprio IP) e aceita. Exercita a
    // abertura passiva completa: SYN -> SYN_RCVD -> ESTABLISHED ->
    // pending -> accept -> troca de dados. O hostfwd (host -> guest)
    // NAO e usado aqui: neste sandbox o slirp nao entrega o SYN do
    // hostfwd durante a janela de LISTEN (provado em q21/q22 — nenhum
    // SYN chega entre o listen e o fim do accept-poll; os SYNs so
    // aparecem depois que o processo morre). A conexao TCP real com
    // o host ja esta provada no passo 3 (HTTP GET).
    long sL = sys3(41, 2, 1, 0);
    if (sL < 0) fail("socket-listen", sL);
    mksin(&addr, 0, LISTEN_PORT); // 0.0.0.0:8080
    r = sys3(49, sL, (long)&addr, 16); // bind
    if (r != 0) fail("bind", r);
    r = sys3(50, sL, 4, 0); // listen(4)
    if (r != 0) fail("listen", r);
    putstr("NETTEST LISTEN 8080\n");
    // Cliente: conecta no proprio IP:8080 (loopback).
    long sC = sys3(41, 2, 1, 0);
    if (sC < 0) fail("socket-client", sC);
    struct sockaddr_in self;
    self.sin_family = 2;
    self.sin_port = htons(LISTEN_PORT);
    self.sin_addr = mine.sin_addr; // nosso IP (10.0.2.15)
    for (int i = 0; i < 8; i++) self.sin_zero[i] = 0;
    r = sys3(42, sC, (long)&self, 16); // connect (bloqueante)
    if (r != 0) fail("self-connect", r);
    // Aceita no ouvinte.
    r = poll_in((int)sL, 10000);
    if (r <= 0) fail("accept-poll", r);
    struct sockaddr_in peer;
    unsigned plen = 16;
    long sA = sys6(43, sL, (long)&peer, (long)&plen, 0, 0, 0); // accept
    if (sA < 0) fail("accept", sA);
    // Cliente manda HELLO-NET; o aceito recebe e responde HELLO-BACK.
    const char *hello = "HELLO-NET";
    r = sys6(44, sC, (long)hello, 9, 0, 0, 0); // send
    if (r != 9) fail("self-send", r);
    r = poll_in((int)sA, 10000);
    if (r <= 0) fail("accept-data-poll", r);
    char abuf[32];
    r = sys6(45, sA, (long)abuf, 32, 0, 0, 0); // recvfrom
    if (r != 9 || !memeq(abuf, "HELLO-NET", 9)) fail("accept-data", r);
    const char *back = "HELLO-BACK";
    r = sys6(44, sA, (long)back, 10, 0, 0, 0); // send
    if (r != 10) fail("accept-send", r);
    r = poll_in((int)sC, 10000);
    if (r <= 0) fail("self-recv-poll", r);
    char cbuf[32];
    r = sys6(45, sC, (long)cbuf, 32, 0, 0, 0); // recvfrom
    if (r != 10 || !memeq(cbuf, "HELLO-BACK", 10)) fail("self-recv", r);
    putstr("ACCEPT OK\n");
    sys3(3, sC, 0, 0);
    sys3(3, sA, 0, 0);
    sys3(3, sL, 0, 0);

    putstr("NETTEST PASS\n");
    return 0;
}

__attribute__((naked, used)) void _start(void) {
    __asm__ volatile (
        "mov %%rsp, %%rdi\n"
        "call run\n"
        "mov %%rax, %%rdi\n"
        "mov $231, %%rax\n"   // exit_group
        "syscall\n"
        "1: jmp 1b\n"
        ::: "memory"
    );
}
