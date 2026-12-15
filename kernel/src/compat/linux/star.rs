// OvsbOS ORRA - Modo Linux de syscall: STAR/LSTAR (Fase 3, Reboot.md §8).
//
// Dois modos de syscall no ORRA:
//   - Nativo: `int 0x80`, numeros do Redondo (ver syscall.rs).
//   - Linux (este arquivo): camada `src/compat/linux/` que traduz numeros
//     Linux para o kernel nativo. Entrada pela instrucao `syscall` (nao
//     `int 0x80`), configurada pelos MSRs STAR/LSTAR — e dai que vem o
//     nome `star.rs`.
//
// Como funciona:
//   - `init()` programa EFER.SCE (habilita SYSCALL/SYSRET), STAR (seletores
//     de codigo), LSTAR (endereco do stub `linux_syscall_entry`, em
//     syscall_entry.asm) e FMASK (mascara IF na entrada).
//   - STAR: syscall CS = 0x08 (kernel), sysret CS base = 0x18. O SYSRET
//     deriva CS = base+16 (= 0x28|3) e SS = base+8 (= 0x20|3); por isso a
//     GDT tem um segmento de codigo Ring 3 DUPLICADO em 0x28 (boot.asm) —
//     com CS=0x18/SS=0x20 o SYSRET nao funcionaria (ele exige CS = SS+8).
//   - O stub `linux_syscall_entry` salva os registradores do usuario em
//     `linux_frame` (layout do `Frame` de syscall.rs) e o RIP/RFLAGS/RSP
//     em `linux_user_*` antes de chamar o dispatcher — fork/clone e
//     execve precisam deles (nao ha Frame no caminho `syscall`).
//   - `linux_syscall_dispatch` delega para `syscalls::linux_syscall_dispatch`
//     (a tabela de traducao Linux -> nativo, com o VFS minimo).
//   - TLS: `arch_prctl` SET_FS programa o MSR FS_BASE por processo
//     (PCB.fs_base); o escalonador reprograma o MSR a cada troca para um
//     processo user. Sem isso o musl (BusyBox) leria errno/TLS errado.

use crate::syscall;
use crate::tss;
use core::arch::asm;

const MSR_EFER: u32 = 0xC0000080;
const MSR_STAR: u32 = 0xC0000081;
const MSR_LSTAR: u32 = 0xC0000082;
const MSR_FMASK: u32 = 0xC0000084;
/// MSR da base do segmento FS (TLS do userland, arch_prctl SET_FS).
const MSR_FS_BASE: u32 = 0xC0000100;

/// Bit SCE do EFER (System Call Enable).
const EFER_SCE: u64 = 1;

/// Topo da stack do kernel para o stub `syscall` (lido por syscall_entry.asm).
#[no_mangle]
pub static mut linux_kernel_stack_top: usize = 0;

/// Frame da syscall Linux, salvo pelo stub (mesmo layout do `Frame` de
/// syscall.rs: r15..rax, vector). Lido por fork/clone no dispatcher.
/// O stub escreve antes de reordenar os argumentos; single-core e IF
/// mascarado na entrada, entao o estatico e seguro aqui.
#[no_mangle]
pub static mut linux_frame: [usize; 16] = [0; 16];

/// RIP do usuario no momento da instrucao `syscall` (rcx na entrada).
#[no_mangle]
pub static mut linux_user_rip: usize = 0;

/// RFLAGS do usuario no momento da instrucao `syscall` (r11 na entrada).
#[no_mangle]
pub static mut linux_user_rflags: usize = 0;

/// execve (Linux) deixou um alvo pendente para o stub: o `sysret` deve
/// usar este RIP/RSP em vez dos salvos na entrada (ver syscalls.rs).
#[no_mangle]
pub static mut linux_execve_pending: u64 = 0;
#[no_mangle]
pub static mut linux_execve_rip: usize = 0;
#[no_mangle]
pub static mut linux_execve_rsp: usize = 0;

/// rt_sigreturn deixou um alvo pendente para o stub: o `sysret` deve
/// usar este RIP/RSP/RFLAGS (restaurados do ucontext) em vez dos
/// salvos na entrada. Os registradores gerais sao restaurados do
/// `linux_frame` (atualizado por do_sigreturn).
#[no_mangle]
pub static mut linux_sigreturn_pending: u64 = 0;
#[no_mangle]
pub static mut linux_sigreturn_rip: usize = 0;
#[no_mangle]
pub static mut linux_sigreturn_rsp: usize = 0;
#[no_mangle]
pub static mut linux_sigreturn_rflags: usize = 0;

