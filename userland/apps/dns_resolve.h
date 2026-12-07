// OvsbOS ORRA - Resolver DNS real (correcao do teste manual,
// pre-requisito do item 22). Header-only, p/ os programas musl
// (web.c, appstest.c). O nettest.c (-nostdlib) tem a mesma cadeia
// com syscalls cruas (ver la).
//
// Cadeia de servidores, nesta ordem:
//   1. DNS do DHCP (opcao 6) por UDP :53 — o caminho proprio: o
//      kernel expoe o servidor via getsockopt SO_ORRA_DNS
//      (SOL_SOCKET=1, optname=1000; kernel/src/compat/linux/
//      syscalls.rs). No QEMU user networking o slirp entrega
//      10.0.2.3 e encaminha p/ o DNS do host.
//   2. DNS do DHCP por TCP :53 — DNS-over-TCP (RFC 7766): o
//      sandbox bloqueia UDP de saida do host, entao o slirp nao
//      consegue encaminhar UDP; por TCP ele encaminha (validado
//      pelo dnstest: example.com -> 198.18.53.3).
//   3. 8.8.8.8 por UDP :53 — fallback p/ rede sem DHCP util (ou
//      DHCP sem opcao 6).
//   4. 8.8.8.8 por TCP :53 — mesmo fallback por TCP.
//
// O stub hardcoded 10.0.2.2:15353 NAO faz mais parte da cadeia:
// nenhum programa do ORRA depende dele (o harness dbg-dns.py roda
// sem ele). O HTTP do `web` p/ hosts reais depende so de o TCP
// de saida existir — numa rede normal funciona; neste sandbox o
// egress barra TCP p/ fora (o DNS, que e o escopo aqui, prova).
//
// Uso: orra_dns_lookup("example.com", &ip) — ip em host order,
// 1 = resolveu (qualquer A valido), 0 = falhou em tudo.

#ifndef ORRA_DNS_RESOLVE_H
#define ORRA_DNS_RESOLVE_H

#include <stdio.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/select.h>

// getsockopt ORRA: servidor DNS da opcao 6 do DHCP.
#define ORRA_SO_DNS 1000
#define ORRA_DNS_FALLBACK_HOST 0x08080808u // 8.8.8.8
#define ORRA_DNS_PORT 53
#define ORRA_DNS_TIMEOUT_MS 3000

// Servidor DNS do DHCP (opcao 6), em host order. Dispara o DHCP
// preguicoso no kernel (como o getsockname). Devolve 1 e o IP, ou
// 0 (sem rede ou DHCP sem opcao 6 — o chamador usa o fallback).
static int orra_dns_server(uint32_t *ip_host_out) {
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) return 0;
    uint32_t dns_net = 0;
    socklen_t len = 4;
    int r = getsockopt(s, SOL_SOCKET, ORRA_SO_DNS, &dns_net, &len);
    close(s);
    if (r != 0 || dns_net == 0) return 0;
    *ip_host_out = ntohl(dns_net);
    return 1;
}

// Monta a query A p/ `name` em `q`; devolve o tamanho, ou 0.
static unsigned orra_dns_build_query(const char *name, unsigned char *q) {
    memset(q, 0, 256);
    q[0] = 0x43; q[1] = 0x21; // id
    q[2] = 0x01; q[3] = 0x00; // RD
    q[4] = 0; q[5] = 1;       // QDCOUNT=1
    unsigned char *p = q + 12;
    const char *cur = name;
    while (*cur) {
        const char *dot = strchr(cur, '.');
        int len = dot ? (int)(dot - cur) : (int)strlen(cur);
        if (len <= 0 || len > 63) return 0;
        *p++ = (unsigned char)len;
        memcpy(p, cur, len);
        p += len;
        cur = dot ? dot + 1 : cur + len;
    }
    *p++ = 0;
    *p++ = 0; *p++ = 1; // QTYPE A
    *p++ = 0; *p++ = 1; // QCLASS IN
    return (unsigned)(p - q);
}

// Extrai o primeiro A da resposta DNS em `ans` (n bytes).
// Devolve 1 e o IP em host order, ou 0.
static int orra_dns_parse_a(const unsigned char *ans, unsigned n,
                            uint32_t *ip_host_out) {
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
            *ip_host_out = (uint32_t)((ans[o] << 24) | (ans[o + 1] << 16) |
                                      (ans[o + 2] << 8) | ans[o + 3]);
            return 1;
        }
        o += rdlen;
    }
    return 0;
}

