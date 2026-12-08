//! tmpfs completo: arquivos e diretorios em `/tmp/` (RAM).
//!
//! Desenho (item 13 do roadmap):
//! - Arvore de nos, nao tabela plana: cada no tem `parent` (indice do
//!   diretorio pai, -1 = filho direto de `/tmp`), nome por componente
//!   (ate 64 bytes) e flag `is_dir`. `/tmp/a/b/c` funciona; antes
//!   (Fase 5) o tmpfs era plano e `/tmp/.fvwm/x` virava um arquivo
//!   chamado literalmente ".fvwm/x", e `/tmp/.fvwm/` nao tinha escrita.
//! - Arquivo: buffer no heap do kernel (`alloc`), crescimento por
//!   duplicacao (min. 4 KiB), teto de 4 MiB por arquivo e 8 MiB no
//!   total do tmpfs (o heap do kernel tem 16 MiB — ver linker.ld).
//!   Buracos (escrita alem do fim, truncate p/ cima) leem zero.
//! - Refcount `open_count`: unlink de arquivo aberto so marca
//!   `unlinked` (o no some do caminho, mas o conteudo vive ate o
//!   ultimo close — semantica POSIX); dup/fork incrementam, close
//!   decrementa (hooks em process.rs).
//! - Inodes sinteticos: arquivos 500+idx, diretorios 600+idx
//!   (o fd de diretorio do /tmp continua 18; os inodes do ext2
//!   comecam em 1 e sobem — sem colisao na pratica, pois stat de
//!   tmpfs e de ext2 nunca se misturam no mesmo diretorio).
//! - Sem lock proprio: as chamadas chegam com o kernel em contexto
//!   de syscall (um de cada vez por CPU — o ORRA e uniprocessador
//!   na pratica); os arrays sao `static mut` acessados em `unsafe`
//!   como o resto do tmpfs antigo.
//!
//! CUIDADO (licao da Fase 5): nunca copiar o buffer de um arquivo
//! por valor nem por array na stack — sempre `copy_nonoverlapping`
//! com ponteiros. Um `*mut u8` + `cap`/`len` por no; o buffer e
//! realocado com `realloc` (o conteudo antigo e preservado).

use alloc::alloc::{alloc, dealloc, realloc, Layout};

/// Numero maximo de nos (arquivos + diretorios) no tmpfs.
pub const TMP_MAX_NODES: usize = 64;
/// Tamanho maximo de UM componente de nome (ex.: "fvwm" em "/tmp/.fvwm/x").
pub const TMP_MAX_NAME: usize = 64;
/// Tamanho maximo do caminho RELATIVO sob /tmp (sem o prefixo "/tmp/").
pub const TMP_MAX_PATH: usize = 128;
/// Teto por arquivo.
pub const TMP_MAX_FILE: usize = 4 * 1024 * 1024;
/// Teto total do tmpfs (soma das capacidades alocadas).
pub const TMP_MAX_TOTAL: usize = 8 * 1024 * 1024;
/// Capacidade inicial de um arquivo ao primeiro crescimento.
const TMP_GROW_MIN: usize = 4096;

/// Um filho de um diretorio, p/ getdents (o VFS copia p/ dirent).
#[derive(Copy, Clone)]
pub struct TmpChild {
    pub name: [u8; TMP_MAX_NAME],
    pub name_len: usize,
    pub is_dir: bool,
    pub is_link: bool,
    pub mode: u32,
    pub size: usize,
    pub ino: u64,
}

#[derive(Copy, Clone)]
struct TmpNode {
    parent: i16, // indice do diretorio pai; -1 = filho direto de /tmp
    name: [u8; TMP_MAX_NAME],
    name_len: usize,
    is_dir: bool,
    is_link: bool, // symlink: `data` guarda o alvo (bytes, sem NUL)
    mode: u32,
    /// Dono (Fase 8 item 23): uid/gid de quem criou o no (euid/egid
    /// do processo no `alloc_node`). O /tmp e 01777, mas os arquivos
    /// dentro dele passam a ter dono de verdade — a VFS checa as
    /// permissoes no open/unlink a partir daqui.
    uid: u32,
    gid: u32,
    data: *mut u8,
    cap: usize,
    len: usize,
    atime: u32, // segundos desde o boot (sem RTC — mesmo relogio do ext2)
    mtime: u32,
    open_count: usize,
    unlinked: bool,
    used: bool,
}

const EMPTY_NODE: TmpNode = TmpNode {
    parent: -1,
    name: [0u8; TMP_MAX_NAME],
    name_len: 0,
    is_dir: false,
    is_link: false,
    mode: 0,
    uid: 0,
    gid: 0,
    data: core::ptr::null_mut(),
    cap: 0,
    len: 0,
    atime: 0,
    mtime: 0,
    open_count: 0,
    unlinked: false,
    used: false,
};

static mut TMP_NODES: [TmpNode; TMP_MAX_NODES] = [EMPTY_NODE; TMP_MAX_NODES];
/// Soma das capacidades alocadas (bytes de heap em uso pelo tmpfs).
static mut TMP_TOTAL: usize = 0;

fn buf_layout(cap: usize) -> Layout {
    // cap > 0 sempre que chamado (o chamador garante).
    Layout::from_size_align(cap, 8).unwrap()
}

