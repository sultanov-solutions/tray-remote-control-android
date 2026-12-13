//! Файлы машины и её контейнеров для приложения. Сценарии, разбор списка и защищённая распаковка tar
//! перенесены из трея в `files.rs` без изменений; здесь - только то, чего в трее нет: запуск этих
//! сценариев по russh (путь и имена идут на ВВОД сценария, не в команду), потоковая передача с
//! отменой и ходом, вход тем же путём, что опрос и действия, и API для Kotlin.
//!
//! Контейнер Docker - как в трее: его «файлы» - это папки машины, подключённые к контейнеру
//! (`files_container_folders`), а обычные операции идут по ssh на самой машине.

use shared::files::{explain, join, local_name_ok, name_ok, new_dir, parse_list, path_ok, pod_script, unpack, Tree};
use shared::files::{DELETE, DELETE_TREE, LIST, MAX_ANSWER, MAX_BYTES, MAX_ERRORS, MEASURE, MKDIR, PACK, READ, RENAME, WRITE};
use crate::actions::{find_container, session};
use crate::kube_api::{pod_conn, Ev, Exec, PodConn};
use crate::transport::{poll_machine, rt, Output, Session, SshError};
use crate::{machine, phone_config, phone_lang, KeySigner, PhoneKey};
use russh::ChannelMsg;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Короткие команды (список, переименование...) ждут ответ не дольше минуты.
const TIMEOUT: Duration = Duration::from_secs(60);
/// Текстовый файл для правки: самое большее 1 МиБ в обе стороны (запись - с запасом).
const MAX_TEXT: u64 = 1 << 20;
const MAX_WRITE: usize = 4 << 20;
const CHUNK: u32 = 64 << 10;
/// Вторая половина безопасной замены при загрузке: файл сначала целиком ложится во временный, и только
/// потом встаёт на место. Папку на месте файла не трогает.
const MOVE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r a; IFS= read -r b; if [ -d "$b" ] && [ ! -L "$b" ]; then echo this is a folder >&2; exit 5; fi; mv -f -- "$a" "$b"'"#;

/// Что открыть: сама машина или запущенный на ней контейнер (имя проверяется по свежему `docker ps -a`).
#[derive(uniffi::Enum)]
pub enum FilesTarget {
    Machine,
    Container { name: String },
    /// Контейнер пода Kubernetes: сценарии идут через exec по WebSocket. `machine_id` вызова не используется
    /// (машина входа берётся из кластера). `kubeconfig` - расшифрованный текст на один вызов, нигде не хранится.
    Pod { cluster: String, kubeconfig: String, context: Option<String>, namespace: String, pod: String, container: String },
}

/// Где идут сценарии: на машине по SSH или в контейнере пода.
enum Conn {
    Ssh(Arc<Session>),
    Pod(Box<PodConn>),
}

/// Канал команды: SSH или exec пода; события у обоих общие.
enum Chan {
    Ssh(russh::Channel<russh::client::Msg>),
    Pod(Exec),
}

impl Chan {
    async fn data(&mut self, d: &[u8]) -> Result<(), String> {
        match self {
            Chan::Ssh(c) => c.data(d).await.map_err(|e| crate::ssh_text::explain(&e.to_string())),
            Chan::Pod(x) => x.stdin(d).await,
        }
    }

    async fn eof(&mut self) {
        match self {
            Chan::Ssh(c) => drop(c.eof().await),
            Chan::Pod(x) => drop(x.close_stdin().await),
        }
    }

    /// Следующее событие; `None` - канал закрыт.
    async fn next(&mut self) -> Option<Ev> {
        match self {
            Chan::Ssh(c) => loop {
                match c.wait().await? {
                    ChannelMsg::Data { data } => return Some(Ev::Stdout(data.to_vec())),
                    ChannelMsg::ExtendedData { data, .. } => return Some(Ev::Stderr(data.to_vec())),
                    ChannelMsg::ExitStatus { exit_status } => return Some(Ev::Exit(exit_status as i32)),
                    _ => {}
                }
            },
            Chan::Pod(x) => x.next().await,
        }
    }

    async fn close(&mut self) {
        match self {
            Chan::Ssh(c) => drop(c.close().await),
            Chan::Pod(x) => x.close().await,
        }
    }
}

