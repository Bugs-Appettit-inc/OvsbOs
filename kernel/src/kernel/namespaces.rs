// OvsbOS ORRA - Namespaces (Fase 8 item 34).
//
// Namespaces Linux (unshare(2) 272, clone CLONE_NEW*): cada processo
// pertence a um namespace UTS e a um namespace de montagem; o fork
// herda, o unshare/clone cria um novo (copia do atual).
//
// O que existe aqui (isolamento REAL, nao so numero):
//   - UTS (CLONE_NEWUTS 0x04000000): hostname e domainname por
//     namespace. sethostname(170)/setdomainname(171) escrevem no
//     namespace atual; uname(63) le dele. Dois processos em
//     namespaces diferentes veem hostnames diferentes.
//   - Montagem (CLONE_NEWNS 0x00020000): a tabela de montagens e
//     por namespace — por enquanto so /home (ext2) existe. O
//     mount(165)/umount2(166) operam no namespace atual; o estado
//     do FS (superbloco, STATE do ext2) e compartilhado, como no
//     Linux (o superbloco e um so; a TABELA e que difere). Um
//     umount em um namespace nao desmonta nos outros: o
//     ext2::unmount() real so roda quando o ultimo namespace com
//     /home montado some (refcount HOME_MOUNT_REFS). O
//     ext2::mounted() passa a responder "montado NO MEU namespace"
//     (ver ext2.rs) — e o que faz open/stat/execve enxergarem (ou
//     nao) o /home por namespace.
//   - Requer CAP_SYS_ADMIN (unshare/clone de namespace), como o
//     Linux sem user namespace.
//
// O que NAO existe (ENOSYS/EINVAL honesto, documentado):
//   - PID (CLONE_NEWPID), user (CLONE_NEWUSER), net (CLONE_NEWNET),
//     IPC (CLONE_NEWIPC), cgroup (CLONE_NEWCGROUP), time
//     (CLONE_NEWTIME): o clone/unshare com esses bits devolve
//     EINVAL. PID ns exigiria numeracao de pids por namespace
//     (getpid/kill/waitpid traduzidos); user ns, mapeamento
//     uid/gid; net ns, pilha TCP/IP por namespace — todos projetos
//     proprios, fora deste item.
//   - setns(308): sem nsfs (nao ha fds de namespace em /proc/<pid>
//     /ns); devolve ENOSYS. O unshare cobre criar e entrar em
//     namespace novo no mesmo processo.
//
// Tabelas fixas (16 entradas cada; o slot 0 e o namespace inicial
// e nunca e liberado — processos criados fora do fork, como o init,
// o usam sem refcount). Refcounts por namespace; a entrada e
// liberada quando o ultimo processo sai (release no do_exit).
//
// **Caminho do Codigo:** `src/kernel/namespaces.rs`
// **Depende de:** [process.rs](process.rs.md) (PCB: uts_ns,
//   mount_ns), [ext2.rs](ext2.rs.md) (mount/umount real do /home),
//   [caps.rs](caps.rs.md) (CAP_SYS_ADMIN)
// **E dependencia de:** [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md)
//   (unshare, clone, sethostname, uname, mount/umount),
//   [syscall.rs](syscall.rs.md) (do_exit libera os namespaces)

use crate::process;

pub const MAX_NS: usize = 16;
pub const NS_NONE: usize = usize::MAX;

/// CLONE_NEW* (sched.h).
pub const CLONE_NEWNS: usize = 0x0002_0000;
pub const CLONE_NEWUTS: usize = 0x0400_0000;
pub const CLONE_NEWIPC: usize = 0x0800_0000;
pub const CLONE_NEWUSER: usize = 0x1000_0000;
pub const CLONE_NEWPID: usize = 0x2000_0000;
pub const CLONE_NEWNET: usize = 0x4000_0000;
pub const CLONE_NEWCGROUP: usize = 0x0200_0000;
pub const CLONE_NEWTIME: usize = 0x0000_0080;
/// Bits de namespace nao suportados (ver o cabecalho).
pub const CLONE_NEW_UNSUPPORTED: usize = CLONE_NEWIPC
    | CLONE_NEWUSER
    | CLONE_NEWPID
    | CLONE_NEWNET
    | CLONE_NEWCGROUP
    | CLONE_NEWTIME;

