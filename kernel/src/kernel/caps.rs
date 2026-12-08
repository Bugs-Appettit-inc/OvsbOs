// OvsbOS ORRA - Capabilities POSIX (Fase 8 item 34).
//
// Subconjunto compativel com o Linux (capabilities(7), capget(2),
// capset(2), prctl PR_CAPBSET_*): cada processo tem quatro conjuntos
// de 41 bits (CAP_LAST_CAP=40) — efetivo, permitido, herdavel e
// limitante (bounding). O root nasce com tudo (CAP_FULL); o login /
// setuid p/ nao-root limpa permitido+efetivo (salvo keepcaps).
//
// O que existe aqui:
//   - capget(125)/capset(126) (versao 3), prctl PR_CAPBSET_READ (23)
//     / PR_CAPBSET_DROP (24), PR_SET_KEEPCAPS (8) / PR_GET_KEEPCAPS (7).
//   - Transformacao no execve (execve_load): como o Linux, sem
//     capabilities de arquivo (nao ha xattr security.capability):
//     com ruid==0 ou euid==0 (root ou binario setuid-root) o conjunto
//     de arquivo e tratado como cheio; senao, permitido' =
//     (herdavel & limitante). Com no_new_privs, permitido' =
//     permitido & limitante e efetivo' = 0.
//   - `capable(cap)`: o teste de privilegio — o efetivo do processo
//     atual tem o bit. Substitui o `euid == 0` nos pontos que o
//     Linux protege por capability: kill (CAP_KILL), mount/umount
//     (CAP_SYS_ADMIN), reboot (CAP_SYS_BOOT), sethostname/
//     setdomainname (CAP_SYS_ADMIN), settimeofday (CAP_SYS_TIME),
//     setuid/setgid (CAP_SETUID/CAP_SETGID), permissoes da VFS
//     (CAP_DAC_OVERRIDE em perm_ok). O euid 0 continua passando
//     nesses pontos porque o root tem o efetivo cheio — o `euid==0`
//     restante em do_kill/perm_ok e redundancia defensiva.
//   - capset exige CAP_SETPCAP no efetivo p/ subir o permitido
//     alem de (permitido | herdavel) ou p/ mexer noutro processo;
//     sem ele: permitido' ⊆ permitido, herdavel' ⊆ herdavel |
//     permitido, efetivo' ⊆ permitido'; e permitido' ⊆ limitante
//     (o limitante e o teto — sem ele o DROP do bounding nao
//     seguraria nada).
//
// O que NAO existe (documentado, nao silencioso):
//   - capabilities de arquivo (xattr security.capability): nao ha
//     xattr no initramfs/ext2; o privilegio de um binario vem do
//     bit setuid (root) como acima.
//   - ambient (PR_CAP_AMBIENT 47/48): retorna ENOSYS no prctl.
//   - CAP_SETFCAP (mudar caps de arquivo): sem arquivo p/ mudar.
//
// **Caminho do Codigo:** `src/kernel/caps.rs`
// **Depende de:** [process.rs](process.rs.md) (PCB: os 4 conjuntos +
//   keep_caps), [syscall.rs](syscall.rs.md) (execve_load aplica a
//   transformacao)
// **E dependencia de:** [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md)
//   (capget/capset, prctl, enforcement nos arms)

use crate::process;

// --- Numeros (linux/capability.h) ---

pub const CAP_CHOWN: u32 = 0;
pub const CAP_DAC_OVERRIDE: u32 = 1;
pub const CAP_DAC_READ_SEARCH: u32 = 2;
pub const CAP_FOWNER: u32 = 3;
pub const CAP_FSETID: u32 = 4;
pub const CAP_KILL: u32 = 5;
pub const CAP_SETGID: u32 = 6;
pub const CAP_SETUID: u32 = 7;
pub const CAP_SETPCAP: u32 = 8;
pub const CAP_NET_BIND_SERVICE: u32 = 10;
pub const CAP_NET_RAW: u32 = 13;
pub const CAP_SYS_CHROOT: u32 = 18;
pub const CAP_SYS_PTRACE: u32 = 19;
pub const CAP_SYS_ADMIN: u32 = 21;
pub const CAP_SYS_BOOT: u32 = 22;
pub const CAP_SYS_TIME: u32 = 25;
pub const CAP_MKNOD: u32 = 27;
pub const CAP_SETFCAP: u32 = 31;