/// Garante capacidade >= need no no `idx` (crescimento por duplicacao).
/// Retorna false se o teto por arquivo ou o teto total nao deixar.
/// A regiao nova e zerada (buracos leem zero).
fn buf_grow(idx: usize, need: usize) -> bool {
    unsafe {
        let n = &mut TMP_NODES[idx];
        if need <= n.cap {
            return true;
        }
        if need > TMP_MAX_FILE {
            return false;
        }
        let mut new_cap = if n.cap == 0 {
            TMP_GROW_MIN
        } else {
            n.cap * 2
        };
        while new_cap < need {
            new_cap *= 2;
        }
        if new_cap > TMP_MAX_FILE {
            new_cap = TMP_MAX_FILE;
        }
        if new_cap < need {
            return false;
        }
        // Teto total: se o crescimento nao couber, tenta um cap menor
        // que caiba no orcamento restante (desde que >= need).
        if TMP_TOTAL + (new_cap - n.cap) > TMP_MAX_TOTAL {
            let avail = TMP_MAX_TOTAL.saturating_sub(TMP_TOTAL);
            if avail < need - n.cap {
                return false;
            }
            new_cap = n.cap + avail;
            if new_cap < need {
                return false;
            }
        }
        let new_data = if n.data.is_null() {
            alloc(buf_layout(new_cap))
        } else {
            realloc(n.data, buf_layout(n.cap), new_cap)
        };
        if new_data.is_null() {
            return false;
        }
        core::ptr::write_bytes(new_data.add(n.cap), 0, new_cap - n.cap);
        TMP_TOTAL += new_cap - n.cap;
        n.data = new_data;
        n.cap = new_cap;
        true
    }
}

/// Libera o buffer de um no (devolve ao heap e ao orcamento).
fn buf_free(idx: usize) {
    unsafe {
        let n = &mut TMP_NODES[idx];
        if !n.data.is_null() {
            dealloc(n.data, buf_layout(n.cap));
            TMP_TOTAL = TMP_TOTAL.saturating_sub(n.cap);
            n.data = core::ptr::null_mut();
            n.cap = 0;
        }
        n.len = 0;
    }
}

fn node_live(idx: usize) -> bool {
    idx < TMP_MAX_NODES && unsafe { TMP_NODES[idx].used }
}

/// Normaliza um caminho relativo sob /tmp (lexico): tira "//",
/// "." e resolve ".." (sem sair da raiz). Escreve em `out` e
/// retorna o tamanho (0 = a raiz /tmp), ou None se nao couber
/// em TMP_MAX_PATH. Sem isso, "/tmp/../x" criaria um arquivo
/// chamado literalmente ".." (o lookup caminha "..", mas o create
/// nao caminhava — defesa centralizada aqui).
fn normalize(rel: &[u8], out: &mut [u8; TMP_MAX_PATH]) -> Option<usize> {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < rel.len() {
        while i < rel.len() && rel[i] == b'/' {
            i += 1;
        }
        if i >= rel.len() {
            break;
        }
        let start = i;
        while i < rel.len() && rel[i] != b'/' {
            i += 1;
        }
        let comp = &rel[start..i];
        if comp == b"." || comp.is_empty() {
            continue;
        }
        if comp == b".." {
            // Volta um componente (ou fica na raiz).
            if n > 0 {
                let mut j = n;
                while j > 0 && out[j - 1] != b'/' {
                    j -= 1;
                }
                n = if j > 0 { j - 1 } else { 0 };
            }
            continue;
        }
        if n + 1 + comp.len() > TMP_MAX_PATH {
            return None;
        }
        if n > 0 {
            out[n] = b'/';
            n += 1;
        }
        out[n..n + comp.len()].copy_from_slice(comp);
        n += comp.len();
    }
    Some(n)
}

/// Segundos desde o boot (mesmo relogio do ext2 — sem RTC).
fn now_secs() -> u32 {
    (crate::drivers::pit::now_ns() / 1_000_000_000) as u32
}

/// Inode sintetico do no (p/ stat/statx/getdents).
pub fn tmp_ino(idx: usize) -> u64 {
    if idx >= TMP_MAX_NODES {
        return 0;
    }
    let base = if unsafe { TMP_NODES[idx].is_dir } {
        600u64
    } else {
        500u64
    };
    base + idx as u64
}

/// Procura um no filho de `parent` com o nome `name` (sem `unlinked`).
fn find_child(parent: i16, name: &[u8]) -> Option<usize> {
    if name.is_empty() || name.len() > TMP_MAX_NAME {
        return None;
    }
    unsafe {
        for i in 0..TMP_MAX_NODES {
            let n = &TMP_NODES[i];
            if n.used
                && !n.unlinked
                && n.parent == parent
                && n.name_len == name.len()
                && &n.name[..n.name_len] == name
            {
                return Some(i);
            }
        }
    }
    None
}