#[derive(Clone, Copy)]
pub struct UtsNs {
    pub hostname: [u8; 64],
    pub hostname_len: usize,
    pub domainname: [u8; 64],
    pub domainname_len: usize,
    pub refs: usize,
    pub used: bool,
}

impl UtsNs {
    const EMPTY: UtsNs = UtsNs {
        hostname: [0; 64],
        hostname_len: 0,
        domainname: [0; 64],
        domainname_len: 0,
        refs: 0,
        used: false,
    };
}

#[derive(Clone, Copy)]
pub struct MountNs {
    pub home_mounted: bool,
    pub refs: usize,
    pub used: bool,
}

impl MountNs {
    const EMPTY: MountNs = MountNs {
        home_mounted: false,
        refs: 0,
        used: false,
    };
}

static mut UTS_TABLE: [UtsNs; MAX_NS] = [UtsNs::EMPTY; MAX_NS];
static mut MOUNT_TABLE: [MountNs; MAX_NS] = [MountNs::EMPTY; MAX_NS];
/// Quantos namespaces de montagem tem /home montado (o ext2 real
/// so desmonta quando chega a 0).
static mut HOME_MOUNT_REFS: usize = 0;
static mut INIT_DONE: bool = false;

/// Inicializacao (kmain, apos process_init): namespace 0 (inicial)
/// com hostname "ovsbos", refs=1 (o init o segura; nunca liberado).
pub fn init() {
    unsafe {
        if INIT_DONE {
            return;
        }
        INIT_DONE = true;
        let h = b"ovsbos";
        UTS_TABLE[0].hostname[..h.len()].copy_from_slice(h);
        UTS_TABLE[0].hostname_len = h.len();
        UTS_TABLE[0].refs = 1;
        UTS_TABLE[0].used = true;
        MOUNT_TABLE[0].refs = 1;
        MOUNT_TABLE[0].used = true;
    }
}

fn current_pcb() -> *mut process::PCB {
    unsafe { process::current_pcb_pub() }
}

fn ensure_init() {
    if unsafe { !INIT_DONE } {
        init();
    }
}

/// Namespace UTS do processo atual (0 sem PCB / antes do init).
pub fn current_uts() -> usize {
    ensure_init();
    let p = current_pcb();
    if p.is_null() {
        return 0;
    }
    unsafe { (*p).uts_ns }
}

/// Namespace de montagem do processo atual (0 sem PCB).
pub fn current_mount() -> usize {
    ensure_init();
    let p = current_pcb();
    if p.is_null() {
        return 0;
    }
    unsafe { (*p).mount_ns }
}

fn uts_entry(id: usize) -> Option<UtsNs> {
    if id >= MAX_NS {
        return None;
    }
    unsafe {
        if !UTS_TABLE[id].used {
            return None;
        }
        Some(UTS_TABLE[id])
    }
}

/// Hostname do namespace atual (bytes + len). Sem namespace:
/// "ovsbos" (o padrao do boot).
pub fn uts_hostname() -> ([u8; 64], usize) {
    match uts_entry(current_uts()) {
        Some(e) => (e.hostname, e.hostname_len),
        None => {
            let mut b = [0u8; 64];
            b[..6].copy_from_slice(b"ovsbos");
            (b, 6)
        }
    }
}

/// Domainname do namespace atual.
pub fn uts_domainname() -> ([u8; 64], usize) {
    match uts_entry(current_uts()) {
        Some(e) => (e.domainname, e.domainname_len),
        None => ([0u8; 64], 0),
    }
}

/// sethostname: escreve no namespace UTS atual. 0 ou -errno
/// (EINVAL se len > 64).
pub fn set_hostname(name: &[u8]) -> i64 {
    if name.len() > 64 {
        return -22;
    }
    let id = current_uts();
    if id >= MAX_NS {
        return -22;
    }
    unsafe {
        if !UTS_TABLE[id].used {
            return -22;
        }
        UTS_TABLE[id].hostname = [0; 64];
        UTS_TABLE[id].hostname[..name.len()].copy_from_slice(name);
        UTS_TABLE[id].hostname_len = name.len();
    }
    0
}

/// setdomainname: idem, p/ o domainname.
pub fn set_domainname(name: &[u8]) -> i64 {
    if name.len() > 64 {
        return -22;
    }
    let id = current_uts();
    if id >= MAX_NS {
        return -22;
    }
    unsafe {
        if !UTS_TABLE[id].used {
            return -22;
        }
        UTS_TABLE[id].domainname = [0; 64];
        UTS_TABLE[id].domainname[..name.len()].copy_from_slice(name);
        UTS_TABLE[id].domainname_len = name.len();
    }
    0
}