impl Conn {
    /// Канал для потоковой команды. `close_input` - команде нужен конец ввода (запись файла): у пода без v5
    /// его не подать, и отказ приходит до отправки первого байта.
    fn open(&self, script: &str, close_input: bool) -> Result<Chan, String> {
        match self {
            Conn::Ssh(s) => s.open_exec(script).map(Chan::Ssh),
            Conn::Pod(p) => {
                let x = p.open(&["sh", "-c", &pod_script(script)], false)?;
                if close_input && !x.v5 {
                    return Err(phone_lang::t("phone.kube_upload_old").into());
                }
                Ok(Chan::Pod(x))
            }
        }
    }

    /// Короткая команда с вводом: как `Session::exec` (сбой - код -1 и текст в `err`, вывод обрезается до `cap`).
    fn exec(&self, script: &str, stdin: Option<&[u8]>, timeout: Duration, cap: usize, close_input: bool) -> Output {
        let fail = |err: String| Output { code: -1, out: String::new(), err };
        let mut x = match self {
            Conn::Ssh(s) => return s.exec(script, stdin, timeout, cap),
            Conn::Pod(p) => match p.open(&["sh", "-c", &pod_script(script)], false) {
                Ok(x) => x,
                Err(e) => return fail(e),
            },
        };
        if close_input && !x.v5 {
            return fail(phone_lang::t("phone.kube_upload_old").into());
        }
        rt().block_on(async {
            let run = async {
                if let Some(d) = stdin {
                    x.stdin(d).await?;
                }
                x.close_stdin().await?;
                let (mut out, mut err, mut code) = (Vec::new(), Vec::new(), None);
                while let Some(ev) = x.next().await {
                    match ev {
                        Ev::Stdout(d) => out.extend_from_slice(&d[..d.len().min(cap.saturating_sub(out.len()))]),
                        Ev::Stderr(d) => err.extend_from_slice(&d[..d.len().min(cap.saturating_sub(err.len()))]),
                        Ev::Exit(c) => code = Some(c),
                        Ev::Failure(m) => err.extend_from_slice(m.as_bytes()),
                    }
                }
                Ok::<_, String>((out, err, code))
            };
            let res = tokio::time::timeout(timeout, run).await;
            x.close().await;
            match res {
                Err(_) => fail(crate::ptr!("phone.no_response", secs = timeout.as_secs())),
                Ok(Err(e)) => fail(e),
                Ok(Ok((out, err, code))) => {
                    let mut err = String::from_utf8_lossy(&err).trim().to_string();
                    if code.is_none() && err.is_empty() {
                        err = phone_lang::t("phone.closed_no_exit").into();
                    }
                    Output { code: code.unwrap_or(-1), out: String::from_utf8_lossy(&out).into_owned(), err }
                }
            }
        })
    }
}

#[derive(uniffi::Enum, Debug, PartialEq)]
pub enum FileKind {
    Dir,
    File,
    /// Сломанная ссылка, устройство и прочее: трей даёт только вид «прочее».
    Other,
}

#[derive(uniffi::Record, Debug)]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    pub size: u64,
    /// Секунды с 1970 года; 0 - неизвестно.
    pub mtime: u64,
}

#[derive(uniffi::Record, Debug)]
pub struct Listing {
    /// Настоящий путь папки (после переходов по ссылкам).
    pub path: String,
    pub entries: Vec<FileEntry>,
}

#[derive(uniffi::Record, Debug)]
pub struct FileText {
    pub size: u64,
    /// Файл больше запрошенного: показана только его начало, править такой нельзя.
    pub truncated: bool,
    pub text: String,
}

/// Итог скачивания папки в локальную папку приложения.
#[derive(uniffi::Record, Debug)]
pub struct FolderResult {
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    /// Пусто - копия полная.
    pub warning: String,
}

/// Папка машины, подключённая к контейнеру: `host` - путь на машине, `inside` - внутри контейнера.
#[derive(uniffi::Record, Debug)]
pub struct MountDir {
    pub host: String,
    pub inside: String,
}

/// Куда приложение принимает скачиваемые байты. Ошибка записи (нет места...) отменяет передачу.
#[uniffi::export(with_foreign)]
pub trait ByteSink: Send + Sync {
    fn write(&self, data: Vec<u8>) -> Result<(), SshError>;
}