/// Caminha o caminho relativo `rel` (sem "/tmp/", sem '/' inicial,
/// ja normalizado) a partir da raiz do tmpfs. Componentes "." sao
/// ignorados e ".." sobe um nivel (defesa extra — o caminho ja vem
/// normalizado; ver `normalize`).
/// Ok(idx) = no encontrado (usize::MAX = a raiz /tmp, que nao e um
/// no); Err(-2) = nao existe; Err(-20) = um componente do caminho
/// (incl. o ultimo, se want_dir) nao e diretorio; Err(-40) = loop
/// de symlink (ELOOP).
/// `want_dir`: se true, o no final tem que ser dir.
/// `follow_final`: se false, o componente final, sendo link, volta
/// como o proprio link (lstat/readlink); intermediarios sao sempre
/// seguidos. (Item 32: symlink no /tmp p/ o `ln -s`.)
fn walk(rel: &[u8], want_dir: bool, follow_final: bool) -> Result<usize, i64> {
    let mut work = [0u8; TMP_MAX_PATH];
    let mut wlen = core::cmp::min(rel.len(), TMP_MAX_PATH - 1);
    work[..wlen].copy_from_slice(&rel[..wlen]);
    let mut hops = 0usize;
    loop {
        let mut cur: i16 = -1; // raiz (/tmp)
        // Caminho relativo do diretorio `cur` ("" = raiz).
        let mut prefix = [0u8; TMP_MAX_PATH];
        let mut plen = 0usize;
        let mut i = 0usize;
        // Link achado nesta passada: (inicio, fim, idx, prefix, plen).
        let mut found_link: Option<(usize, usize, usize, [u8; TMP_MAX_PATH], usize)> =
            None;
        let mut result: Option<Result<usize, i64>> = None;
        while i < wlen {
            // Pula '/' repetidos.
            while i < wlen && work[i] == b'/' {
                i += 1;
            }
            if i >= wlen {
                break;
            }
            let cs = i;
            while i < wlen && work[i] != b'/' {
                i += 1;
            }
            let ce = i;
            let comp = &work[cs..ce];
            let mut j = i;
            while j < wlen && work[j] == b'/' {
                j += 1;
            }
            let last = j >= wlen;
            if comp == b"." || comp.is_empty() {
                continue;
            }
            if comp == b".." {
                // Sobe: pai do diretorio atual (ou fica na raiz).
                if cur != -1 {
                    cur = unsafe { TMP_NODES[cur as usize].parent };
                    if plen > 0 {
                        let mut k = plen;
                        while k > 0 && prefix[k - 1] != b'/' {
                            k -= 1;
                        }
                        plen = if k > 0 { k - 1 } else { 0 };
                    }
                }
                continue;
            }
            match find_child(cur, comp) {
                Some(idx) => {
                    let is_link = unsafe { TMP_NODES[idx].is_link };
                    if is_link && !(last && !follow_final) {
                        found_link = Some((cs, ce, idx, prefix, plen));
                        break;
                    }
                    if !last {
                        // Componente intermediario: tem que ser dir.
                        if !unsafe { TMP_NODES[idx].is_dir } {
                            result = Some(Err(-20));
                            break;
                        }
                        if plen > 0 {
                            prefix[plen] = b'/';
                            plen += 1;
                        }
                        prefix[plen..plen + comp.len()].copy_from_slice(comp);
                        plen += comp.len();
                        cur = idx as i16;
                    } else {
                        // Ultimo componente.
                        if want_dir && !unsafe { TMP_NODES[idx].is_dir } {
                            result = Some(Err(-20));
                            break;
                        }
                        result = Some(Ok(idx));
                        break;
                    }
                }
                None => {
                    result = Some(Err(-2));
                    break;
                }
            }
        }
        if result.is_none() {
            // Fim do caminho: o no e o diretorio `cur` (ou a raiz).
            if cur == -1 {
                result = Some(if want_dir { Ok(usize::MAX) } else { Err(-2) });
            } else {
                let idx = cur as usize;
                if !node_live(idx) || unsafe { TMP_NODES[idx].unlinked } {
                    result = Some(Err(-2));
                } else if want_dir && !unsafe { TMP_NODES[idx].is_dir } {
                    result = Some(Err(-20));
                } else {
                    result = Some(Ok(idx));
                }
            }
        }
        let Some((cs, ce, idx, lprefix, lplen)) = found_link else {
            return result.unwrap();
        };
        if hops >= 8 {
            return Err(-40); // ELOOP
        }
        hops += 1;
        // Alvo do link (bytes no `data` do no).
        let (tlen, tdata) = unsafe { (TMP_NODES[idx].len, TMP_NODES[idx].data) };
        if tdata.is_null() {
            return Err(-2);
        }
        let mut tgt = [0u8; TMP_MAX_PATH];
        let take = core::cmp::min(tlen, TMP_MAX_PATH);
        unsafe {
            core::ptr::copy_nonoverlapping(tdata, tgt.as_mut_ptr(), take);
        }
        // Resto apos o componente do link (sem as '/' seguintes).
        let mut rest = ce;
        while rest < wlen && work[rest] == b'/' {
            rest += 1;
        }
        // Novo caminho: alvo absoluto ("/...") resolve da raiz do
        // tmpfs; relativo, do diretorio do link.
        let mut nw = [0u8; TMP_MAX_PATH];
        let mut n = 0usize;
        if take > 0 && tgt[0] == b'/' {
            let tk = core::cmp::min(take - 1, TMP_MAX_PATH - 1);
            nw[..tk].copy_from_slice(&tgt[1..1 + tk]);
            n = tk;
        } else {
            nw[..lplen].copy_from_slice(&lprefix[..lplen]);
            n = lplen;
            if n > 0 {
                nw[n] = b'/';
                n += 1;
            }
            let tk = core::cmp::min(take, TMP_MAX_PATH - 1 - n);
            nw[n..n + tk].copy_from_slice(&tgt[..tk]);
            n += tk;
        }
        if rest < wlen {
            if n > 0 {
                nw[n] = b'/';
                n += 1;
            }
            let rk = core::cmp::min(wlen - rest, TMP_MAX_PATH - 1 - n);
            nw[n..n + rk].copy_from_slice(&work[rest..rest + rk]);
            n += rk;
        }
        // Normaliza (resolve ".." do alvo) e recomeca do zero.
        let mut norm = [0u8; TMP_MAX_PATH];
        let nn = match normalize(&nw[..n], &mut norm) {
            Some(v) => v,
            None => return Err(-36),
        };
        work[..nn].copy_from_slice(&norm[..nn]);
        wlen = nn;
    }
}