fn alloc_uts_copy(from: usize) -> Option<usize> {
    let src = uts_entry(from)?;
    unsafe {
        for i in 0..MAX_NS {
            if !UTS_TABLE[i].used {
                UTS_TABLE[i] = src;
                UTS_TABLE[i].refs = 1;
                UTS_TABLE[i].used = true;
                return Some(i);
            }
        }
    }
    None
}

fn alloc_mount_copy(from: usize) -> Option<usize> {
    if from >= MAX_NS {
        return None;
    }
    unsafe {
        if !MOUNT_TABLE[from].used {
            return None;
        }
        let home = MOUNT_TABLE[from].home_mounted;
        for i in 0..MAX_NS {
            if !MOUNT_TABLE[i].used {
                MOUNT_TABLE[i].home_mounted = home;
                MOUNT_TABLE[i].refs = 1;
                MOUNT_TABLE[i].used = true;
                if home {
                    HOME_MOUNT_REFS += 1;
                }
                return Some(i);
            }
        }
    }
    None
}

/// Compartilha o namespace UTS `id` (fork): +1 ref. Id invalido -> 0.
pub fn share_uts(id: usize) -> usize {
    if id >= MAX_NS {
        return 0;
    }
    unsafe {
        if !UTS_TABLE[id].used {
            return 0;
        }
        UTS_TABLE[id].refs += 1;
        id
    }
}

/// Compartilha o namespace de montagem `id` (fork): +1 ref.
pub fn share_mount(id: usize) -> usize {
    if id >= MAX_NS {
        return 0;
    }
    unsafe {
        if !MOUNT_TABLE[id].used {
            return 0;
        }
        MOUNT_TABLE[id].refs += 1;
        id
    }
}

/// Solta uma referencia ao namespace UTS; libera a entrada no zero
/// (o slot 0 nunca e liberado).
pub fn release_uts(id: usize) {
    if id == 0 || id >= MAX_NS {
        return;
    }
    unsafe {
        if !UTS_TABLE[id].used || UTS_TABLE[id].refs == 0 {
            return;
        }
        UTS_TABLE[id].refs -= 1;
        if UTS_TABLE[id].refs == 0 {
            UTS_TABLE[id].used = false;
        }
    }
}

/// Solta uma referencia ao namespace de montagem; se era o ultimo
/// com /home montado, desmonta o ext2 de verdade.
pub fn release_mount(id: usize) {
    if id == 0 || id >= MAX_NS {
        return;
    }
    unsafe {
        if !MOUNT_TABLE[id].used || MOUNT_TABLE[id].refs == 0 {
            return;
        }
        MOUNT_TABLE[id].refs -= 1;
        if MOUNT_TABLE[id].refs == 0 {
            if MOUNT_TABLE[id].home_mounted {
                MOUNT_TABLE[id].home_mounted = false;
                if HOME_MOUNT_REFS > 0 {
                    HOME_MOUNT_REFS -= 1;
                }
                if HOME_MOUNT_REFS == 0 {
                    let _ = crate::ext2::unmount();
                }
            }
            MOUNT_TABLE[id].used = false;
        }
    }
}

/// Libera os namespaces do processo atual (do_exit). O slot 0 nao
/// e liberado (ver release_*).
pub fn release_current() {
    let p = current_pcb();
    if p.is_null() {
        return;
    }
    unsafe {
        release_uts((*p).uts_ns);
        release_mount((*p).mount_ns);
    }
}

/// /home esta montado no namespace de montagem atual? Sem PCB
/// (contexto de kernel, ex.: reboot): vale o estado global.
pub fn home_mounted() -> bool {
    ensure_init();
    let p = current_pcb();
    if p.is_null() {
        return crate::ext2::mounted_global();
    }
    let id = unsafe { (*p).mount_ns };
    if id >= MAX_NS {
        return crate::ext2::mounted_global();
    }
    unsafe { crate::ext2::mounted_global() && MOUNT_TABLE[id].used && MOUNT_TABLE[id].home_mounted }
}

