// Файлы машины: скрипты, разбор списка и защищённая распаковка tar. Перенесено из `src/files.rs` трея
// (v0.6.0) БЕЗ изменений, только функции и типы без процессов, ssh и kubectl: их синхронизирует
// `scripts/upstream-sync.sh` (режим items), править их здесь нельзя. Всё остальное в этом файле
// (импорты, `mod phone`) - наше, синхронизация его не трогает. Запуск скриптов по russh, потоки,
// контейнеры и API для Kotlin - в `phone_files.rs`, он подключён отсюда дочерним модулем, чтобы видеть
// закрытые части (`explain`, скрипты, `unpack`).
#![allow(dead_code)] // часть перенесённого (Progress, track, MEASURE...) телефону пока не нужна
#![allow(clippy::new_without_default, clippy::double_ended_iterator_last)] // перенесённый код трея не правим

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[path = "phone_files.rs"]
pub mod phone;

/// Ход передачи для индикатора в окне: сколько байт уже прошло и сколько ожидается (0 - неизвестно).
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub started: Mutex<std::time::Instant>,
}

impl Progress {
    pub fn new() -> Self {
        Progress { done: AtomicU64::new(0), total: AtomicU64::new(0), started: Mutex::new(std::time::Instant::now()) }
    }
    /// Новое действие: счёт с нуля.
    pub fn reset(&self) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        if let Ok(mut s) = self.started.lock() {
            *s = std::time::Instant::now();
        }
    }
}

thread_local! {
    /// Куда считать байты в этом потоке; у фонового скачивания «заранее» счёта нет.
    static CURRENT: std::cell::RefCell<Option<Arc<Progress>>> = const { std::cell::RefCell::new(None) };
}

/// Задаёт счётчик для действий, которые выполняет этот поток.
pub fn track(p: Option<Arc<Progress>>) {
    CURRENT.with(|c| *c.borrow_mut() = p);
}