/// Caminha `rel` (normaliza antes). None = nao existe / nao e dir
/// (ver `walk` p/ o errno exato). A raiz (/tmp) e usize::MAX.
/// Segue o symlink final (stat/open).
pub fn tmp_lookup(rel: &[u8], want_dir: bool) -> Option<usize> {
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm)?;
    walk(&norm[..n], want_dir, true).ok()
}

/// Como tmp_lookup, mas NAO segue o symlink final (lstat/readlink).
pub fn tmp_lookup_nofollow(rel: &[u8], want_dir: bool) -> Option<usize> {
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm)?;
    walk(&norm[..n], want_dir, false).ok()
}

/// Divide `rel` em (fim-do-pai, nome): o pai e o caminho relativo do
/// diretorio que contem o ultimo componente. Retorna None se o nome
/// for vazio ou maior que TMP_MAX_NAME.
fn split_parent(rel: &[u8]) -> Option<(usize, &[u8])> {
    // Ignora '/' finais.
    let mut end = rel.len();
    while end > 0 && rel[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return None; // o proprio /tmp
    }
    let mut slash = None;
    for i in (0..end).rev() {
        if rel[i] == b'/' {
            slash = Some(i);
            break;
        }
    }
    let (parent_end, name) = match slash {
        Some(i) => (i, &rel[i + 1..end]),
        None => (0, &rel[..end]),
    };
    if name.is_empty() || name.len() > TMP_MAX_NAME {
        return None;
    }
    Some((parent_end, name))
}

/// Resolve o diretorio pai de `rel`. Retorna o indice do diretorio,
/// ou usize::MAX p/ a raiz (/tmp). Errno exato: -2 (nao existe) ou
/// -20 (o pai nao e diretorio) — ver `walk`.
fn lookup_parent(rel: &[u8]) -> Result<usize, i64> {
    let (parent_end, _) = split_parent(rel).ok_or(-22i64)?;
    if parent_end == 0 && !rel.contains(&b'/') {
        return Ok(usize::MAX); // filho direto de /tmp
    }
    // O pai pode conter '.'/'..' — o walk ja trata.
    walk(&rel[..parent_end], true, true)
}

/// Aloca um no livre e o inicializa como filho de `parent`.
/// Retorna o indice ou -1 (tabela cheia). O dono e quem esta
/// criando (euid/egid do processo atual — Fase 8 item 23).
fn alloc_node(parent: i16, name: &[u8], is_dir: bool, mode: u32) -> i32 {
    unsafe {
        for i in 0..TMP_MAX_NODES {
            if !TMP_NODES[i].used {
                TMP_NODES[i] = EMPTY_NODE;
                let n = &mut TMP_NODES[i];
                n.used = true;
                n.parent = parent;
                n.name[..name.len()].copy_from_slice(name);
                n.name_len = name.len();
                n.is_dir = is_dir;
                n.mode = mode;
                n.uid = crate::process::current_euid();
                n.gid = crate::process::current_egid();
                n.atime = now_secs();
                n.mtime = now_secs();
                return i as i32;
            }
        }
    }
    -1
}

/// Cria um arquivo em `rel` (caminho relativo sob /tmp).
/// Errno: -2 ENOENT (pai nao existe), -20 ENOTDIR (pai nao e dir),
/// -17 EEXIST, -28 ENOSPC (tabela cheia), -22 EINVAL (nome invalido),
/// -36 ENAMETOOLONG.
pub fn tmp_create(rel: &[u8], mode: u32) -> Result<usize, i64> {
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm).ok_or(-36i64)?;
    let rel = &norm[..n];
    let (_, name) = split_parent(rel).ok_or(-22i64)?;
    let parent = lookup_parent(rel)?;
    let pidx: i16 = if parent == usize::MAX {
        -1
    } else {
        parent as i16
    };
    if find_child(pidx, name).is_some() {
        return Err(-17);
    }
    let idx = alloc_node(pidx, name, false, mode);
    if idx < 0 {
        return Err(-28);
    }
    Ok(idx as usize)
}

/// Cria um diretorio em `rel`. Mesmos errnos de tmp_create.
pub fn tmp_mkdir(rel: &[u8], mode: u32) -> Result<usize, i64> {
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm).ok_or(-36i64)?;
    let rel = &norm[..n];
    let (_, name) = split_parent(rel).ok_or(-22i64)?;
    let parent = lookup_parent(rel)?;
    let pidx: i16 = if parent == usize::MAX {
        -1
    } else {
        parent as i16
    };
    if find_child(pidx, name).is_some() {
        return Err(-17);
    }
    let idx = alloc_node(pidx, name, true, mode);
    if idx < 0 {
        return Err(-28);
    }
    Ok(idx as usize)
}