/// Ultima capability valida (41 bits: 0..=40).
pub const CAP_LAST_CAP: u32 = 40;
/// Mascara com os 41 bits (0x1ffffffffff).
pub const CAP_FULL: u64 = (1u64 << 41) - 1;

pub fn cap_raised(set: u64, cap: u32) -> bool {
    cap <= CAP_LAST_CAP && (set >> cap) & 1 == 1
}

/// O processo atual tem `cap` no conjunto EFETIVO (o teste de
/// privilegio do Linux). Sem PCB (contexto de kernel): false.
pub fn capable(cap: u32) -> bool {
    let pcb = unsafe { process::current_pcb_pub() };
    if pcb.is_null() {
        return false;
    }
    unsafe { cap_raised((*pcb).cap_effective, cap) }
}

/// O processo `pcb` tem `cap` no efetivo. Null-safe (false).
pub fn capable_of(pcb: *mut process::PCB, cap: u32) -> bool {
    if pcb.is_null() {
        return false;
    }
    unsafe { cap_raised((*pcb).cap_effective, cap) }
}

/// Transformacao dos conjuntos no execve (execve_load, apos o bloco
/// do setuid/setgid — o euid/ruid ja sao os novos). Regras do
/// capabilities(7) sem capabilities de arquivo:
///   - root (ruid==0 ou euid==0): o conjunto de arquivo e tratado
///     como cheio (permitido' inclui tudo, efetivo' = permitido').
///   - senao: permitido' = (herdavel & limitante); efetivo' = 0.
///   - no_new_privs: permitido' = permitido & limitante, efetivo'=0
///     (os bits setuid do arquivo ja foram ignorados la em cima).
/// Herdavel e limitante nao mudam no execve.
pub fn apply_execve(pcb: *mut process::PCB) {
    if pcb.is_null() {
        return;
    }
    unsafe {
        if (*pcb).no_new_privs {
            (*pcb).cap_permitted &= (*pcb).cap_bounding;
            (*pcb).cap_effective = 0;
            return;
        }
        let root = (*pcb).uid == 0 || (*pcb).euid == 0;
        let file_permitted = if root { CAP_FULL } else { 0 };
        let permitted =
            ((*pcb).cap_inheritable & (*pcb).cap_bounding) | (file_permitted & (*pcb).cap_bounding);
        (*pcb).cap_permitted = permitted;
        (*pcb).cap_effective = if root { permitted } else { 0 };
    }
}

/// Efeito do setuid(uid) nos conjuntos (capabilities(7), "Effect of
/// user ID changes on capabilities"): se algum dos ruid/euid/suid era
/// 0 e depois da mudanca os tres sao != 0, o conjunto permitido e
/// limpo (salvo keepcaps) e o efetivo e sempre limpo. Chamar DEPOIS
/// de atualizar os uids, com os valores de antes. Devolve () — nao
/// falha.
pub fn apply_setuid(pcb: *mut process::PCB, old_euid: u32) {
    if pcb.is_null() {
        return;
    }
    unsafe {
        let was_root = old_euid == 0;
        let now_root =
            (*pcb).uid == 0 || (*pcb).euid == 0 || (*pcb).suid == 0;
        if was_root && !now_root {
            if !(*pcb).keep_caps {
                (*pcb).cap_permitted = 0;
            }
            (*pcb).cap_effective = 0;
        }
    }
}