fn current() -> Option<Arc<Progress>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Добавляет к ожидаемому объёму.
pub fn expect(bytes: u64) {
    if let Some(p) = current() {
        p.total.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// Запись, которая считает прошедшие через неё байты.
struct Counting<W> {
    inner: W,
    progress: Option<Arc<Progress>>,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        if let Some(p) = &self.progress {
            p.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn counting<W: Write>(inner: W) -> Counting<W> {
    Counting { inner, progress: current() }
}

pub struct Entry {
    pub name: String,
    /// d - папка, f - файл, остальное (сломанная ссылка, устройство) - «прочее».
    pub kind: char,
    pub size: u64,
    /// Время изменения, секунды с 1970 года; 0 - неизвестно.
    pub mtime: u64,
}

const LIST: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; cd -- "${d:-$HOME}" || exit 3; pwd; find . -maxdepth 1 -mindepth 1 -printf "%Y\t%s\t%T@\t%f\n" 2>/dev/null || ls -1Ap'"#;

const READ: &str = r#"sh -c 'IFS= read -r f; [ -d "$f" ] && { echo this is a folder >&2; exit 5; }; cat -- "$f"'"#;

const WRITE: &str = r#"sh -c 'IFS= read -r f; cat > "$f"'"#;

const MKDIR: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; mkdir -- "$d"'"#;

const RENAME: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r a; IFS= read -r b; if [ -e "$b" ] || [ -L "$b" ]; then echo File exists >&2; exit 4; fi; mv -- "$a" "$b"'"#;

const PACK: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; IFS= read -r n; cd -- "$d" || exit 3; [ -d "$n" ] || { echo not a folder >&2; exit 5; }; command -v tar >/dev/null 2>&1 || { echo no tar on the machine >&2; exit 6; }; cd -- "./$n" || exit 3; tar -c -f - .'"#;

const UNPACK: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; cd -- "$d" || exit 3; command -v tar >/dev/null 2>&1 || { echo no tar on the machine >&2; exit 6; }; tar -x -f -'"#;

const MEASURE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; n=$(find "$f" 2>/dev/null | wc -l); k=$(du -sk --apparent-size -- "$f" 2>/dev/null | cut -f1); [ -n "$k" ] || k=$(du -sk -- "$f" 2>/dev/null | cut -f1); [ -n "$k" ] || k=0; echo "$n $k"'"#;

const DELETE_TREE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; if [ -d "$f" ] && [ ! -L "$f" ]; then p=$(cd -P -- "$f/.." 2>/dev/null && pwd -P); t=$(cd -P -- "$f" 2>/dev/null && pwd -P); if [ -z "$p" ] || [ "$p" = / ] || [ "$t" = / ]; then echo refusing a top-level folder >&2; exit 8; fi; rm -rf -- "$f"; else rm -f -- "$f"; fi; if [ -e "$f" ] || [ -L "$f" ]; then echo could not remove everything: permission denied >&2; exit 7; fi'"#;

const DELETE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; if [ -d "$f" ] && [ ! -L "$f" ]; then rmdir -- "$f"; else rm -f -- "$f"; fi'"#;

/// Путь на машине: полный, без перевода строки и управляющих знаков (иначе его не передать строкой).
pub fn path_ok(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 4000 && !p.chars().any(|c| c.is_control())
}

/// Имя нового файла или папки: одно звено пути.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 255 && n != "." && n != ".." && !n.chars().any(|c| c == '/' || c.is_control())
}

/// Имя с машины годится как имя файла или папки на этом компьютере: ровно одно звено пути и ни
/// одного знака, который в Windows означает путь, диск или запрещён в именах. Иначе имя вроде
/// «D:» или «..\..\x» увело бы запись или удаление за пределы выбранной папки. Правило одно для
/// всех систем: так оно проверяется тестами везде, а такие имена на машинах - редкость.
pub fn local_name_ok(n: &str) -> bool {
    use std::path::Component;
    if !name_ok(n) || n.contains(['\\', ':', '<', '>', '"', '|', '?', '*']) || n.ends_with(['.', ' ']) {
        return false;
    }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let chars: Vec<char> = stem.chars().collect();
    let numbered = (stem.starts_with("COM") || stem.starts_with("LPT")) && chars.len() == 4 && (chars[3].is_ascii_digit() || "¹²³".contains(chars[3]));
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered {
        return false;
    }
    let mut parts = Path::new(n).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(x)), None) if x == std::ffi::OsStr::new(n))
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// Сценарий для пода: «домашняя» папка - рабочая папка контейнера (там обычно приложение), если
/// это не корень; дальше тот же сценарий, что и для машины.
pub fn pod_script(script: &str) -> String {
    format!("[ \"$PWD\" = / ] || HOME=\"$PWD\"; export HOME; {script}")
}

/// Понятная причина отказа из того, что написали ssh и машина.
fn explain(stderr: &[u8], code: Option<i32>) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("Warning:")).last().unwrap_or("").to_string();
    let low = line.to_lowercase();
    let known = [
        ("permission denied (publickey", crate::lang::t("files.the_machine_did_not_accept")),
        ("permission denied", crate::lang::t("files.permission_denied_the_user_on")),
        ("executable file not found", crate::lang::t("files.there_is_no_sh_shell")),
        ("unable to upgrade connection", crate::lang::t("files.the_cluster_did_not_let")),
        ("container not found", crate::lang::t("files.container_not_found_was_the")),
        ("is forbidden", crate::lang::t("files.the_cluster_refused_no_permission")),
        ("\" not found", crate::lang::t("files.the_pod_is_gone_was")),
        ("unable to connect to the server", crate::lang::t("files.the_cluster_api_server_is")),
        ("can't cd to", crate::lang::t("files.no_such_folder_or_no")),
        ("no such file or directory", crate::lang::t("files.no_such_file_or_folder")),
        ("directory not empty", crate::lang::t("files.the_folder_is_not_empty")),
        ("file exists", crate::lang::t("files.this_name_is_already_taken")),
        ("not a directory", crate::lang::t("files.this_is_not_a_folder")),
        ("is a directory", crate::lang::t("files.this_is_a_folder")),
        ("this is a folder", crate::lang::t("files.this_is_a_folder")),
        ("read-only file system", crate::lang::t("files.the_folder_is_read_only")),
        ("no space left", crate::lang::t("files.the_machine_is_out_of")),
        ("timed out", crate::lang::t("files.the_machine_did_not_answer")),
        ("no tar on the machine", crate::lang::t("files.there_is_no_tar_on")),
        ("refusing a top-level folder", crate::lang::t("files.folders_in_the_root_of")),
        ("not a folder", crate::lang::t("files.this_is_not_a_folder")),
        ("could not resolve", crate::lang::t("files.machine_address_not_found")),
        ("connection refused", crate::lang::t("files.the_machine_refused_the_connection")),
        ("connection closed", crate::lang::t("files.the_connection_was_closed")),
    ];
    if let Some((_, text)) = known.iter().find(|(en, _)| low.contains(en)) {
        return text.to_string();
    }
    if line.is_empty() {
        tr!("files.failed_code_v1", v1 = code.map(|c| c.to_string()).unwrap_or_else(|| "?".into()))
    } else {
        line.chars().take(200).collect()
    }
}

