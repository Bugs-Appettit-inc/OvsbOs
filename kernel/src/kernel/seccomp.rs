// OvsbOS ORRA - seccomp (Fase 8 item 34).
//
// Seccomp compativel com o Linux (seccomp(2) 317, prctl
// PR_SET_SECCOMP 22 / PR_GET_SECCOMP 21): modo strict (so
// read/write/_exit/rt_sigreturn) e modo filter (programa cBPF
// classico sobre struct seccomp_data). Herdado no fork, mantido no
// execve (como o Linux). Instalar um filtro exige no_new_privs ou
// CAP_SYS_ADMIN (a regra do Linux).
//
// Interpretador: subconjunto do cBPF suficiente p/ filtros reais
// (o padrao do libseccomp e do systemd):
//   - LD_W_ABS (0x20): nr (off 0), arch (off 4, 0xC000003E),
//     args[i] low/high (off 16+8i / 20+8i, i<6). Offsets fora do
//     seccomp_data devolvem 0. Offset 8 (instruction_pointer) NAO
//     e suportado (devolve 0 — limitacao documentada).
//   - LD_IMM (0x00), LDX_IMM (0x01), LDX_LEN (0x81).
//   - ALU K/X (0x04/0x0c): ADD/SUB/MUL/DIV (div por zero -> 0)/
//     OR/AND/LSH/RSH/NEG/XOR.
//   - JMP JA (0x05), JEQ/JGT/JGE/JSET K (0x15/0x25/0x35/0x45) e
//     X (0x1d/0x2d/0x3d/0x4d).
//   - MISC TAX (0x07) / TXA (0x87).
//   - RET_K (0x06) / RET_A (0x16).
// Acoes (linux/seccomp.h): ALLOW, KILL_PROCESS/KILL_THREAD (o
// processo morre com SIGKILL, waitpid ve WIFSIGNALED), TRAP
// (SIGSYS entregue; a syscall devolve -ENOSYS), ERRNO (devolve
// -errno; data 0 -> EPERM), LOG (allow + log no serial), TRACE /
// USER_NOTIF (sem tracer/listener: -ENOSYS).
//
// Validacao na instalacao: 1..=4096 instrucoes, ultimo RET, saltos
// dentro do programa, opcodes conhecidos; senao EINVAL. Teto de
// passos (100k) contra loop infinito no filtro (o processo que
// instala o filtro e o prejudicado, mas o teto protege o resto do
// sistema — um filtro em loop travaria o scheduler cooperativo).
// Flag TSYNC e LOG sao aceitas (no-op: um thread so / log no
// serial); SPEC_ALLOW e NEW_LISTENER -> EINVAL.
//
// O modo strict permite read(0), write(1), _exit(60) e
// rt_sigreturn(15) — exit_group(231) NAO (a regra do Linux; o
// _exit() do musl usa exit_group, entao um programa em strict tem
// que sair com a syscall 60 crua — ver sectest).
//
// **Caminho do Codigo:** `src/kernel/seccomp.rs`
// **Depende de:** [process.rs](process.rs.md) (PCB: seccomp_mode +
//   seccomp_filter), [syscall.rs](syscall.rs.md) (die_by_signal p/
//   o KILL), [caps.rs](caps.rs.md) (CAP_SYS_ADMIN p/ instalar)
// **E dependencia de:** [../compat/linux/syscalls.rs](../compat/linux/syscalls.rs.md)
//   (seccomp(2), prctl, o gancho em linux_syscall_dispatch)

use alloc::sync::Arc;
use alloc::vec::Vec;
use crate::process;

pub const SECCOMP_MODE_DISABLED: u32 = 0;
pub const SECCOMP_MODE_STRICT: u32 = 1;
pub const SECCOMP_MODE_FILTER: u32 = 2;

/// SECCOMP_SET_MODE_* (linux/seccomp.h).
pub const SECCOMP_SET_MODE_STRICT: u64 = 0;
pub const SECCOMP_SET_MODE_FILTER: u64 = 1;

