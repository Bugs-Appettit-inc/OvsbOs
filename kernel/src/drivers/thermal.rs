// OvsbOS ORRA - Temperatura da CPU via DTS (Digital Thermal Sensor).
//
// Fase 11 — segurança térmica no PC real (gabicnt-2, i3-3220 Ivy
// Bridge). Correção de escopo do usuário (2026-12-12): o aviso de
// superaquecimento é sobre o OVSB no hardware real, NÃO sobre o
// iDroid/celular.
//
// O que o OVSB fazia até aqui: NADA. Nenhum código lia temperatura,
// nenhum limite era verificado, nenhum desligamento por calor existia
// em software (grep por msr/thermal/throttle/temperature no kernel
// só achava os MSRs do STAR/syscall e comentários). As únicas
// proteções eram as do próprio chip (ver abaixo) — que continuam
// valendo e são o último recurso, não o plano.
//
// Como se lê (Intel SDM Vol. 3A §14.5, DTS):
//   - CPUID folha 6, EAX bit 0 = 1 → o processador tem DTS. Sem esse
//     bit, NÃO se lê MSR nenhum: no QEMU/TCG os MSRs térmicos não
//     existem e um `rdmsr` neles daria #GP (o kernel não tem
//     recuperação de #GP — travaria). O gate do CPUID é a segurança.
//   - IA32_THERM_STATUS (0x19C), bits 22:16 = leitura digital
//     (graus ABAIXO do TjMax); bit 31 = leitura válida; bit 0 =
//     PROCHOT ativo (chip em throttling); bit 4 = temperatura
//     crítica. Acima do TjMax a leitura satura em 0 — o DTS não
//     representa temperatura acima do TjMax.
//   - IA32_TEMPERATURE_TARGET (0x1A2), bits 23:16 = TjMax de
//     fábrica. No i3-3220 lê 105 °C (confirmado por HWiNFO/CPU-Z);
//     se o campo vier 0, usa-se 100 °C (padrão da Intel p/ o caso).
//   - IA32_PACKAGE_THERM_STATUS (0x1B1) existe mas não é lido aqui:
//     o sensor por núcleo (0x19C) basta p/ o aviso; o pacote é
//     follow-up.
//
// Proteção do chip vs. proteção do OVSB (i3-3220, TjMax 105 °C):
//   - PROCHOT/TCC (hardware, em 105 °C): o chip reduz clocks sozinho.
//   - THERMTRIP (hardware, ~TjMax + 20–25 °C, ≈125–130 °C): o chip
//     corta a energia sozinho, independente do SO. É o que impede o
//     dano físico — mas desliga o PC no meio do uso, sem aviso.
//   - O OVSB só AVISA (nesta fase): limites abaixo do TjMax, p/ o
//     usuário ventilar/desligar antes do hardware agir. Não há
//     desligamento automático por calor (o poweroff por ACPI nem
//     funciona no PC real ainda — endereço fixo do QEMU).
//
// Limites (validados contra o TjMax 105 °C do i3-3220):
//   - AVISO 85 °C: ~Tcontrol (a Intel recomenda ventoinhas a 100%
//     por volta de TjMax − 10..20 °C). 20 °C de margem p/ o TjMax.
//   - CRÍTICO 95 °C: 10 °C de margem p/ o throttling de hardware.
//     Acima daqui, cada grau é tempo emprestado do chip.
//
// O que esquenta no OVSB (auditoria 2026-12-12, ver
// docs/hardware-real-gaps.md §9):
//   - O kernel NÃO tem thread idle: a kpoll gira em loop apertado e
//     o escalonador volta p/ ela quando mais ninguém está Running —
//     a CPU nunca executa HLT em operação normal (só nos caminhos de
//     panic). No PC real isso é 100% de uso de um núcleo o tempo
//     todo, sem C-states e sem P-states (não há driver de frequência).
//   - xHCI por polling puro (sem IRQ) + PIT a 1000 Hz: barato por
//     chamada, mas somado ao giro da kpoll.
//   - Um processo user pode travar a CPU em 100% (`hog`) — o
//     escalonador preempta (quantum 10 ms) e o desktop continua
//     respondendo, mas o chip fica em carga máxima.
//   - Futuro (FORA do mínimo viável 2D/VESA): llvmpipe (rasterização
//     por software = CPU a 100% em todos os núcleos) e Mesa crocus
//     na HD 2500 (GPU real trabalhando). O nouveau na GT 610 NÃO
//     esquenta: sem reclocking em Fermi, a placa fica presa nos
//     clocks de boot (baixos) — lenta, mas fria.
//
// Carga máxima = Minecraft 1.7.10 (Fase 12), não o boot. O usuário
// quer performance máxima no hardware real p/ rodar o Minecraft:
// no QEMU a estimativa era 1–5 FPS (só prova de conceito) e o
// hardware real com 3D é a única config jogável. Minecraft é carga
// SUSTENTADA de CPU+GPU por horas (Java/HotSpot + render 3D), não
// pico curto — por isso o monitoramento lê também o sensor do
// pacote (0x1B1, que cobre a GPU on-die) e o watchdog só registra
// transições de nível (sem spam no serial em horas de jogo).
// Os limites (aviso 85 °C, crítico 95 °C) continuam válidos nesse
// cenário: são avisos, não limitadores — NENHUMA decisão térmica
// desta fase reduz performance (não há throttle, clock cap,
// desligamento nem downclock em software). O teto de performance
// continua sendo o do hardware + do driver 3D; o térmico só avisa
// antes do PROCHOT do chip (105 °C) entrar. Se um dia o cooler
// não aguentar o Minecraft por horas, a troca é explícita: ou
// melhora a ventilação, ou aceita o throttling do próprio chip —
// nunca um cap silencioso do OVSB.
// O caminho de performance é a HD 2500 integrada (crocus, com
// power management no Mesa). A GT 610 não dá performance máxima
// no OVSB (nouveau sem reclocking) e por isso não é o alvo térmico.
//
// Exposição: /proc/thermal (ver procfs.rs) + /bin/temp (userland).
// O watchdog (poll_tick) roda a cada leitura do /proc — sem hook no
// kmain/kpoll (main.rs está com os agentes da Fase 11; o hook de
// 1 linha p/ chamar poll_tick() no kpoll está documentado no fim
// deste arquivo como follow-up, não implementado aqui).
//
// **Caminho do Código:** `src/drivers/thermal.rs`
// **Depende de:** CPUID folha 6, MSRs 0x19C/0x1A2, pit.rs (now_ms),
//   serial (log de boot/transições).
// **E dependência de:** procfs.rs (/proc/thermal).