/// Откуда приложение отдаёт загружаемые байты: не больше `max` за раз, пустой ответ - конец.
#[uniffi::export(with_foreign)]
pub trait ByteSource: Send + Sync {
    fn read(&self, max: u32) -> Result<Vec<u8>, SshError>;
}

/// Ход передачи и отмена. `progress` зовётся из потока передачи не чаще раза в ~150 мс.
#[uniffi::export(with_foreign)]
pub trait TransferObserver: Send + Sync {
    fn progress(&self, done: u64, total: u64);
    fn cancelled(&self) -> bool;
}

fn failed(text: impl Into<String>) -> SshError {
    SshError::Failed { text: text.into() }
}

fn cancelled() -> SshError {
    failed(phone_lang::t("phone.cancelled"))
}

fn bad_name() -> SshError {
    failed(crate::lang::t("files.invalid_name"))
}

fn bad_path() -> SshError {
    failed(crate::lang::t("files.invalid_path"))
}

/// Вход на машину, как у действий; для контейнера имя ещё раз сверяется со свежим списком.
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
fn connect(settings_text: &str, machine_id: &str, target: &FilesTarget, keys: &[PhoneKey], default_key: &Option<String>, signer: &Arc<dyn KeySigner>, fingerprints: &HashMap<String, String>) -> Result<Conn, SshError> {
    // под: имена проверяются до сети, под и контейнер - по свежему списку подов кластера
    if let FilesTarget::Pod { cluster, kubeconfig, context, namespace, pod, container } = target {
        return pod_conn(settings_text, cluster, kubeconfig, context.as_deref(), namespace, pod, container, keys, default_key.as_deref(), signer, fingerprints).map(|p| Conn::Pod(Box::new(p)));
    }
    connect_machine(settings_text, machine_id, target, keys, default_key, signer, fingerprints).map(Conn::Ssh)
}

#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
fn connect_machine(settings_text: &str, machine_id: &str, target: &FilesTarget, keys: &[PhoneKey], default_key: &Option<String>, signer: &Arc<dyn KeySigner>, fingerprints: &HashMap<String, String>) -> Result<Arc<Session>, SshError> {
    let cfg = phone_config(settings_text);
    let m = machine(&cfg, machine_id)?;
    if let FilesTarget::Container { name } = target {
        if !m.docker {
            return Err(failed(phone_lang::t("phone.docker_off")));
        }
        if !crate::config::safe_container(name) {
            return Err(failed(phone_lang::t("phone.bad_container")));
        }
    }
    let s = session(settings_text, m, &cfg, keys, default_key, signer, fingerprints)?.map_err(|r| failed(r.text))?;
    if let FilesTarget::Container { name } = target {
        find_container(&s, name).map_err(|r| failed(r.text))?;
    }
    Ok(s)
}

fn reply(o: Output) -> Result<String, SshError> {
    if o.code == 0 {
        return Ok(o.out);
    }
    Err(failed(if o.err.contains("not a regular file") { phone_lang::t("phone.not_regular_file").to_string() } else { explain(o.err.as_bytes(), Some(o.code)) }))
}

/// Короткий сценарий: строки `lines` - первые строки ввода (пути и имена), вывод возвращается целиком.
fn run(s: &Conn, script: &str, lines: &[&str]) -> Result<String, SshError> {
    let head: String = lines.iter().map(|l| format!("{l}\n")).collect();
    reply(s.exec(script, Some(head.as_bytes()), TIMEOUT, MAX_ANSWER, false))
}