// Le exatamente n bytes com timeout por select. Devolve n ou -1.
static int orra_dns_recv_exact(int s, unsigned char *buf, unsigned n) {
    unsigned got = 0;
    while (got < n) {
        fd_set rf;
        FD_ZERO(&rf);
        FD_SET(s, &rf);
        struct timeval tv = { ORRA_DNS_TIMEOUT_MS / 1000,
                              (ORRA_DNS_TIMEOUT_MS % 1000) * 1000 };
        if (select(s + 1, &rf, NULL, NULL, &tv) <= 0) return -1;
        int m = recv(s, buf + got, n - got, 0);
        if (m <= 0) return -1;
        got += (unsigned)m;
    }
    return (int)got;
}

// DNS por UDP p/ `server` (host order). Devolve 1 ou 0.
static int orra_dns_query_udp(uint32_t server, const char *name,
                              uint32_t *ip_host_out) {
    int s = socket(AF_INET, SOCK_DGRAM, 0);
    if (s < 0) return 0;
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons(ORRA_DNS_PORT);
    a.sin_addr.s_addr = htonl(server);
    unsigned char q[256];
    unsigned qlen = orra_dns_build_query(name, q);
    if (qlen == 0) { close(s); return 0; }
    if (sendto(s, q, qlen, 0, (struct sockaddr *)&a, sizeof(a)) != (int)qlen) {
        close(s);
        return 0;
    }
    fd_set rf;
    FD_ZERO(&rf);
    FD_SET(s, &rf);
    struct timeval tv = { ORRA_DNS_TIMEOUT_MS / 1000,
                          (ORRA_DNS_TIMEOUT_MS % 1000) * 1000 };
    if (select(s + 1, &rf, NULL, NULL, &tv) <= 0) {
        close(s);
        return 0;
    }
    unsigned char ans[512];
    int m = recvfrom(s, ans, sizeof(ans), 0, NULL, NULL);
    close(s);
    if (m < 12) return 0;
    return orra_dns_parse_a(ans, (unsigned)m, ip_host_out);
}

// DNS por TCP p/ `server` (host order). Devolve 1 ou 0.
static int orra_dns_query_tcp(uint32_t server, const char *name,
                              uint32_t *ip_host_out) {
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) return 0;
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons(ORRA_DNS_PORT);
    a.sin_addr.s_addr = htonl(server);
    if (connect(s, (struct sockaddr *)&a, sizeof(a)) != 0) {
        close(s);
        return 0;
    }
    unsigned char q[256];
    unsigned qlen = orra_dns_build_query(name, q);
    if (qlen == 0) { close(s); return 0; }
    unsigned char dlen[2] = { (unsigned char)(qlen >> 8),
                              (unsigned char)(qlen & 0xFF) };
    if (send(s, dlen, 2, 0) != 2 ||
        send(s, q, qlen, 0) != (int)qlen) {
        close(s);
        return 0;
    }
    unsigned char rlen[2];
    if (orra_dns_recv_exact(s, rlen, 2) != 2) {
        close(s);
        return 0;
    }
    unsigned anslen = (unsigned)((rlen[0] << 8) | rlen[1]);
    if (anslen > 512) { close(s); return 0; }
    unsigned char ans[512];
    if (orra_dns_recv_exact(s, ans, anslen) != (int)anslen) {
        close(s);
        return 0;
    }
    close(s);
    return orra_dns_parse_a(ans, anslen, ip_host_out);
}

// Resolve `name` p/ um IPv4 (host order). Devolve 1 ou 0.
static int orra_dns_lookup(const char *name, uint32_t *ip_host_out) {
    uint32_t dhcp = 0;
    if (orra_dns_server(&dhcp) && dhcp != 0) {
        if (orra_dns_query_udp(dhcp, name, ip_host_out)) return 1;
        if (orra_dns_query_tcp(dhcp, name, ip_host_out)) return 1;
    }
    if (orra_dns_query_udp(ORRA_DNS_FALLBACK_HOST, name, ip_host_out))
        return 1;
    if (orra_dns_query_tcp(ORRA_DNS_FALLBACK_HOST, name, ip_host_out))
        return 1;
    return 0;
}

#endif // ORRA_DNS_RESOLVE_H