use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};

/// MSR do status térmico do núcleo (leitura do DTS).
const MSR_IA32_THERM_STATUS: u32 = 0x19C;
/// MSR do alvo de temperatura (TjMax de fábrica, bits 23:16).
const MSR_IA32_TEMPERATURE_TARGET: u32 = 0x1A2;
/// MSR do status térmico do pacote (mesmo layout do 0x19C: bits
/// 22:16 leitura, bit 31 válido). No Ivy Bridge a GPU integrada
/// (HD 2500) fica no MESMO die — quando o 3D trabalha, o pacote
/// esquenta mesmo com os núcleos frios. É o sensor que cobre o
/// cenário de carga máxima (Minecraft, Fase 12).
const MSR_IA32_PACKAGE_THERM_STATUS: u32 = 0x1B1;

/// Aviso: ventilar/desligar — 20 °C de margem p/ o TjMax (105 °C).
pub const WARN_C: i32 = 85;
/// Crítico: 10 °C de margem p/ o throttling de hardware (105 °C).
pub const CRIT_C: i32 = 95;
/// TjMax de fallback quando o MSR 0x1A2 vem zerado (padrão Intel).
const TJMAX_FALLBACK_C: u32 = 100;

/// Nível térmico atual: 0 = ok, 1 = aviso, 2 = crítico.
const LEVEL_OK: u8 = 0;
const LEVEL_WARN: u8 = 1;
const LEVEL_CRIT: u8 = 2;

/// Estado do watchdog (lido/escrito só pelo poll_tick).
static LAST_CHECK_MS: AtomicU64 = AtomicU64::new(0);
static LAST_LEVEL: AtomicU8 = AtomicU8::new(LEVEL_OK);
static BOOT_LOGGED: AtomicBool = AtomicBool::new(false);
static NO_SENSOR_LOGGED: AtomicBool = AtomicBool::new(false);

fn rdmsr(msr: u32) -> u64 {
    // Mesmo padrão de star.rs (rdmsr/wrmsr p/ FS_BASE/LSTAR).
    let lo: u32;
    let hi: u32;
    unsafe {
        core::arch::asm!(
            "rdmsr",
            in("ecx") msr,
            out("eax") lo,
            out("edx") hi,
            options(nomem, nostack, preserves_flags)
        );
    }
    ((hi as u64) << 32) | (lo as u64)
}

/// O processador tem DTS? (CPUID folha 6, EAX bit 0.) Sem ele, NÃO
/// se toca nos MSRs térmicos — ver o cabeçalho (QEMU/TCG dá #GP).
pub fn available() -> bool {
    let r = __cpuid(6);
    r.eax & 1 != 0
}