/// Размер обычного файла и первые `limit` его байт (текстом); устройства, каналы и папки не читаются.
/// Сценарий - тот же, что у `read_head` трея.
fn head(s: &Conn, file: &str, limit: usize) -> Result<(u64, String), SshError> {
    if !path_ok(file) {
        return Err(bad_path());
    }
    let script = format!(r#"sh -c 'IFS= read -r f; [ -f "$f" ] || {{ echo not a regular file >&2; exit 5; }}; wc -c < "$f"; head -c {limit} -- "$f"'"#);
    let out = run(s, &script, &[file])?;
    let unexpected = || failed(crate::lang::t("files.unexpected_answer_from_the_machine"));
    let (first, rest) = out.split_once('\n').ok_or_else(unexpected)?;
    Ok((first.trim().parse::<u64>().map_err(|_| unexpected())?, rest.to_string()))
}

/// Чем кончился обмен: stderr машины, код выхода, сбой нашей записи на ввод.
type Finish = (Vec<u8>, Option<i32>, Option<SshError>);

/// Гонит `script` потоком: `head` и затем байты `source` уходят ему на ввод, его вывод - в `sink`.
/// Ход и отмена - через `obs`; `total` - сколько ожидается (0 - неизвестно). Возвращает число переданных байт.
fn pump(s: &Conn, script: &str, head: &str, source: Option<&dyn ByteSource>, total: u64, obs: &dyn TransferObserver, sink: &mut dyn FnMut(Vec<u8>) -> Result<(), SshError>) -> Result<u64, SshError> {
    let mut ch = s.open(script, source.is_some()).map_err(failed)?;
    let mut done = 0u64;
    let mut last = Instant::now();
    let res = rt().block_on(async {
        let r: Result<Finish, SshError> = async {
            let mut write_err = None;
            if let Err(e) = ch.data(head.as_bytes()).await {
                write_err = Some(failed(e));
            }
            if let (Some(src), None) = (source, &write_err) {
                loop {
                    if obs.cancelled() {
                        return Err(cancelled());
                    }
                    let chunk = src.read(CHUNK)?;
                    if chunk.is_empty() {
                        break;
                    }
                    if let Err(e) = ch.data(&chunk[..]).await {
                        write_err = Some(failed(e));
                        break;
                    }
                    done += chunk.len() as u64;
                    if last.elapsed() >= Duration::from_millis(150) {
                        obs.progress(done, total);
                        last = Instant::now();
                    }
                }
            }
            ch.eof().await;
            let (mut err, mut code) = (Vec::new(), None);
            let mut received = 0u64;
            loop {
                if obs.cancelled() {
                    return Err(cancelled());
                }
                // ожидание короткими отрезками: так отмену видно, даже если машина молчит
                let msg = match tokio::time::timeout(Duration::from_millis(250), ch.next()).await {
                    Err(_) => continue,
                    Ok(None) => break,
                    Ok(Some(m)) => m,
                };
                match msg {
                    Ev::Stdout(data) => {
                        received += data.len() as u64;
                        if received > MAX_BYTES {
                            return Err(failed(crate::tr!("files.the_file_is_larger_than", v1 = MAX_BYTES >> 30)));
                        }
                        sink(data.clone())?;
                        done += data.len() as u64;
                        if last.elapsed() >= Duration::from_millis(150) {
                            obs.progress(done, total);
                            last = Instant::now();
                        }
                    }
                    Ev::Stderr(data) => err.extend_from_slice(&data[..data.len().min(MAX_ERRORS.saturating_sub(err.len()))]),
                    Ev::Exit(c) => code = Some(c),
                    Ev::Failure(m) => err.extend_from_slice(m.as_bytes()),
                }
            }
            Ok((err, code, write_err))
        }
        .await;
        ch.close().await;
        r
    });
    let (err, code, write_err) = res?;
    obs.progress(done, total.max(done));
    if code == Some(0) && write_err.is_none() {
        return Ok(done);
    }
    // обрыв без ответа машины - причина в нашей записи или в самом обрыве; иначе говорит машина
    if code.is_none_or(|c| c == 0) && err.is_empty() {
        return Err(write_err.unwrap_or_else(|| failed(phone_lang::t("phone.closed_no_exit"))));
    }
    Err(failed(explain(&err, code)))
}

/// Читает кусками из очереди: так распаковка tar получает поток, который гонит `pump`.
struct ChanReader {
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl std::io::Read for ChanReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos == self.buf.len() {
            match self.rx.recv() {
                Ok(b) => (self.buf, self.pos) = (b, 0),
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Папки, подключённые к контейнеру (как «Открыть папку» в трее): с них удобно начать просмотр файлов.
#[uniffi::export]
pub fn files_container_folders(settings_text: String, machine_id: String, container: String, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>) -> Result<Vec<MountDir>, SshError> {
    let target = FilesTarget::Container { name: container.clone() };
    let s = connect_machine(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    let cfg = phone_config(&settings_text);
    let st = poll_machine(&s, machine(&cfg, &machine_id)?).map_err(failed)?;
    let c = st.containers.iter().flatten().find(|c| c.name == container).ok_or_else(|| failed(crate::ptr!("phone.container_unknown", name = container)))?;
    Ok(c.dirs.iter().filter(|(h, _)| path_ok(h)).map(|(host, inside)| MountDir { host: host.clone(), inside: inside.clone() }).collect())
}

/// Содержимое папки; `path` = "~" - домашняя папка пользователя.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_list(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, path: String) -> Result<Listing, SshError> {
    // «~»: сценарий получает пустую строку и берёт $HOME
    let home = path == "~";
    if !home && !path_ok(&path) {
        return Err(bad_path());
    }
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    let out = run(&s, LIST, &[if home { "" } else { &path }])?;
    let (path, entries) = parse_list(&out, &path);
    let kind = |k: char| match k {
        'd' => FileKind::Dir,
        'f' => FileKind::File,
        _ => FileKind::Other,
    };
    Ok(Listing { path, entries: entries.into_iter().map(|e| FileEntry { name: e.name, kind: kind(e.kind), size: e.size, mtime: e.mtime }).collect() })
}

/// Начало текстового файла для правки (не больше `max_bytes`, и не больше 1 МиБ). Двоичные и не UTF-8 файлы отвергаются.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_read(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, path: String, max_bytes: u64) -> Result<FileText, SshError> {
    let limit = max_bytes.clamp(1, MAX_TEXT);
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    let (size, text) = head(&s, &path, limit as usize)?;
    let truncated = size > limit;
    // как в трее: нулевой байт в начале - двоичный файл; и текст, который не читается как UTF-8, править нельзя
    if text.bytes().take(8192).any(|b| b == 0) || (!truncated && text.contains('\u{FFFD}')) {
        return Err(failed(phone_lang::t("phone.not_text")));
    }
    Ok(FileText { size, truncated, text })
}

/// Записывает файл на месте (права и владелец остаются прежними), как загрузка из памяти в трее.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_write(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, path: String, data: Vec<u8>) -> Result<(), SshError> {
    if !path_ok(&path) {
        return Err(bad_path());
    }
    if data.len() > MAX_WRITE {
        return Err(failed(phone_lang::t("phone.too_big")));
    }
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    let mut input = format!("{path}\n").into_bytes();
    input.extend_from_slice(&data);
    reply(s.exec(WRITE, Some(&input), Duration::from_secs(120), MAX_ERRORS, true)).map(|_| ())
}

#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_mkdir(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, dir: String, name: String) -> Result<(), SshError> {
    if !path_ok(&dir) || !name_ok(&name) {
        return Err(bad_name());
    }
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    run(&s, MKDIR, &[&join(&dir, &name)]).map(|_| ())
}

/// Переименование в той же папке; занятое имя - отказ, ничего не затирается.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_rename(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, dir: String, old: String, new: String) -> Result<(), SshError> {
    if !path_ok(&dir) || !name_ok(&old) || !name_ok(&new) {
        return Err(bad_name());
    }
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    run(&s, RENAME, &[&join(&dir, &old), &join(&dir, &new)]).map(|_| ())
}