/// rt_sigreturn (syscall 15): restaura o contexto do ucontext do frame
/// rt. O restorer __restore_rt e chamado com o rsp na base do frame
/// (pretcode), entao o ucontext esta em rsp+8. Le o gregset, registra
/// o alvo p/ o stub (RIP/RSP/RFLAGS) e atualiza o `linux_frame` com
/// os registradores restaurados. Retorna 0 (o stub faz o sysret p/ o
/// contexto restaurado) ou -EFAULT se o ucontext for invalido.
pub fn do_sigreturn() -> u64 {
    // ucontext: uc_mcontext (sigcontext) em +40; greg i em +40+i*8.
    // REG_RIP=16, REG_RSP=15, REG_EFL=17.
    // O rsp na hora do syscall e sp+8 (o `ret` do handler ja desempilhou
    // o pretcode), e o ucontext esta em sp+8 — ou seja, uc == rsp
    // (NAO rsp+8). O erro anterior lia de sp+16 e restaurava lixo.
    let rsp = crate::syscall::linux_user_rsp();
    let uc = rsp;
    if !crate::syscall::user_range_ok(uc, 848) {
        return (-14i64) as u64;
    }
    let g = |reg: usize| -> usize {
        unsafe { *((uc + 40 + reg * 8) as *const usize) }
    };
    let rip = g(16);
    let ursp = g(15);
    let rflags = g(17);
    // RIP/RSP/RFLAGS validos (o handler pode ter desviado o RIP).
    if rip < 4096 || ursp < 4096 {
        return (-14i64) as u64;
    }
    // Atualiza o linux_frame global (o stub restaura os regs dele) e
    // a copia por processo (o scheduler salva/restaura por processo).
    // linux_frame: r15@0 r14@1 r13@2 r12@3 r11@4 r10@5 r9@6 r8@7
    // rdi@8 rsi@9 rbp@10 rbx@11 rdx@12 rcx@13 rax@14 vector@15.
    let frame: [usize; 16] = [
        g(7),  // r15
        g(6),  // r14
        g(5),  // r13
        g(4),  // r12
        g(3),  // r11
        g(2),  // r10
        g(1),  // r9
        g(0),  // r8
        g(8),  // rdi
        g(9),  // rsi
        g(10), // rbp
        g(11), // rbx
        g(12), // rdx
        g(14), // rcx
        g(13), // rax
        0x100, // vector: marcador "linux"
    ];
    unsafe {
        linux_frame = frame;
        linux_sigreturn_rip = rip;
        linux_sigreturn_rsp = ursp;
        linux_sigreturn_rflags = rflags | 0x202;
        linux_sigreturn_pending = 1;
    }
    let pcb = unsafe { crate::process::current_pcb_pub() };
    if !pcb.is_null() {
        unsafe {
            (*pcb).linux_frame = frame;
            (*pcb).linux_user_rip = rip;
            (*pcb).linux_user_rsp = ursp;
            (*pcb).linux_user_rflags = rflags | 0x202;
            // Restaura a máscara de sinais salva no ucontext (greg
            // oldmask, REG_OLDMASK=21) — era o que o handler tinha
            // antes da entrega. O bug antigo só limpava o bit do
            // SIGSEGV, deixando o sinal bloqueado para sempre depois
            // do primeiro handler (e qualquer outro bit que o
            // rt_sigprocmask tivesse setado ficava perdido).
            // Exceção: rt_sigsuspend — o handler acordou a suspensão
            // e o sigreturn restaura a máscara ANTERIOR à suspensão
            // (suspend_oldmask), não a da suspensão.
            (*pcb).sig_mask = if (*pcb).suspend_restore {
                (*pcb).suspend_restore = false;
                (*pcb).suspend_oldmask
            } else {
                *((uc + 40 + 21 * 8) as *const usize) as u64
            };
        }
    }
    0
}

// Stub em syscall_entry.asm (entrada da instrucao `syscall`).
extern "C" {
    fn linux_syscall_entry();
}

fn rdmsr(msr: u32) -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    }
    ((hi as u64) << 32) | lo as u64
}

fn wrmsr(msr: u32, value: u64) {
    let lo = value as u32;
    let hi = (value >> 32) as u32;
    unsafe {
        asm!("wrmsr", in("ecx") msr, in("eax") lo, in("edx") hi, options(nomem, nostack, preserves_flags));
    }
}

/// Programa o MSR FS_BASE (TLS do processo user atual).
/// Chamar em Ring 0: o escalonador (process.rs) a cada troca para um
/// processo user, e o execve ao trocar de imagem (FS_BASE volta a 0).
pub fn set_fs_base(base: usize) {
    wrmsr(MSR_FS_BASE, base as u64);
}

/// Le o MSR FS_BASE atual (TLS do processo user atual) — para o
/// arch_prctl ARCH_GET_FS do musl (Fase 5).
pub fn fs_base() -> usize {
    rdmsr(MSR_FS_BASE) as usize
}

/// Atualiza o topo da stack do kernel usada pelo stub `syscall`
/// (o scheduler chama isto a cada troca para um processo user, para
/// cada processo ter a sua stack de kernel — Fase 5).
pub fn set_linux_stack(top: usize) {
    unsafe {
        linux_kernel_stack_top = top;
    }
}