/// mount(2) de /home no namespace atual. -16 (EBUSY) se ja montado
/// neste namespace; o erro do ext2::mount() se o disco falhar.
/// (Wrapper de compat: monta do /dev/vda, como antes da Fase 11.)
pub fn mount_home() -> i32 {
    mount_home_dev("/dev/vda")
}

/// mount(2) de /home a partir de `source` no namespace atual.
/// Origens aceitas (regra de seguranca da Fase 11 — persistencia SO
/// no pendrive, nunca no disco interno, que nem existe no kernel):
///   - "/dev/vda": disco virtio-blk do QEMU (offset 0);
///   - "/dev/usbblk": primeiro pendrive — o kernel le o MBR, acha a
///     particao de dados (label OVSB-DATA, ou a primeira 0x83) e monta
///     o ext2 dela (o offset da particao e somado a cada LBA);
///   - "/dev/usbblk1..4" / "/dev/vda1..4" (instalador §2.8): monta
///     a particao ESCOLHIDA (a P1 p/ copiar o kernel, depois a P2
///     p/ criar as homes — um FS por vez continua valendo).
/// Qualquer outra origem volta -19 (ENODEV) — o filtro final vive na
/// syscall 165, aqui e defesa em profundidade.
/// Se o /home ja estiver montado de outra origem, volta -16 (EBUSY):
/// o STATE do ext2 e global e unico, nao da p/ ter dois /home.
/// Se o mount falhar, o backend volta p/ virtio-blk p/ nao
/// contaminar a proxima tentativa.
pub fn mount_home_dev(source: &str) -> i32 {
    ensure_init();
    let id = current_mount();
    if id >= MAX_NS {
        return -22;
    }
    // Canoniza a origem p/ &'static str (o ext2 guarda de onde o FS
    // veio p/ recusar montar outra origem por cima).
    let source_static: &'static str = match source {
        "/dev/vda" => "/dev/vda",
        "/dev/vda1" => "/dev/vda1",
        "/dev/vda2" => "/dev/vda2",
        "/dev/vda3" => "/dev/vda3",
        "/dev/vda4" => "/dev/vda4",
        "/dev/usbblk" => "/dev/usbblk",
        "/dev/usbblk1" => "/dev/usbblk1",
        "/dev/usbblk2" => "/dev/usbblk2",
        "/dev/usbblk3" => "/dev/usbblk3",
        "/dev/usbblk4" => "/dev/usbblk4",
        _ => return -19, // ENODEV: origem desconhecida
    };
    unsafe {
        if !MOUNT_TABLE[id].used {
            return -22;
        }
        if MOUNT_TABLE[id].home_mounted {
            return -16; // EBUSY
        }
        if crate::ext2::mounted_global() {
            // Ja montado (outro namespace montou antes): so
            // compartilha se for a mesma origem.
            if crate::ext2::mounted_source() == Some(source_static) {
                MOUNT_TABLE[id].home_mounted = true;
                HOME_MOUNT_REFS += 1;
                return 0;
            }
            return -16; // EBUSY: /home ja montado de outra origem
        }
        let r = match source_static {
            "/dev/vda" => {
                crate::block::select_virtio();
                crate::ext2::mount()
            }
            "/dev/usbblk" => match crate::mbr::find_data_partition() {
                Ok(lba) => {
                    crate::block::select_usb(lba);
                    crate::ext2::mount()
                }
                Err(e) => e,
            },
            // Particao escolhida (§2.8): o offset vem do cache de
            // particoes (partprobe ja rodou, ou a primeira leitura
            // carrega). Particao inexistente: ENODEV.
            _ => {
                let (disk, n) = if let Some(rest) = source_static.strip_prefix("/dev/usbblk") {
                    (crate::mbr::Disk::Usb, rest.parse::<u8>().unwrap_or(0))
                } else if let Some(rest) = source_static.strip_prefix("/dev/vda") {
                    (crate::mbr::Disk::Vda, rest.parse::<u8>().unwrap_or(0))
                } else {
                    return -19;
                };
                match crate::mbr::partition(disk, n) {
                    Some(p) => {
                        match disk {
                            crate::mbr::Disk::Usb => {
                                crate::block::select_usb(p.start_lba)
                            }
                            crate::mbr::Disk::Vda => {
                                crate::block::select_virtio_part(p.start_lba)
                            }
                        }
                        crate::ext2::mount()
                    }
                    None => -19, // ENODEV: sem essa particao
                }
            }
        };
        if r != 0 {
            crate::block::select_virtio();
            return r;
        }
        // Origem exata (a particao, nao so o disco) p/ o EBUSY de
        // montar outra origem por cima ser preciso.
        crate::ext2::set_mounted_from(source_static);
        crate::serial_write_str("[MOUNT] /home de=");
        crate::serial_write_str(source_static);
        crate::serial_write_str("\n");
        MOUNT_TABLE[id].home_mounted = true;
        HOME_MOUNT_REFS += 1;
    }
    0
}