/// Сколько машина может вернуть в ответ на короткую команду (список папки и т.п.) и в сообщениях.
const MAX_ANSWER: usize = 16 << 20;

const MAX_ERRORS: usize = 64 << 10;

pub fn parse_list(text: &str, asked: &str) -> (String, Vec<Entry>) {
    let mut lines = text.lines();
    let real = lines.next().map(str::trim).filter(|p| path_ok(p)).unwrap_or(asked).to_string();
    let mut entries = Vec::new();
    for line in lines {
        let parts: Vec<&str> = line.splitn(4, '\t').collect();
        let e = if let [kind, size, time, name] = parts.as_slice() {
            // ответ find: вид, размер, время, имя
            Entry { name: name.to_string(), kind: kind.chars().next().unwrap_or('?'), size: size.parse().unwrap_or(0), mtime: time.split('.').next().and_then(|t| t.parse().ok()).unwrap_or(0) }
        } else {
            // запасной ответ ls: только имена, у папок косая черта в конце
            let dir = line.ends_with('/');
            Entry { name: line.trim_end_matches('/').to_string(), kind: if dir { 'd' } else { 'f' }, size: 0, mtime: 0 }
        };
        if name_ok(&e.name) && entries.len() < 5000 {
            entries.push(e);
        }
    }
    entries.sort_by(|a, b| (a.kind != 'd').cmp(&(b.kind != 'd')).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    (real, entries)
}

/// Помечает файл как скачанный из сети (Windows): открывая программу или сценарий из него, система
/// предупредит, как предупреждает о файлах из браузера.
pub fn mark_downloaded(file: &Path) {
    if cfg!(windows) {
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

/// Итог передачи папки.
#[derive(Default, Debug)]
pub struct Tree {
    pub files: usize,
    pub bytes: u64,
    /// Что пропущено: ссылки, особые файлы, имена, недопустимые на этом компьютере.
    pub skipped: usize,
    /// Машина сообщила о сбое посередине (например, часть файлов не прочитать) - копия неполная.
    pub warning: String,
}

/// Путь записи архива внутри скачиваемой папки: только обычные звенья пути, каждое - допустимое
/// здесь имя. Всё, что ведёт выше или в другое место (.., корень, диск), отвергается.
pub fn inside(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut rel = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(x) if x.to_str().map(local_name_ok).unwrap_or(false) => rel.push(x),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(rel)
}

/// Создаёт новую пустую папку рядом: «name», «name (2)», «name (3)»... Создание и проверка - одно
/// действие, поэтому два скачивания одновременно не попадут в одну папку.
fn new_dir(parent: &Path, name: &str) -> Result<PathBuf, String> {
    for n in 1..1000 {
        let p = if n == 1 { parent.join(name) } else { parent.join(format!("{name} ({n})")) };
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(tr!("files.could_not_create_the_folder", e = e)),
        }
    }
    Err(crate::lang::t("files.there_are_already_too_many").into())
}

/// Сколько папка с машины может принести самое большее: защита от бесконечного потока.
const MAX_ENTRIES: usize = 1_000_000;

const MAX_BYTES: u64 = 64 << 30;

/// Распаковывает поток tar с содержимым папки в `dest`: только папки, обычные файлы и вторые имена
/// файлов (копией). Всё, что ведёт за пределы `dest`, ссылки и особые файлы пропускаются.
/// Возвращает описание сбоя потока (пусто - поток прочитан до конца).
pub fn unpack<R: std::io::Read>(reader: R, dest: &Path, tree: &mut Tree) -> String {
    let mut broken = String::new();
    let mut archive = tar::Archive::new(TarGuard::new(reader));
    let mut seen = 0usize;
    match archive.entries() {
        Ok(entries) => {
            for entry in entries {
                let mut entry = match entry {
                    Ok(e) => e,
                    Err(e) => {
                        broken = e.to_string();
                        break;
                    }
                };
                seen += 1;
                if seen > MAX_ENTRIES || tree.bytes >= MAX_BYTES {
                    broken = tr!("files.stopped_more_than_v1_items", v1 = MAX_ENTRIES, v2 = MAX_BYTES >> 30);
                    break;
                }
                let rel = match entry.path().ok().and_then(|p| inside(&p)) {
                    Some(rel) => rel,
                    None => {
                        tree.skipped += 1;
                        continue;
                    }
                };
                let target = dest.join(&rel);
                match entry.header().entry_type() {
                    tar::EntryType::Directory => {
                        if std::fs::create_dir_all(&target).is_err() {
                            tree.skipped += 1;
                        }
                    }
                    tar::EntryType::Regular | tar::EntryType::Continuous if !rel.as_os_str().is_empty() => {
                        let written = target.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::File::create(&target)).and_then(|f| std::io::copy(&mut std::io::Read::take(&mut entry, MAX_BYTES - tree.bytes), &mut counting(f)));
                        match written {
                            Ok(n) => {
                                mark_downloaded(&target);
                                tree.files += 1;
                                tree.bytes += n;
                            }
                            Err(_) => {
                                let _ = std::fs::remove_file(&target);
                                tree.skipped += 1;
                            }
                        }
                    }
                    // второе имя того же файла (жёсткая ссылка): копия уже скачанного файла
                    tar::EntryType::Link if !rel.as_os_str().is_empty() => {
                        let from = entry.link_name().ok().flatten().and_then(|l| inside(&l)).map(|l| dest.join(l));
                        let copied = from.filter(|f| f.is_file()).map(|f| target.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::copy(f, &target)));
                        match copied {
                            Some(Ok(n)) => {
                                tree.files += 1;
                                tree.bytes += n;
                            }
                            _ => tree.skipped += 1,
                        }
                    }
                    _ => tree.skipped += 1,
                }
            }
        }
        Err(e) => broken = e.to_string(),
    }
    broken
}