/// TjMax em °C (do MSR 0x1A2; fallback 100 °C se o campo vier 0) e
/// se o valor veio do MSR (`true`) ou do fallback (`false`).
pub fn tjmax_c() -> (u32, bool) {
    if !available() {
        return (TJMAX_FALLBACK_C, false);
    }
    let v = ((rdmsr(MSR_IA32_TEMPERATURE_TARGET) >> 16) & 0xFF) as u32;
    if v == 0 {
        (TJMAX_FALLBACK_C, false)
    } else {
        (v, true)
    }
}

/// Temperatura atual do núcleo 0 em °C, ou `None` sem sensor /
/// leitura inválida (bit 31 do 0x19C). Acima do TjMax o DTS satura
/// em 0 e a função devolve o próprio TjMax — é o teto representável.
pub fn core_temp_c() -> Option<i32> {
    if !available() {
        return None;
    }
    let status = rdmsr(MSR_IA32_THERM_STATUS);
    if status & (1 << 31) == 0 {
        return None; // leitura inválida
    }
    let (tjmax, _) = tjmax_c();
    let readout = ((status >> 16) & 0x7F) as i32;
    Some(tjmax as i32 - readout)
}

/// Temperatura do pacote em °C (MSR 0x1B1, mesmo layout do DTS),
/// ou `None` sem sensor / leitura inválida.
///
/// Por que existe: no Ivy Bridge a HD 2500 é on-die. Com o driver
/// 3D (crocus, Fase 12 / Minecraft), a GPU trabalha pesado e o
/// pacote esquenta mesmo com os núcleos em carga moderada — o
/// sensor por núcleo sozinho subestima o calor do die. No VESA 2D
/// (mínimo viável) a GPU fica parada e os dois sensores andam
/// juntos; com 3D, o pacote é o que denuncia o aquecimento da GPU.
/// O PROCHOT/TCC do chip usa a temperatura do pacote: se o pacote
/// bater no TjMax, o chip throttla CPU e GPU juntos.
pub fn package_temp_c() -> Option<i32> {
    // IA32_PACKAGE_THERM_STATUS so existe com CPUID.06H:EAX bit 6
    // (package thermal). DTS (bit 0) sozinho nao garante: ler o
    // MSR 0x1B1 sem o bit da #GP sem recuperacao.
    if !available() || __cpuid(6).eax & (1 << 6) == 0 {
        return None;
    }
    let status = rdmsr(MSR_IA32_PACKAGE_THERM_STATUS);
    if status & (1 << 31) == 0 {
        return None; // leitura inválida
    }
    let (tjmax, _) = tjmax_c();
    let readout = ((status >> 16) & 0x7F) as i32;
    Some(tjmax as i32 - readout)
}

/// Pior temperatura entre núcleo e pacote (a que manda no nível
/// térmico). O watchdog e o /proc usam esta: com 3D, o pacote pode
/// ser o mais quente; sem 3D, é o núcleo.
pub fn worst_temp_c() -> Option<i32> {
    match (core_temp_c(), package_temp_c()) {
        (Some(c), Some(p)) => Some(c.max(p)),
        (Some(c), None) => Some(c),
        (None, Some(p)) => Some(p),
        (None, None) => None,
    }
}

/// PROCHOT ativo (bit 0 do 0x19C): o chip já está em throttling.
pub fn prochot_active() -> bool {
    if !available() {
        return false;
    }
    rdmsr(MSR_IA32_THERM_STATUS) & 1 != 0
}

/// Temperatura crítica (bit 4 do 0x19C): acima do TjMax.
pub fn critical_active() -> bool {
    if !available() {
        return false;
    }
    rdmsr(MSR_IA32_THERM_STATUS) & (1 << 4) != 0
}

/// Nível térmico p/ uma temperatura: ok / aviso / crítico.
pub fn level_for(temp_c: i32) -> u8 {
    if temp_c >= CRIT_C {
        LEVEL_CRIT
    } else if temp_c >= WARN_C {
        LEVEL_WARN
    } else {
        LEVEL_OK
    }
}

/// Nome do nível p/ o /proc e o `temp`.
pub fn level_name(level: u8) -> &'static str {
    match level {
        LEVEL_WARN => "aviso",
        LEVEL_CRIT => "critico",
        _ => "ok",
    }
}

fn log_temp(prefix: &str, temp: i32) {
    crate::serial_write_str("[THERMAL] ");
    crate::serial_write_str(prefix);
    crate::serial_write_str(" temp=");
    if temp < 0 {
        crate::serial_write_str("-");
        crate::serial_write_num((-temp) as usize);
    } else {
        crate::serial_write_num(temp as usize);
    }
    crate::serial_write_str("C (aviso ");
    crate::serial_write_num(WARN_C as usize);
    crate::serial_write_str("C, critico ");
    crate::serial_write_num(CRIT_C as usize);
    crate::serial_write_str("C, TjMax ");
    let (tjmax, _) = tjmax_c();
    crate::serial_write_num(tjmax as usize);
    crate::serial_write_str("C)\n");
}