/// Удаляет файл или пустую папку; с `all` - папку со всем содержимым. Папки в самом корне (/etc, /home...)
/// целиком не удаляются, как и в трее.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_delete(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, dir: String, name: String, all: bool) -> Result<(), SshError> {
    if !path_ok(&dir) || !name_ok(&name) {
        return Err(bad_name());
    }
    if all && (dir.trim_end_matches('/').is_empty() || dir.split('/').any(|p| p == ".." || p == ".")) {
        return Err(failed(crate::lang::t("files.folders_at_the_very_root")));
    }
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    run(&s, if all { DELETE_TREE } else { DELETE }, &[&join(&dir, &name)]).map(|_| ())
}

/// Скачивает обычный файл машины в `sink`; возвращает число байт.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_download(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, path: String, sink: Arc<dyn ByteSink>, observer: Arc<dyn TransferObserver>) -> Result<u64, SshError> {
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    // сначала проверка, что это обычный файл (а не /dev/zero), заодно размер для хода
    let (size, _) = head(&s, &path, 0)?;
    pump(&s, READ, &format!("{path}\n"), None, size, &*observer, &mut |d| sink.write(d))
}

/// Скачивает папку машины целиком в новую папку внутри `into` (локальная папка приложения): tar с машины
/// распаковывается теми же защитами, что в трее (имена внутри папки, пределы размера и числа записей).
/// Приложение потом переносит результат куда нужно и удаляет.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_download_folder(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, dir: String, name: String, into: String, observer: Arc<dyn TransferObserver>) -> Result<FolderResult, SshError> {
    if !path_ok(&dir) || !name_ok(&name) {
        return Err(bad_name());
    }
    if !local_name_ok(&name) {
        return Err(failed(crate::lang::t("files.this_name_is_not_allowed")));
    }
    let parent = PathBuf::from(into);
    std::fs::create_dir_all(&parent).map_err(|e| failed(crate::tr!("files.could_not_create_the_folder", e = e)))?;
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    // ожидаемый объём (КБ папки) - только для хода
    let total = run(&s, MEASURE, &[&join(&dir, &name)]).ok().and_then(|o| o.split_whitespace().nth(1).and_then(|k| k.parse::<u64>().ok())).unwrap_or(0) * 1024;
    let dest = new_dir(&parent, &name).map_err(failed)?;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(8);
    let to = dest.clone();
    let worker = std::thread::spawn(move || {
        let mut tree = Tree::default();
        let broken = unpack(ChanReader { rx, buf: Vec::new(), pos: 0 }, &to, &mut tree);
        (tree, broken)
    });
    let sent = pump(&s, PACK, &format!("{dir}\n{name}\n"), None, total, &*observer, &mut |d| tx.send(d).map_err(|_| failed("")));
    drop(tx);
    let (mut tree, broken) = worker.join().map_err(|_| failed("unpack failed"))?;
    let clean = |e: SshError| {
        let _ = std::fs::remove_dir_all(&dest);
        e
    };
    if observer.cancelled() {
        return Err(clean(cancelled()));
    }
    if sent.is_err() || !broken.is_empty() {
        // что-то не дошло: если ничего не получено - ошибка, иначе копия с пометкой «неполная»
        let why = if broken.is_empty() { sent.err().map(|e| e.to_string()).unwrap_or_default() } else { broken };
        if tree.files == 0 && tree.skipped == 0 {
            return Err(clean(failed(if why.is_empty() { crate::lang::t("files.could_not_get_the_folder").to_string() } else { why })));
        }
        tree.warning = if why.is_empty() { crate::lang::t("files.the_copy_may_be_incomplete").to_string() } else { crate::tr!("files.the_copy_is_incomplete_why", why = why) };
    }
    if tree.warning.is_empty() && tree.skipped > 0 {
        tree.warning = crate::tr!("files.skipped_n_item_s_links", n = tree.skipped);
    }
    Ok(FolderResult { path: dest.display().to_string(), files: tree.files as u64, bytes: tree.bytes, skipped: tree.skipped as u64, warning: tree.warning })
}

/// Загружает файл из `source` в папку `dir` под именем `name`: байты сначала идут во временный файл рядом
/// (`.trc-*.part`), и только целиком принятый встаёт на место (существующий файл заменяется). Отмена или сбой
/// временный файл удаляют; готовый файл при этом не страдает.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn files_upload(settings_text: String, machine_id: String, target: FilesTarget, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, dir: String, name: String, total: u64, source: Arc<dyn ByteSource>, observer: Arc<dyn TransferObserver>) -> Result<(), SshError> {
    if !path_ok(&dir) || !name_ok(&name) {
        return Err(bad_name());
    }
    let s = connect(&settings_text, &machine_id, &target, &keys, &default_key, &signer, &fingerprints)?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = join(&dir, &format!(".trc-{}-{nanos}.part", std::process::id()));
    let r = pump(&s, WRITE, &format!("{tmp}\n"), Some(&*source), total, &*observer, &mut |_| Ok(())).and_then(|_| run(&s, MOVE, &[&tmp, &join(&dir, &name)]).map(|_| ()));
    if r.is_err() {
        let _ = run(&s, DELETE, &[&tmp]);
    }
    r
}