/// Programa EFER.SCE + STAR + LSTAR + FMASK para a instrucao `syscall`.
///
/// # Safety
/// Escreve MSRs e expoe a entrada `syscall` ao Ring 3. Chamar uma vez,
/// em Ring 0, depois de `tss::init()` (a stack do stub e o topo da irq_stack).
pub unsafe fn init() {
    linux_kernel_stack_top = tss::irq_stack_top();
    wrmsr(MSR_LSTAR, (linux_syscall_entry as *const () as usize) as u64);
    // STAR: bits 47:32 = CS do syscall (0x08, kernel);
    // bits 63:48 = base do sysret (0x18 -> CS 0x28|3, SS 0x20|3).
    wrmsr(MSR_STAR, (0x08u64 << 32) | (0x18u64 << 48));
    wrmsr(MSR_FMASK, 0x200); // mascara IF na entrada do `syscall`
    wrmsr(MSR_EFER, rdmsr(MSR_EFER) | EFER_SCE | (1 << 11)); // +NXE (mprotect sem EXEC)
}

/// Frame da syscall Linux atual (registradores do usuario, salvos pelo
/// stub). Usado por fork/clone, que nao tem Frame no caminho `syscall`.
pub fn user_frame() -> *const syscall::Frame {
    core::ptr::addr_of!(linux_frame) as *const [usize; 16] as *const syscall::Frame
}

/// Contexto de retorno do usuario no caminho `syscall`:
/// [RIP, CS, RFLAGS, RSP, SS] — para o frame de iretq do filho no fork.
/// CS/SS sao os seletores Ring 3 do iretq (0x1B/0x23); o pai volta por
/// sysret (0x2B/0x23), o filho entra por iretq — ambos validos.
pub fn user_ret_ctx() -> [usize; 5] {
    unsafe {
        [
            linux_user_rip,
            0x1B,
            linux_user_rflags,
            crate::syscall::linux_user_rsp(),
            0x23,
        ]
    }
}

/// Registra o alvo do execve (Linux) para o stub: apos o dispatcher, o
/// `sysret` usa este RIP/RSP (e RFLAGS 0x202) em vez dos salvos.
pub fn set_execve_target(rip: usize, rsp: usize) {
    unsafe {
        linux_execve_rip = rip;
        linux_execve_rsp = rsp;
        linux_execve_pending = 1;
        // Estado de registradores do execve (ABI do Linux): a imagem
        // nova comeca com os GPRs zerados. O stub restaura os GPRs
        // do linux_frame — que ainda tem os do processo ANTIGO (o
        // shell que chamou o execve: %rdx = envp, endereco da stack
        // dele). A glibc (_start) passa o %rdx como rtld_fini p/ o
        // __libc_start_main, que o registra via __cxa_atexit — e no
        // exit o __run_exit_handlers pula p/ esse endereco de stack
        // e morre com SIGSEGV (rip 0x47ffe18 = argv, visto no bigbin
        // de 100 MB e no hello estatico). O musl ignora o rtld_fini,
        // por isso os binarios do ORRA nunca viram o buraco. O
        // caminho int 0x80 (do_execve em syscall.rs) ja zera os GPRs
        // no Frame; este e o caminho `syscall` (o que o shell usa).
        // Zera os 15 GPRs (r15..rax, indices 0..14); o vector
        // (indice 15) fica. Copia por processo tambem: se o
        // scheduler trocar antes do sysret, o save/restore do
        // linux_frame preserva os zeros.
        for i in 0..15 {
            linux_frame[i] = 0;
        }
        let pcb = crate::process::current_pcb_pub();
        if !pcb.is_null() {
            for i in 0..15 {
                (*pcb).linux_frame[i] = 0;
            }
        }
    }
}

fn errno(e: i64) -> u64 {
    e as u64
}

/// Tradutor Linux -> nativo, chamado pelo stub `linux_syscall_entry`.
/// Assinatura System V (o stub reordena arg4 de r10 para rcx):
/// (num, a1, a2, a3, a4, a5, a6) -> retorno em rax (negativo = -errno).
/// A tabela vive em `syscalls.rs` (VFS minimo + traducao completa).
#[no_mangle]
pub extern "C" fn linux_syscall_dispatch(
    num: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
) -> u64 {
    let ret =
        crate::compat::linux::syscalls::linux_syscall_dispatch(num, a1, a2, a3, a4, a5, a6);
    // Sinais pendentes: entregues no retorno p/ Ring 3 (o stub faz o
    // sysret p/ o handler; o rt_sigreturn restaura o contexto salvo
    // no ucontext). O rt_sigreturn (num 15) NÃO passa aqui: ele usa
    // o caminho linux_sigreturn_pending do stub — entregar um sinal
    // sobre o contexto recém-restaurado pularia p/ o handler com o
    // ucontext já consumido. Sinais pendentes após o sigreturn são
    // entregues na próxima syscall ou IRQ.
    if num == 15 || num == 119 {
        return ret;
    }
    unsafe { crate::syscall::deliver_pending_linux(ret) }
}