/// Cria um symlink em `rel` apontando p/ `target` (Item 32:
/// `ln -s`). O alvo fica no `data` do no (ate TMP_MAX_FILE);
/// nao e validado. Errnos: os de tmp_create + -36 (alvo longo).
pub fn tmp_symlink(rel: &[u8], target: &[u8]) -> Result<usize, i64> {
    if target.is_empty() || target.len() > TMP_MAX_FILE {
        return Err(-36);
    }
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm).ok_or(-36i64)?;
    let rel = &norm[..n];
    let (_, name) = split_parent(rel).ok_or(-22i64)?;
    let parent = lookup_parent(rel)?;
    let pidx: i16 = if parent == usize::MAX {
        -1
    } else {
        parent as i16
    };
    if find_child(pidx, name).is_some() {
        return Err(-17);
    }
    let idx = alloc_node(pidx, name, false, 0o120777);
    if idx < 0 {
        return Err(-28);
    }
    let idx = idx as usize;
    unsafe {
        TMP_NODES[idx].is_link = true;
    }
    if !buf_grow(idx, target.len()) {
        unsafe {
            TMP_NODES[idx] = EMPTY_NODE;
        }
        return Err(-28);
    }
    unsafe {
        core::ptr::copy_nonoverlapping(target.as_ptr(), TMP_NODES[idx].data, target.len());
        TMP_NODES[idx].len = target.len();
    }
    Ok(idx)
}

/// Le o alvo de um symlink p/ `out`. Retorna o tamanho do alvo
/// (0 se nao for link / nao existir).
pub fn tmp_readlink(idx: usize, out: &mut [u8]) -> usize {
    if !node_live(idx) {
        return 0;
    }
    unsafe {
        let n = &TMP_NODES[idx];
        if !n.is_link || n.data.is_null() {
            return 0;
        }
        let take = core::cmp::min(n.len, out.len());
        core::ptr::copy_nonoverlapping(n.data, out.as_mut_ptr(), take);
        take
    }
}

/// Ajusta atime/mtime de um no (utimensat, item 32).
pub fn tmp_set_times(idx: usize, atime: u32, mtime: u32) -> bool {
    if !node_live(idx) {
        return false;
    }
    unsafe {
        TMP_NODES[idx].atime = atime;
        TMP_NODES[idx].mtime = mtime;
    }
    true
}

/// Remove um diretorio vazio. Errnos: -2 ENOENT, -20 ENOTDIR (e
/// arquivo), -39 ENOTEMPTY, -22 EINVAL (o proprio /tmp).
pub fn tmp_rmdir(rel: &[u8]) -> Result<(), i64> {
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm).ok_or(-36i64)?;
    let rel = &norm[..n];
    let idx = walk(rel, true, true)?;
    if idx == usize::MAX {
        return Err(-22); // nao se remove o /tmp
    }
    // Tem que estar vazio.
    unsafe {
        for i in 0..TMP_MAX_NODES {
            if TMP_NODES[i].used
                && !TMP_NODES[i].unlinked
                && TMP_NODES[i].parent == idx as i16
            {
                return Err(-39);
            }
        }
    }
    unsafe {
        TMP_NODES[idx] = EMPTY_NODE;
    }
    Ok(())
}

/// Apaga um arquivo. Se estiver aberto, so marca `unlinked`
/// (o conteudo vive ate o ultimo close). Errnos: -2 ENOENT,
/// -21 EISDIR (e diretorio).
pub fn tmp_unlink(rel: &[u8]) -> Result<(), i64> {
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm).ok_or(-36i64)?;
    let rel = &norm[..n];
    let idx = walk(rel, false, true)?;
    if idx == usize::MAX {
        return Err(-21);
    }
    if unsafe { TMP_NODES[idx].is_dir } {
        return Err(-21);
    }
    unsafe {
        if TMP_NODES[idx].open_count > 0 {
            TMP_NODES[idx].unlinked = true;
        } else {
            buf_free(idx);
            TMP_NODES[idx] = EMPTY_NODE;
        }
    }
    Ok(())
}

/// Renomeia/move `old` p/ `new` (arquivo ou diretorio, com filhos).
/// Errnos: -2 ENOENT, -20 ENOTDIR, -17 EEXIST (alvo existe e nao
/// pode ser substituido), -39 ENOTEMPTY (dir p/ dir nao vazio),
/// -22 EINVAL (mover um diretorio p/ dentro dele mesmo, ou o /tmp).
pub fn tmp_rename(old: &[u8], new: &[u8]) -> Result<(), i64> {
    let mut nbuf = [0u8; TMP_MAX_PATH];
    let nn = normalize(new, &mut nbuf).ok_or(-36i64)?;
    let new = &nbuf[..nn];
    let mut obuf = [0u8; TMP_MAX_PATH];
    let on = normalize(old, &mut obuf).ok_or(-36i64)?;
    let old = &obuf[..on];
    let idx = walk(old, false, true)?;
    if idx == usize::MAX {
        return Err(-22);
    }
    let (_, new_name) = split_parent(new).ok_or(-22i64)?;
    let new_parent = lookup_parent(new)?;
    let new_pidx: i16 = if new_parent == usize::MAX {
        -1
    } else {
        // Mover um diretorio p/ dentro dele mesmo: proibido.
        if unsafe { TMP_NODES[idx].is_dir } {
            let mut cur = new_parent;
            while cur != usize::MAX {
                if cur == idx {
                    return Err(-22);
                }
                cur = unsafe { TMP_NODES[cur].parent } as usize;
            }
        }
        new_parent as i16
    };
    // O alvo existe? Regras POSIX de substituicao.
    if let Some(tgt) = find_child(new_pidx, new_name) {
        let old_dir = unsafe { TMP_NODES[idx].is_dir };
        let tgt_dir = unsafe { TMP_NODES[tgt].is_dir };
        if old_dir != tgt_dir {
            return Err(if old_dir { -20 } else { -21 });
        }
        if tgt_dir {
            // Dir p/ dir vazio: remove o alvo e segue.
            let mut empty = true;
            unsafe {
                for i in 0..TMP_MAX_NODES {
                    if TMP_NODES[i].used
                        && !TMP_NODES[i].unlinked
                        && TMP_NODES[i].parent == tgt as i16
                    {
                        empty = false;
                        break;
                    }
                }
            }
            if !empty {
                return Err(-39);
            }
            unsafe {
                TMP_NODES[tgt] = EMPTY_NODE;
            }
        } else {
            // Arquivo p/ arquivo: desvincula o alvo (respeita open).
            unsafe {
                if TMP_NODES[tgt].open_count > 0 {
                    TMP_NODES[tgt].unlinked = true;
                } else {
                    buf_free(tgt);
                    TMP_NODES[tgt] = EMPTY_NODE;
                }
            }
        }
    }
    unsafe {
        let n = &mut TMP_NODES[idx];
        n.parent = new_pidx;
        n.name[..new_name.len()].copy_from_slice(new_name);
        n.name_len = new_name.len();
    }
    Ok(())
}