/// Самое большее для служебной записи архива (длинное имя, расширенные заголовки): их библиотека
/// tar читает в память целиком, и машина могла бы объявить запись в гигабайты.
pub const MAX_META: u64 = 1 << 20;

/// Проверка потока tar до того, как его увидит библиотека: следит за границами записей и обрывает
/// поток, если служебная запись (L, K, x, g) объявлена больше MAX_META. Сами данные не трогает.
pub struct TarGuard<R> {
    inner: R,
    /// Сколько байт текущей записи (с выравниванием до 512) ещё пропустить до следующего заголовка.
    skip: u64,
    /// Сколько из них - сами данные записи (а не выравнивание).
    data: u64,
    head: Vec<u8>,
    /// Содержимое текущей записи PAX (x): в ней может быть size= для следующего файла.
    pax: Option<Vec<u8>>,
    /// Размер следующего файла из записи PAX: он заменяет размер из заголовка, как и в библиотеке.
    pax_size: Option<u64>,
}

impl<R> TarGuard<R> {
    pub fn new(inner: R) -> Self {
        TarGuard { inner, skip: 0, data: 0, head: Vec::with_capacity(512), pax: None, pax_size: None }
    }
}

fn bad(key: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, crate::lang::t(key))
}

/// Размер из заголовка tar: восьмеричные цифры или, если старший бит первого байта поднят, двоичное
/// число (так пишут размеры больше 8 ГБ). Значение больше 64 бит - не размер, а подлог.
pub fn header_size(field: &[u8]) -> Option<u64> {
    if field.first().map(|b| b & 0x80 != 0).unwrap_or(false) {
        let (high, low) = field.split_at(field.len().saturating_sub(8));
        if high.first().map(|b| b & 0x7f != 0).unwrap_or(false) || high.iter().skip(1).any(|b| *b != 0) {
            return None;
        }
        Some(low.iter().fold(0u64, |n, b| (n << 8) | *b as u64))
    } else {
        field.iter().skip_while(|b| **b == b' ').take_while(|b| (b'0'..=b'7').contains(b)).try_fold(0u64, |n, b| n.checked_mul(8)?.checked_add((b - b'0') as u64))
    }
}