/// umount2(2) de /home no namespace atual. -22 (EINVAL) se nao
/// montado neste namespace. O ext2 real so desmonta quando o
/// ultimo namespace com /home some.
pub fn umount_home() -> i32 {
    ensure_init();
    let id = current_mount();
    if id >= MAX_NS {
        return -22;
    }
    unsafe {
        if !MOUNT_TABLE[id].used || !MOUNT_TABLE[id].home_mounted {
            return -22; // EINVAL
        }
        MOUNT_TABLE[id].home_mounted = false;
        if HOME_MOUNT_REFS > 0 {
            HOME_MOUNT_REFS -= 1;
        }
        if HOME_MOUNT_REFS == 0 {
            return crate::ext2::unmount();
        }
    }
    0
}

/// unshare(2) no processo atual: cria namespaces novos (copia dos
/// atuais) p/ os bits pedidos. `flags` so pode ter NEWUTS/NEWNS
/// (outros bits ja foram rejeitados no arm). Exige CAP_SYS_ADMIN.
/// 0 ou -errno (EACCES sem privilegio, ENOMEM sem slot livre).
pub fn unshare_current(new_uts: bool, new_mount: bool) -> i64 {
    if !crate::caps::capable(crate::caps::CAP_SYS_ADMIN) {
        return -1; // EPERM
    }
    let p = current_pcb();
    if p.is_null() {
        return -2;
    }
    // Aloca antes de trocar (falha limpa: nada muda).
    let mut nu = NS_NONE;
    let mut nm = NS_NONE;
    if new_uts {
        match alloc_uts_copy(unsafe { (*p).uts_ns }) {
            Some(id) => nu = id,
            None => return -12, // ENOMEM
        }
    }
    if new_mount {
        match alloc_mount_copy(unsafe { (*p).mount_ns }) {
            Some(id) => nm = id,
            None => {
                if nu != NS_NONE {
                    release_uts(nu);
                }
                return -12;
            }
        }
    }
    unsafe {
        if nu != NS_NONE {
            release_uts((*p).uts_ns);
            (*p).uts_ns = nu;
        }
        if nm != NS_NONE {
            release_mount((*p).mount_ns);
            (*p).mount_ns = nm;
        }
    }
    0
}

/// Pre-aloca namespaces novos p/ o filho do clone (antes do fork):
/// devolve (uts, mount), NS_NONE onde nao pediu. O chamador solta
/// com release_* se o fork falhar, ou entrega ao filho com
/// adopt_preallocated().
pub fn prealloc_for_clone(new_uts: bool, new_mount: bool) -> (usize, usize) {
    let p = current_pcb();
    if p.is_null() {
        return (NS_NONE, NS_NONE);
    }
    let mut nu = NS_NONE;
    let mut nm = NS_NONE;
    unsafe {
        if new_uts {
            match alloc_uts_copy((*p).uts_ns) {
                Some(id) => nu = id,
                None => return (NS_NONE, NS_NONE),
            }
        }
        if new_mount {
            match alloc_mount_copy((*p).mount_ns) {
                Some(id) => nm = id,
                None => {
                    if nu != NS_NONE {
                        release_uts(nu);
                    }
                    return (NS_NONE, NS_NONE);
                }
            }
        }
    }
    (nu, nm)
}

/// Entrega os namespaces pre-alocados ao filho do clone (apos o
/// fork, que compartilhou os do pai): solta as refs compartilhadas
/// e aponta o filho p/ os novos.
pub fn adopt_preallocated(child_pid: usize, uts: usize, mount: usize) {
    let child = unsafe { process::find_pid(child_pid) };
    if child.is_null() {
        return;
    }
    unsafe {
        if uts != NS_NONE {
            release_uts((*child).uts_ns);
            (*child).uts_ns = uts;
        }
        if mount != NS_NONE {
            release_mount((*child).mount_ns);
            (*child).mount_ns = mount;
        }
    }
}