/// Hard link: cria `new` com uma COPIA do conteudo de `old`
/// (o tmpfs nao tem blocos compartilhados; link = copia no momento
/// da criacao, com o mesmo tamanho — comportamento documentado).
/// Diretorios nao podem ser linkados (-1 EPERM).
/// Errnos: -2 ENOENT, -20 ENOTDIR, -17 EEXIST, -1 EPERM, -28 ENOSPC.
pub fn tmp_link(old: &[u8], new: &[u8]) -> Result<(), i64> {
    let mut nbuf = [0u8; TMP_MAX_PATH];
    let nn = normalize(new, &mut nbuf).ok_or(-36i64)?;
    let new = &nbuf[..nn];
    let mut obuf = [0u8; TMP_MAX_PATH];
    let on = normalize(old, &mut obuf).ok_or(-36i64)?;
    let old = &obuf[..on];
    let idx = walk(old, false, true)?;
    if idx == usize::MAX || unsafe { TMP_NODES[idx].is_dir } {
        return Err(-1);
    }
    let (_, new_name) = split_parent(new).ok_or(-22i64)?;
    let new_parent = lookup_parent(new)?;
    let new_pidx: i16 = if new_parent == usize::MAX {
        -1
    } else {
        new_parent as i16
    };
    if find_child(new_pidx, new_name).is_some() {
        return Err(-17);
    }
    let mode = unsafe { TMP_NODES[idx].mode };
    let nidx = alloc_node(new_pidx, new_name, false, mode);
    if nidx < 0 {
        return Err(-28);
    }
    let nidx = nidx as usize;
    // Copia o conteudo (buffer novo; nunca copiar por valor).
    let (len, data) = unsafe { (TMP_NODES[idx].len, TMP_NODES[idx].data) };
    if len > 0 {
        if !buf_grow(nidx, len) {
            unsafe {
                TMP_NODES[nidx] = EMPTY_NODE;
            }
            return Err(-28);
        }
        unsafe {
            core::ptr::copy_nonoverlapping(data, TMP_NODES[nidx].data, len);
            TMP_NODES[nidx].len = len;
        }
    }
    Ok(())
}

/// O `idx`-esimo filho de `parent` (`parent == -1` = raiz /tmp).
/// None = nao ha tantos filhos. (Varredura linear por chamada;
/// o diretorio tem no max. 64 nos — barato. Existe p/ o getdents
/// nao precisar materializar um array de filhos na stack do kernel.)
pub fn tmp_child_at(parent: i16, idx: usize) -> Option<TmpChild> {
    let mut cur = 0usize;
    unsafe {
        for i in 0..TMP_MAX_NODES {
            let node = &TMP_NODES[i];
            if node.used && !node.unlinked && node.parent == parent {
                if cur == idx {
                    let mut name = [0u8; TMP_MAX_NAME];
                    name[..node.name_len].copy_from_slice(&node.name[..node.name_len]);
                    return Some(TmpChild {
                        name,
                        name_len: node.name_len,
                        is_dir: node.is_dir,
                        is_link: node.is_link,
                        mode: node.mode,
                        size: node.len,
                        ino: tmp_ino(i),
                    });
                }
                cur += 1;
            }
        }
    }
    None
}

/// Lista os filhos de um diretorio: `parent == -1` = raiz (/tmp).
/// `out` e preenchido com ate out.len() filhos; retorna a quantidade.
pub fn tmp_children(parent: i16, out: &mut [TmpChild]) -> usize {
    let mut n = 0usize;
    unsafe {
        for i in 0..TMP_MAX_NODES {
            let node = &TMP_NODES[i];
            if node.used && !node.unlinked && node.parent == parent {
                if n >= out.len() {
                    break;
                }
                let mut name = [0u8; TMP_MAX_NAME];
                name[..node.name_len].copy_from_slice(&node.name[..node.name_len]);
                out[n] = TmpChild {
                    name,
                    name_len: node.name_len,
                    is_dir: node.is_dir,
                    is_link: node.is_link,
                    mode: node.mode,
                    size: node.len,
                    ino: tmp_ino(i),
                };
                n += 1;
            }
        }
    }
    n
}