/// size= из записи PAX («длина ключ=значение\n» подряд).
fn pax_size(record: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(record);
    text.lines().filter_map(|l| l.split_once(' ').map(|(_, kv)| kv)).find_map(|kv| kv.strip_prefix("size=")).and_then(|v| v.trim().parse().ok())
}

impl<R: std::io::Read> std::io::Read for TarGuard<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let mut rest = &buf[..n];
        while !rest.is_empty() {
            if self.skip > 0 {
                let k = (self.skip.min(rest.len() as u64)) as usize;
                let body = (self.data.min(k as u64)) as usize;
                if let Some(pax) = self.pax.as_mut() {
                    pax.extend_from_slice(&rest[..body]);
                }
                self.data -= body as u64;
                self.skip -= k as u64;
                rest = &rest[k..];
                if self.skip == 0 {
                    if let Some(pax) = self.pax.take() {
                        self.pax_size = pax_size(&pax);
                    }
                }
                continue;
            }
            let k = (512 - self.head.len()).min(rest.len());
            self.head.extend_from_slice(&rest[..k]);
            rest = &rest[k..];
            if self.head.len() < 512 {
                break;
            }
            let kind = self.head[156];
            let size = header_size(&self.head[124..136]);
            let empty = self.head.iter().all(|b| *b == 0);
            self.head.clear();
            if empty {
                continue;
            }
            let Some(mut size) = size else { return Err(bad("files.invalid_size_in_an_archive")) };
            let meta = matches!(kind, b'L' | b'K' | b'x' | b'g');
            if meta && size > MAX_META {
                return Err(bad("files.an_archive_metadata_record_is"));
            }
            if kind == b'x' {
                self.pax = Some(Vec::with_capacity(size as usize));
            } else if !meta {
                if let Some(s) = self.pax_size.take() {
                    size = s;
                }
            }
            self.data = size;
            self.skip = size.div_ceil(512).checked_mul(512).ok_or_else(|| bad("files.invalid_size_in_an_archive"))?;
            if self.skip == 0 {
                if let Some(pax) = self.pax.take() {
                    self.pax_size = pax_size(&pax);
                }
            }
        }
        Ok(n)
    }
}
