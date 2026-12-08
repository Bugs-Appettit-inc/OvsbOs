import struct, sys

def ip(a): return ".".join(str((a>>s)&0xFF) for s in (24,16,8,0))

data = open(sys.argv[1], "rb").read()
magic, ver_maj, ver_min, thiszone, sigfigs, snaplen, network = struct.unpack("<IHHIIII", data[:24])
assert magic in (0xa1b2c3d4, 0xd4c3b2a1), hex(magic)
off, t0, n = 24, None, 0
print("linktype:", network)
while off + 16 <= len(data):
    ts_sec, ts_usec, incl, orig = struct.unpack("<IIII", data[off:off+16])
    off += 16
    pkt = data[off:off+incl]
    off += incl
    if t0 is None: t0 = ts_sec + ts_usec/1e6
    t = ts_sec + ts_usec/1e6 - t0
    n += 1
    if len(pkt) < 14: continue
    et = struct.unpack(">H", pkt[12:14])[0]
    if et == 0x0806:  # ARP
        op = struct.unpack(">H", pkt[20:22])[0]
        spa, tpa = struct.unpack(">I", pkt[28:32])[0], struct.unpack(">I", pkt[38:42])[0]
        print(f"{t:8.3f} ARP {'req' if op==1 else 'rep'} {ip(spa)} -> {ip(tpa)}")
    elif et == 0x0800 and len(pkt) >= 34:
        ihl = (pkt[14] & 0x0F) * 4
        proto = pkt[23]
        src, dst = struct.unpack(">I", pkt[26:30])[0], struct.unpack(">I", pkt[30:34])[0]
        if proto == 6 and len(pkt) >= 14+ihl+20:
            th = pkt[14+ihl:14+ihl+20]
            sport, dport, seq, ack = struct.unpack(">HHII", th[:12])
            flags = th[13]
            fl = "".join(c for c, b in (("S",0x02),("A",0x10),("R",0x04),("F",0x01),("P",0x08)) if flags & b)
            dlen = struct.unpack(">H", pkt[16:18])[0] - ihl - ((th[12]>>4)*4)
            print(f"{t:8.3f} TCP {ip(src)}:{sport} -> {ip(dst)}:{dport} [{fl}] seq={seq} ack={ack} len={dlen}")
        elif proto == 17:
            sport, dport, ulen = struct.unpack(">HHH", pkt[14+ihl:14+ihl+6])
            print(f"{t:8.3f} UDP {ip(src)}:{sport} -> {ip(dst)}:{dport} len={ulen-8}")
        elif proto == 1:
            print(f"{t:8.3f} ICMP {ip(src)} -> {ip(dst)} type={pkt[14+ihl]}")
        else:
            print(f"{t:8.3f} IP proto={proto} {ip(src)} -> {ip(dst)}")
    else:
        print(f"{t:8.3f} ethertype={hex(et)} len={len(pkt)}")
print("total packets:", n)