/// Caminho absoluto do no (`/tmp/a/b`) em `out` (sem NUL).
/// Retorna o tamanho escrito, ou 0 se nao couber / no invalido.
pub fn tmp_full_path(idx: usize, out: &mut [u8; 256]) -> usize {
    if !node_live(idx) {
        return 0;
    }
    // Escreve os componentes de tras p/ frente a partir do fim.
    let mut pos = 256usize;
    let mut cur = idx;
    loop {
        let (name_len, parent) = unsafe { (TMP_NODES[cur].name_len, TMP_NODES[cur].parent) };
        if pos < name_len + 1 {
            return 0;
        }
        pos -= name_len;
        unsafe {
            core::ptr::copy_nonoverlapping(
                TMP_NODES[cur].name.as_ptr(),
                out.as_mut_ptr().add(pos),
                name_len,
            );
        }
        pos -= 1;
        out[pos] = b'/';
        if parent < 0 {
            break;
        }
        cur = parent as usize;
        if !node_live(cur) {
            return 0;
        }
    }
    // `out[pos..256]` agora tem "/a/b"; desloca p/ "/tmp/a/b".
    let suffix_len = 256 - pos;
    if suffix_len + 4 > 256 {
        return 0;
    }
    unsafe {
        core::ptr::copy(
            out.as_ptr().add(pos),
            out.as_mut_ptr().add(4),
            suffix_len,
        );
    }
    out[..4].copy_from_slice(b"/tmp");
    4 + suffix_len
}

/// (tamanho, modo, is_dir, ino, atime, mtime) de um no, p/ stat/fd_stat.
pub fn tmp_node_info(idx: usize) -> Option<(usize, u32, bool, u64, u32, u32)> {
    if !node_live(idx) {
        return None;
    }
    unsafe {
        let n = &TMP_NODES[idx];
        Some((n.len, n.mode, n.is_dir, tmp_ino(idx), n.atime, n.mtime))
    }
}

/// (uid, gid) de um no (Fase 8 item 23) — p/ o stat e p/ as
/// checagens de permissao da VFS. None se o no nao existe.
pub fn tmp_node_ids(idx: usize) -> Option<(u32, u32)> {
    if !node_live(idx) {
        return None;
    }
    unsafe {
        let n = &TMP_NODES[idx];
        Some((n.uid, n.gid))
    }
}

/// (modo, uid, gid) do diretorio PAI de `rel` (Fase 8 item 23) — p/
/// checar W|X antes de criar/apagar dentro dele. O pai pode ser a
/// propria raiz /tmp (usize::MAX): modo 041777, dono root (o /tmp e
/// sticky + gravavel p/ todos, como no Linux). None se o pai nao
/// existe ou nao e diretorio.
pub fn tmp_parent_stat(rel: &[u8]) -> Option<(u32, u32, u32)> {
    let mut norm = [0u8; TMP_MAX_PATH];
    let n = normalize(rel, &mut norm)?;
    let parent = match lookup_parent(&norm[..n]) {
        Ok(p) => p,
        Err(_) => return None,
    };
    if parent == usize::MAX {
        return Some((0o041777, 0, 0));
    }
    if !node_live(parent) {
        return None;
    }
    unsafe {
        let n = &TMP_NODES[parent];
        if !n.is_dir {
            return None;
        }
        Some((n.mode, n.uid, n.gid))
    }
}

/// Ajusta o dono de um no (chown — Fase 8 item 23). `uid`/`gid` =
/// u32::MAX significa "nao muda" (o -1 do chown(2)). Retorna false
/// se o caminho nao existir. Quem chama ja checou que e root.
pub fn tmp_chown(rel: &[u8], uid: u32, gid: u32) -> bool {
    let idx = match tmp_lookup(rel, false) {
        Some(usize::MAX) => return false, // /tmp em si: nao muda
        Some(idx) => idx,
        None => return false,
    };
    tmp_chown_idx(idx, uid, gid)
}

/// Como `tmp_chown`, por indice de no (p/ o fchown — Fase 8 item 23).
pub fn tmp_chown_idx(idx: usize, uid: u32, gid: u32) -> bool {
    if !node_live(idx) {
        return false;
    }
    unsafe {
        let n = &mut TMP_NODES[idx];
        if uid != u32::MAX {
            n.uid = uid;
        }
        if gid != u32::MAX {
            n.gid = gid;
        }
    }
    true
}

/// Como `tmp_chmod`, por indice de no (p/ o fchmod — Fase 8 item 23).
pub fn tmp_chmod_idx(idx: usize, mode: u32) -> bool {
    if !node_live(idx) {
        return false;
    }
    unsafe {
        let n = &mut TMP_NODES[idx];
        let ty = n.mode & 0o170000;
        n.mode = ty | (mode & 0o7777);
    }
    true
}

/// Ajusta o modo de um no (chmod). Retorna false se nao existir.
/// Os bits de tipo (0o0100000 / 0o040000) sao preservados; o
/// `mode` passado so traz os bits de permissao (ex.: 01777 do X
/// em /tmp/.X11-unix).
pub fn tmp_chmod(rel: &[u8], mode: u32) -> bool {
    let idx = match tmp_lookup(rel, false) {
        Some(usize::MAX) => return true, // /tmp em si: no-op
        Some(idx) => idx,
        None => return false,
    };
    if !node_live(idx) {
        return false;
    }
    unsafe {
        let n = &mut TMP_NODES[idx];
        let ty = n.mode & 0o170000;
        n.mode = ty | (mode & 0o7777);
    }
    true
}