/// Watchdog térmico (best-effort, sem alocação, sem lock).
///
/// Lê a temperatura no máximo 1×/s e registra no serial (a) a
/// primeira leitura válida, (b) cada subida de nível e (c) cada
/// volta p/ um nível mais baixo. Chamado a cada leitura do
/// /proc/thermal (ver procfs.rs) — sem hook no kmain/kpoll.
///
/// FOLLOW-UP (não feito aqui p/ não tocar no main.rs, que está com
/// os agentes da Fase 11): chamar `thermal::poll_tick()` no loop da
/// kpoll (kernel/src/kernel/main.rs, junto com o flush de 10 Hz) —
/// aí o aviso passa a ser automático mesmo sem ninguém ler o /proc.
pub fn poll_tick() {
    let now = crate::drivers::pit::now_ms();
    let last = LAST_CHECK_MS.load(Ordering::Relaxed);
    if last != 0 && now.wrapping_sub(last) < 1000 {
        return;
    }
    LAST_CHECK_MS.store(now, Ordering::Relaxed);

    let Some(temp) = worst_temp_c() else {
        if !NO_SENSOR_LOGGED.swap(true, Ordering::Relaxed) {
            crate::serial_write_str("[THERMAL] sem sensor DTS (CPU sem DTS ou QEMU)\n");
        }
        return;
    };
    if !BOOT_LOGGED.swap(true, Ordering::Relaxed) {
        let (tjmax, from_msr) = tjmax_c();
        crate::serial_write_str("[THERMAL] sensor DTS TjMax=");
        crate::serial_write_num(tjmax as usize);
        crate::serial_write_str(if from_msr { "C (MSR) temp=" } else { "C (padrao) temp=" });
        if temp < 0 {
            crate::serial_write_str("-");
            crate::serial_write_num((-temp) as usize);
        } else {
            crate::serial_write_num(temp as usize);
        }
        crate::serial_write_str("C\n");
    }
    let level = level_for(temp);
    let prev = LAST_LEVEL.load(Ordering::Relaxed);
    if level != prev {
        LAST_LEVEL.store(level, Ordering::Relaxed);
        match level {
            LEVEL_CRIT => {
                log_temp("CRITICO — desligue ou ventile o PC!", temp);
            }
            LEVEL_WARN => {
                log_temp("AVISO — temperatura alta.", temp);
            }
            _ => {
                log_temp("temperatura voltou ao normal.", temp);
            }
        }
    }
}

/// Conteúdo do /proc/thermal (uma linha `chave: valor` por linha).
/// Sem sensor, só as duas primeiras linhas — o `temp` e o proctest
/// aceitam os dois casos (não é erro: no QEMU não há DTS).
pub fn write_proc(w: &mut impl core::fmt::Write) {
    let _ = w.write_str("sensor: DTS\n");
    if !available() {
        let _ = w.write_str("available: no\n");
        return;
    }
    let _ = w.write_str("available: yes\n");
    let (tjmax, from_msr) = tjmax_c();
    let _ = write!(w, "tjmax_c: {}\n", tjmax);
    let _ = write!(w, "tjmax_fonte: {}\n", if from_msr { "MSR" } else { "padrao" });
    match (core_temp_c(), package_temp_c()) {
        (None, None) => {
            let _ = w.write_str("temperature_c: invalid\n");
        }
        (core, package) => {
            // temperature_c = a pior das duas (é a que manda no
            // nível). core_c/package_c separados p/ diagnóstico:
            // com 3D (Minecraft, Fase 12), o pacote denuncia a GPU.
            match core {
                Some(c) => {
                    let _ = write!(w, "core_c: {}\n", c);
                }
                None => {
                    let _ = w.write_str("core_c: invalid\n");
                }
            }
            match package {
                Some(p) => {
                    let _ = write!(w, "package_c: {}\n", p);
                }
                None => {
                    let _ = w.write_str("package_c: invalid\n");
                }
            }
            let temp = match (core, package) {
                (Some(c), Some(p)) => c.max(p),
                (Some(c), None) => c,
                (None, Some(p)) => p,
                (None, None) => unreachable!(),
            };
            let _ = write!(w, "temperature_c: {}\n", temp);
            let _ = write!(
                w,
                "prochot: {}\n",
                if prochot_active() { "yes" } else { "no" }
            );
            let _ = write!(
                w,
                "critical: {}\n",
                if critical_active() { "yes" } else { "no" }
            );
            let _ = write!(w, "warn_c: {}\n", WARN_C);
            let _ = write!(w, "crit_c: {}\n", CRIT_C);
            let _ = write!(w, "level: {}\n", level_name(level_for(temp)));
        }
    }
}