/// Flags de SECCOMP_SET_MODE_FILTER.
pub const SECCOMP_FILTER_FLAG_TSYNC: u64 = 1;
pub const SECCOMP_FILTER_FLAG_LOG: u64 = 1 << 1;

/// arch x86-64 (AUDIT_ARCH_X86_64).
pub const SECCOMP_ARCH_X86_64: u32 = 0xC000_003E;

/// Uma instrucao cBPF (struct sock_filter, 8 bytes).
#[derive(Clone, Copy, Debug)]
pub struct SockFilter {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

/// Programa instalado (compartilhado pai/filho no fork via Arc).
pub struct SeccompFilter {
    pub prog: Vec<SockFilter>,
}

/// Resultado da checagem de uma syscall.
pub enum Action {
    Allow,
    Errno(u32),
    Kill,
    Trap,
}

const BPF_MAXINSNS: usize = 4096;
const MAX_STEPS: usize = 100_000;

/// Strict: as unicas syscalls permitidas (Linux: read, write,
/// _exit, rt_sigreturn — exit_group NAO entra).
fn strict_allows(nr: u64) -> bool {
    matches!(nr, 0 | 1 | 15 | 60)
}

/// Checa a syscall `nr` (args a1..a6) contra o seccomp do processo
/// atual. Sem seccomp (modo 0) ou sem PCB: Allow.
pub fn check_current(nr: u64, args: [u64; 6]) -> Action {
    let pcb = unsafe { process::current_pcb_pub() };
    if pcb.is_null() {
        return Action::Allow;
    }
    unsafe {
        match (*pcb).seccomp_mode {
            SECCOMP_MODE_STRICT => {
                if strict_allows(nr) {
                    Action::Allow
                } else {
                    Action::Kill
                }
            }
            SECCOMP_MODE_FILTER => match (*pcb).seccomp_filter.clone() {
                Some(f) => run_filter(&f, nr, args),
                None => Action::Allow, // nao devia acontecer
            },
            _ => Action::Allow,
        }
    }
}

/// Decodifica o valor de retorno do filtro p/ uma acao.
fn decode_action(ret: u32) -> Action {
    match ret & 0xffff_0000 {
        0x7fff_0000 => Action::Allow, // SECCOMP_RET_ALLOW
        0x8000_0000 => Action::Kill,  // SECCOMP_RET_KILL_PROCESS
        0x0000_0000 => Action::Kill,  // SECCOMP_RET_KILL_THREAD
        0x0003_0000 => Action::Trap,  // SECCOMP_RET_TRAP
        0x0005_0000 => {
            // SECCOMP_RET_ERRNO: data 0 -> EPERM.
            let e = ret & 0xffff;
            Action::Errno(if e == 0 { 1 } else { e })
        }
        0x7ffc_0000 => {
            // SECCOMP_RET_LOG: permite (o log vai no serial).
            crate::serial_write_str("[SECCOMP] LOG nr=?\n");
            Action::Allow
        }
        _ => Action::Errno(38), // TRACE / USER_NOTIF: sem tracer
    }
}

/// Roda o programa cBPF. `nr` e os args formam o seccomp_data.
fn run_filter(f: &SeccompFilter, nr: u64, args: [u64; 6]) -> Action {
    let prog = &f.prog;
    let mut a: u32 = 0;
    let mut x: u32 = 0;
    let mut pc: usize = 0;
    let mut steps: usize = 0;
    while pc < prog.len() {
        steps += 1;
        if steps > MAX_STEPS {
            return Action::Kill;
        }
        let ins = prog[pc];
        let code = ins.code;
        let cls = code & 0x07;
        match cls {
            0x00 => {
                // BPF_LD.
                match code {
                    0x20 => {
                        // LD_W_ABS.
                        a = match ins.k {
                            0 => nr as u32,
                            4 => SECCOMP_ARCH_X86_64,
                            k if (16..64).contains(&k) && (k - 16) % 8 == 0 => {
                                args[((k - 16) / 8) as usize] as u32
                            }
                            k if (20..64).contains(&k) && (k - 20) % 8 == 0 => {
                                (args[((k - 20) / 8) as usize] >> 32) as u32
                            }
                            _ => 0,
                        };
                        pc += 1;
                    }
                    0x00 => {
                        // LD_IMM.
                        a = ins.k;
                        pc += 1;
                    }
                    _ => return Action::Kill,
                }
            }
            0x01 => {
                // BPF_LDX.
                match code {
                    0x01 => {
                        // LDX_IMM.
                        x = ins.k;
                        pc += 1;
                    }
                    0x81 => {
                        // LDX_LEN.
                        x = prog.len() as u32;
                        pc += 1;
                    }
                    _ => return Action::Kill,
                }
            }
            0x02 => {
                // BPF_ST / STX: sem memoria — nao usado em seccomp.
                return Action::Kill;
            }
            0x04 | 0x0c => {
                // BPF_ALU (K=0x04, X=0x0c).
                let src = if code & 0x08 != 0 { x } else { ins.k };
                let op = code & 0xf0;
                a = match op {
                    0x00 => a.wrapping_add(src), // ADD
                    0x10 => a.wrapping_sub(src), // SUB
                    0x20 => a.wrapping_mul(src), // MUL
                    0x30 => {
                        // DIV: div por zero -> 0.
                        if src == 0 {
                            0
                        } else {
                            a / src
                        }
                    }
                    0x40 => a | src, // OR
                    0x50 => a & src, // AND
                    0x60 => a.wrapping_shl(src & 31), // LSH
                    0x70 => a.wrapping_shr(src & 31), // RSH
                    0x80 => a.wrapping_neg(), // NEG (ignora src)
                    0xa0 => a ^ src, // XOR
                    _ => return Action::Kill,
                };
                pc += 1;
            }
            0x05 => {
                // BPF_JMP.
                match code {
                    0x05 => {
                        // JA.
                        pc += 1 + ins.k as usize;
                    }
                    0x15 | 0x25 | 0x35 | 0x45 | 0x1d | 0x2d | 0x3d | 0x4d => {
                        let v = if code & 0x08 != 0 { x } else { ins.k };
                        let cond = match code & 0xf0 {
                            0x10 => a == v, // JEQ
                            0x20 => a > v,  // JGT
                            0x30 => a >= v, // JGE
                            0x40 => a & v != 0, // JSET
                            _ => return Action::Kill,
                        };
                        pc += 1 + if cond { ins.jt as usize } else { ins.jf as usize };
                    }
                    _ => return Action::Kill,
                }
            }
            0x06 => {
                // BPF_RET.
                match code {
                    0x06 => return decode_action(ins.k), // RET_K
                    0x16 => return decode_action(a),     // RET_A
                    _ => return Action::Kill,
                }
            }
            0x07 => {
                // BPF_MISC.
                match code {
                    0x07 => x = a, // TAX
                    0x87 => a = x, // TXA
                    _ => return Action::Kill,
                }
                pc += 1;
            }
            _ => return Action::Kill,
        }
    }
    // Caiu do fim sem RET (a validacao barra, mas por seguranca).
    Action::Kill
}

/// Valida um programa: tamanho, ultimo RET, saltos dentro, opcodes
/// conhecidos. Devolve Err(errno) ou Ok(()).
fn validate(prog: &[SockFilter]) -> Result<(), i64> {
    if prog.is_empty() || prog.len() > BPF_MAXINSNS {
        return Err(-22); // EINVAL
    }
    let last = prog[prog.len() - 1];
    if last.code & 0x07 != 0x06 {
        return Err(-22); // ultimo tem que ser RET
    }
    for (i, ins) in prog.iter().enumerate() {
        let code = ins.code;
        let cls = code & 0x07;
        let ok = match cls {
            0x00 => matches!(code, 0x20 | 0x00),
            0x01 => matches!(code, 0x01 | 0x81),
            0x04 | 0x0c => matches!(code & 0xf0, 0x00 | 0x10 | 0x20 | 0x30 | 0x40 | 0x50 | 0x60 | 0x70 | 0x80 | 0xa0),
            0x05 => {
                if code == 0x05 {
                    true
                } else {
                    matches!(code, 0x15 | 0x25 | 0x35 | 0x45 | 0x1d | 0x2d | 0x3d | 0x4d)
                }
            }
            0x06 => matches!(code, 0x06 | 0x16),
            0x07 => matches!(code, 0x07 | 0x87),
            _ => false,
        };
        if !ok {
            return Err(-22);
        }
        // Saltos tem que cair dentro do programa.
        if cls == 0x05 {
            if code == 0x05 {
                if i + 1 + ins.k as usize >= prog.len() {
                    return Err(-22);
                }
            } else {
                if i + 1 + ins.jt as usize >= prog.len()
                    || i + 1 + ins.jf as usize >= prog.len()
                {
                    return Err(-22);
                }
            }
        }
    }
    Ok(())
}

/// Instala o modo strict no processo atual. 0 ou -errno.
pub fn install_strict() -> i64 {
    let pcb = unsafe { process::current_pcb_pub() };
    if pcb.is_null() {
        return -2;
    }
    unsafe {
        (*pcb).seccomp_mode = SECCOMP_MODE_STRICT;
        (*pcb).seccomp_filter = None;
    }
    0
}

/// Instala um filtro a partir de `fprog_ptr` (struct sock_fprog do
/// usuario: u16 len + u64 ptr p/ sock_filter[]). 0 ou -errno.
/// Exige no_new_privs ou CAP_SYS_ADMIN (a regra do Linux).
/// Flags: TSYNC e LOG aceitos (no-op); o resto -> EINVAL.
pub fn install_filter(fprog_ptr: usize, flags: u64) -> i64 {
    if flags & !(SECCOMP_FILTER_FLAG_TSYNC | SECCOMP_FILTER_FLAG_LOG) != 0 {
        return -22;
    }
    let pcb = unsafe { process::current_pcb_pub() };
    if pcb.is_null() {
        return -2;
    }
    unsafe {
        if !(*pcb).no_new_privs && !crate::caps::capable(crate::caps::CAP_SYS_ADMIN) {
            return -13; // EACCES
        }
    }
    if !crate::syscall::user_range_ok(fprog_ptr, 16) {
        return -14;
    }
    let (len, prog_ptr) = unsafe {
        (
            *(fprog_ptr as *const u16) as usize,
            *(fprog_ptr as *const u64).add(1) as usize,
        )
    };
    if len == 0 || len > BPF_MAXINSNS {
        return -22;
    }
    if !crate::syscall::user_range_ok(prog_ptr, len * 8) {
        return -14;
    }
    let mut prog = Vec::with_capacity(len);
    for i in 0..len {
        let raw = unsafe { *((prog_ptr + i * 8) as *const u64) };
        prog.push(SockFilter {
            code: (raw & 0xffff) as u16,
            jt: ((raw >> 16) & 0xff) as u8,
            jf: ((raw >> 24) & 0xff) as u8,
            k: (raw >> 32) as u32,
        });
    }
    if let Err(e) = validate(&prog) {
        return e;
    }
    let filter = Arc::new(SeccompFilter { prog });
    unsafe {
        (*pcb).seccomp_filter = Some(filter);
        (*pcb).seccomp_mode = SECCOMP_MODE_FILTER;
    }
    0
}

/// prctl PR_SET_SECCOMP (22): arg2 = modo (1=strict, 2=filter),
/// arg3 = fprog p/ o filtro. 0 ou -errno.
pub fn prctl_set(mode: u64, arg: usize) -> i64 {
    match mode {
        SECCOMP_SET_MODE_STRICT => install_strict(),
        SECCOMP_SET_MODE_FILTER => install_filter(arg, 0),
        _ => -22,
    }
}