/// Modo de um no (p/ fd_stat de FD_TMPDIR).
pub fn tmp_node_mode(idx: usize) -> u32 {
    if !node_live(idx) {
        return 0o040755;
    }
    unsafe { TMP_NODES[idx].mode }
}

/// Refcount p/ open/dup/fork (FD_TMP).
pub fn tmp_open_ref(idx: usize) {
    if node_live(idx) {
        unsafe {
            TMP_NODES[idx].open_count += 1;
        }
    }
}

/// Refcount p/ close (FD_TMP). Se o no estava desvinculado e este
/// era o ultimo fd, o conteudo e liberado.
pub fn tmp_close_ref(idx: usize) {
    if !node_live(idx) {
        return;
    }
    unsafe {
        if TMP_NODES[idx].open_count > 0 {
            TMP_NODES[idx].open_count -= 1;
        }
        if TMP_NODES[idx].open_count == 0 && TMP_NODES[idx].unlinked {
            buf_free(idx);
            TMP_NODES[idx] = EMPTY_NODE;
        }
    }
}

/// Tamanho atual de um arquivo (p/ lseek/stat via fd).
pub fn tmp_len(idx: usize) -> usize {
    if !node_live(idx) {
        return 0;
    }
    unsafe { TMP_NODES[idx].len }
}

/// Le `buf.len()` bytes a partir de `off` (no max. ate o fim).
/// Retorna os bytes lidos (0 = EOF). No invalido ou diretorio: 0.
pub fn tmp_read(idx: usize, off: usize, buf: &mut [u8]) -> usize {
    if !node_live(idx) {
        return 0;
    }
    unsafe {
        let n = &TMP_NODES[idx];
        if n.is_dir || n.data.is_null() {
            return 0;
        }
        if off >= n.len {
            return 0;
        }
        let avail = n.len - off;
        let cnt = core::cmp::min(avail, buf.len());
        core::ptr::copy_nonoverlapping(n.data.add(off), buf.as_mut_ptr(), cnt);
        cnt
    }
}

/// Escreve `data` a partir de `off`; cresce o arquivo (com zeros
/// no buraco, se off > len). Retorna os bytes escritos (pode ser
/// menos que data.len() se bater no teto — short write; o chamador
/// usa o retorno p/ decidir o errno).
pub fn tmp_write(idx: usize, off: usize, data: &[u8]) -> usize {
    if !node_live(idx) {
        return 0;
    }
    if data.is_empty() {
        return 0;
    }
    let end = match off.checked_add(data.len()) {
        Some(e) => e,
        None => return 0,
    };
    if end > TMP_MAX_FILE {
        // Escreve so o que cabe ate o teto.
        let room = TMP_MAX_FILE.saturating_sub(off);
        if room == 0 {
            return 0;
        }
        return tmp_write(idx, off, &data[..room]);
    }
    if !buf_grow(idx, end) {
        // Sem orcamento p/ tudo: tenta o maximo que cabe no total.
        let cap = unsafe { TMP_NODES[idx].cap };
        if end <= cap {
            return 0; // nao era teto — erro de alloc
        }
        let room = cap.saturating_sub(off);
        if room == 0 {
            return 0;
        }
        return tmp_write(idx, off, &data[..room]);
    }
    unsafe {
        let n = &mut TMP_NODES[idx];
        if off > n.len {
            // Buraco: zera [len, off).
            core::ptr::write_bytes(n.data.add(n.len), 0, off - n.len);
        }
        core::ptr::copy_nonoverlapping(data.as_ptr(), n.data.add(off), data.len());
        if end > n.len {
            n.len = end;
        }
        n.mtime = now_secs();
    }
    data.len()
}

/// Ajusta o tamanho de um arquivo (truncate/ftruncate).
/// Crescer preenche com zeros. Retorna false se len > teto ou
/// sem orcamento no total.
pub fn tmp_set_len(idx: usize, len: usize) -> bool {
    if !node_live(idx) {
        return false;
    }
    if len > TMP_MAX_FILE {
        return false;
    }
    unsafe {
        if TMP_NODES[idx].is_dir {
            return false;
        }
        let old = TMP_NODES[idx].len;
        if len <= old {
            TMP_NODES[idx].len = len;
            return true;
        }
        if !buf_grow(idx, len) {
            return false;
        }
        let n = &mut TMP_NODES[idx];
        core::ptr::write_bytes(n.data.add(old), 0, len - old);
        n.len = len;
        true
    }
}

/// Zera o tamanho (ftruncate p/ 0); mantem a capacidade alocada.
pub fn tmp_truncate(idx: usize) {
    if node_live(idx) {
        unsafe {
            TMP_NODES[idx].len = 0;
        }
    }
}

/// Estatisticas do tmpfs p/ debug (nos em uso, bytes alocados).
pub fn tmp_stats() -> (usize, usize) {
    let mut nodes = 0usize;
    unsafe {
        for i in 0..TMP_MAX_NODES {
            if TMP_NODES[i].used {
                nodes += 1;
            }
        }
        (nodes, TMP_TOTAL)
    }
}
