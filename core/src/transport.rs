//! SSH-транспорт ядра (russh): вход по ключу, проверка ключа хоста, вход через машину-прыжок,
//! выполнение команд с ограничением вывода и времени. Снаружи - блокирующий API; внутри один
//! runtime tokio на процесс, он создаётся при первом обращении.
//!
//! Ключ хоста проверяется ДО входа: без известного отпечатка или при несовпадении ключ не
//! отправляется на машину. Доверять новому хосту (TOFU) или нет - решает приложение, не транспорт.

use crate::config::Machine;
use crate::poll;
use russh::client::{self, Handle};
use russh::keys::{decode_secret_key, ssh_key::HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::ChannelMsg;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const AUTH_TIMEOUT: Duration = Duration::from_secs(20);

/// Ошибка транспорта; её же отдаём в Kotlin.
#[derive(Debug, uniffi::Error)]
pub enum SshError {
    /// Ключ хоста не известен: приложение показывает отпечаток и спрашивает, доверять ли.
    /// `trust_key` - ключ в хранилище доверенных ("host:port" или "прыжок:порт>host:port"), `label` -
    /// имя машины, чей это ключ, `jump` - это машина входа, а не цель.
    HostKeyUnknown { label: String, trust_key: String, jump: bool, host: String, port: u16, fingerprint: String },
    /// Ключ хоста не совпал с ожидаемым; вход не выполнялся.
    HostKeyChanged { label: String, trust_key: String, jump: bool, host: String, port: u16, expected: String, got: String },
    /// Всё остальное - готовая фраза для человека.
    Failed { text: String },
}

impl std::fmt::Display for SshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SshError::HostKeyUnknown { host, fingerprint, .. } => write!(f, "{}", crate::ptr!("phone.host_key_unknown", host = host, fingerprint = fingerprint)),
            SshError::HostKeyChanged { host, expected, got, .. } => write!(f, "{}", crate::ptr!("phone.host_key_changed", host = host, expected = expected, got = got)),
            SshError::Failed { text } => f.write_str(text),
        }
    }
}

impl std::error::Error for SshError {}

fn failed(raw: &str) -> SshError {
    SshError::Failed { text: crate::ssh_text::explain(raw) }
}

#[derive(Clone)]
pub struct Target {
    /// Название машины для диалогов.
    pub label: String,
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// Ключ отпечатка хоста в хранилище: прямое подключение - "host:port" (как раньше), через машину входа -
/// "прыжок:порт>host:port", чтобы одинаковые адреса за разными прыжками не делили одно доверие.
pub fn trust_key(t: &Target, via: Option<&Target>) -> String {
    match via {
        None => format!("{}:{}", t.host, t.port),
        Some(j) => format!("{}:{}>{}:{}", j.host, j.port, t.host, t.port),
    }
}

/// Подпись ключом в аппаратном хранилище: по данным отдаёт подпись ECDSA в DER (или текст ошибки).
pub type SignFn = Arc<dyn Fn(Vec<u8>) -> Result<Vec<u8>, String> + Send + Sync>;

/// Как входить: закрытым ключом в формате OpenSSH (или PEM/PPK) с фразой-паролем или без, либо
/// ключом ECDSA P-256, закрытая часть которого не покидает хранилище телефона.
#[derive(Clone)]
pub enum Auth {
    /// Секреты стираются из памяти при освобождении.
    Key { key: Zeroizing<Vec<u8>>, passphrase: Option<Zeroizing<String>> },
    /// `public` - открытый ключ в бинарном виде SSH; подпись делает `sign`.
    External { public: Vec<u8>, sign: SignFn },
}

/// Подписывает запросы russh внешним ключом: russh отдаёт данные, ждёт их же с дописанной подписью.
struct External(SignFn);

enum SignErr {
    Send,
    Sign(String),
}

impl From<russh::SendError> for SignErr {
    fn from(_: russh::SendError) -> Self {
        SignErr::Send
    }
}

impl russh::Signer for External {
    type Error = SignErr;

    async fn auth_sign(&mut self, _key: &russh::keys::agent::AgentIdentity, _hash: Option<HashAlg>, mut data: Vec<u8>) -> Result<Vec<u8>, SignErr> {
        // вызов в Kotlin блокирующий (в будущем может ждать пальца): не занимаем поток runtime
        let (sign, d) = (self.0.clone(), data.clone());
        let der = tokio::task::spawn_blocking(move || sign(d)).await.map_err(|e| SignErr::Sign(e.to_string()))?.map_err(SignErr::Sign)?;
        let blob = crate::keys::der_to_ssh_signature(&der).ok_or_else(|| SignErr::Sign("bad signature".into()))?;
        data.extend((blob.len() as u32).to_be_bytes());
        data.extend(blob);
        Ok(data)
    }
}

/// Одна ступень входа: куда, чем и какой отпечаток ключа хоста ожидаем (`SHA256:...`).
pub type Hop = (Target, Auth, Option<String>);

/// Результат проверки ключа хоста, общий для обработчика и вызывающего.
#[derive(Default)]
struct Seen {
    fingerprint: Option<String>,
    accepted: bool,
}

struct Check {
    expected: Option<String>,
    seen: Arc<Mutex<Seen>>,
}

impl client::Handler for Check {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        // сертификаты хоста не поддерживаем: без отпечатка обычного ключа доверять нечему
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else { return Ok(false) };
        let fp = key.fingerprint(HashAlg::Sha256).to_string();
        // ожидаемых отпечатков может быть несколько через пробел (у хоста из импорта по QR разные типы ключей)
        let ok = self.expected.as_deref().is_some_and(|e| e.split(' ').any(|x| x == fp));
        *self.seen.lock().unwrap() = Seen { fingerprint: Some(fp), accepted: ok };
        Ok(ok)
    }
}

pub(crate) fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime"))
}

fn config() -> Arc<client::Config> {
    Arc::new(client::Config { keepalive_interval: Some(Duration::from_secs(15)), keepalive_max: 3, ..Default::default() })
}

/// Рукопожатие по готовому потоку. Ключ хоста проверен до возврата. `key` - ключ доверия этого хоста,
/// `jump` - хост является машиной входа.
async fn handshake<S>(stream: S, t: &Target, auth: &Auth, expected: Option<String>, key: &str, jump: bool) -> Result<Handle<Check>, SshError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let seen = Arc::new(Mutex::new(Seen::default()));
    let host_err = |seen: &Mutex<Seen>, expected: &Option<String>| {
        let s = seen.lock().unwrap();
        let got = s.fingerprint.clone()?;
        if s.accepted {
            return None;
        }
        Some(match expected {
            None => SshError::HostKeyUnknown { label: t.label.clone(), trust_key: key.into(), jump, host: t.host.clone(), port: t.port, fingerprint: got },
            Some(e) => SshError::HostKeyChanged { label: t.label.clone(), trust_key: key.into(), jump, host: t.host.clone(), port: t.port, expected: e.clone(), got },
        })
    };
    let handler = Check { expected: expected.clone(), seen: seen.clone() };
    let mut handle = match tokio::time::timeout(CONNECT_TIMEOUT, client::connect_stream(config(), stream, handler)).await {
        Err(_) => return Err(failed("timed out")),
        Ok(Err(e)) => return Err(host_err(&seen, &expected).unwrap_or_else(|| failed(&e.to_string()))),
        Ok(Ok(h)) => h,
    };
    if let Some(e) = host_err(&seen, &expected) {
        return Err(e);
    }
    let attempt = async {
        Ok::<_, SshError>(match auth {
            Auth::Key { key, passphrase } => {
                let text = std::str::from_utf8(key).map_err(|_| bad_key())?;
                let key = decode_secret_key(text, passphrase.as_ref().map(|p| p.as_str()).filter(|p| !p.is_empty())).map_err(|_| bad_key())?;
                let hash = if key.algorithm().is_rsa() { handle.best_supported_rsa_hash().await.map_err(|e| failed(&e.to_string()))?.flatten() } else { None };
                handle.authenticate_publickey(t.user.clone(), PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await.map_err(|e| e.to_string())
            }
            Auth::External { public, sign } => {
                let key = russh::keys::ssh_key::PublicKey::from_bytes(public).map_err(|_| bad_key())?;
                handle.authenticate_publickey_with(t.user.clone(), key, None, &mut External(sign.clone())).await.map_err(|e| match e {
                    SignErr::Send => "connection closed".to_string(),
                    SignErr::Sign(s) => s,
                })
            }
        })
    };
    let Ok(res) = tokio::time::timeout(AUTH_TIMEOUT, attempt).await else {
        return Err(SshError::Failed { text: crate::ptr!("phone.auth_timeout", secs = AUTH_TIMEOUT.as_secs()) });
    };
    let res = res?;
    match res {
        Ok(r) if r.success() => Ok(handle),
        Ok(_) => Err(failed("permission denied")),
        Err(e) => Err(host_err(&seen, &expected).unwrap_or_else(|| failed(&e))),
    }
}

pub fn bad_key() -> SshError {
    SshError::Failed { text: crate::phone_lang::t("phone.key_unreadable").into() }
}

async fn tcp(t: &Target) -> Result<tokio::net::TcpStream, SshError> {
    match tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect((t.host.as_str(), t.port))).await {
        Err(_) => Err(failed("timed out")),
        Ok(Err(e)) if is_dns(&e) => Err(SshError::Failed {
            // текст трея говорит про VPN «на этом компьютере» - на телефоне своя фраза
            text: crate::ptr!("phone.name_not_found", host = t.host),
        }),
        Ok(Err(e)) => Err(failed(&e.to_string())),
        Ok(Ok(s)) => {
            let _ = s.set_nodelay(true);
            Ok(s)
        }
    }
}

/// Ошибка поиска имени (getaddrinfo), а не соединения: у Rust это текст «failed to lookup address …».
fn is_dns(e: &std::io::Error) -> bool {
    let l = e.to_string().to_lowercase();
    l.contains("lookup address") || l.contains("resolve") || l.contains("name or service not known") || l.contains("no address associated")
}

pub struct Output {
    pub code: i32,
    pub out: String,
    pub err: String,
}

/// Открытая сессия. Закрывается через `close()` или при Drop.
pub struct Session {
    handle: Option<Handle<Check>>,
    // машина-прыжок живёт, пока жива сессия через неё
    jump: Option<Handle<Check>>,
}

impl Session {
    pub fn connect(target: &Target, auth: &Auth, known_fingerprint: Option<&str>, jump: Option<&Hop>) -> Result<Session, SshError> {
        rt().block_on(async {
            let fp = known_fingerprint.map(str::to_string);
            let Some((jt, ja, jfp)) = jump else {
                let h = handshake(tcp(target).await?, target, auth, fp, &trust_key(target, None), false).await?;
                return Ok(Session { handle: Some(h), jump: None });
            };
            let wrap = |e: SshError| match e {
                SshError::Failed { text } => SshError::Failed { text: crate::ptr!("phone.jump_failed", host = jt.host, text = text) },
                e => e,
            };
            let jh = handshake(tcp(jt).await?, jt, ja, jfp.clone(), &trust_key(jt, None), true).await.map_err(wrap)?;
            let ch = tokio::time::timeout(CONNECT_TIMEOUT, jh.channel_open_direct_tcpip(target.host.clone(), target.port as u32, "127.0.0.1", 0))
                .await
                .map_err(|_| failed("timed out"))
                .and_then(|r| r.map_err(|e| failed(&e.to_string())))
                .map_err(wrap)?;
            let h = handshake(ch.into_stream(), target, auth, fp, &trust_key(target, Some(jt)), false).await?;
            Ok(Session { handle: Some(h), jump: Some(jh) })
        })
    }

    /// Команда на машине. Вывод обрезается до `cap` байт на поток, по `timeout` канал закрывается.
    /// Как `run_limited` в трее: сбой возвращается кодом -1 и текстом в `err`.
    pub fn exec(&self, command: &str, stdin: Option<&[u8]>, timeout: Duration, cap: usize) -> Output {
        let fail = |err: String| Output { code: -1, out: String::new(), err };
        let Some(handle) = &self.handle else { return fail(crate::phone_lang::t("phone.session_closed").into()) };
        rt().block_on(async {
            let mut ch = match tokio::time::timeout(CONNECT_TIMEOUT, handle.channel_open_session()).await {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => return fail(crate::ssh_text::explain(&e.to_string())),
                Err(_) => return fail(crate::ssh_text::explain("timed out")),
            };
            let run = async {
                ch.exec(true, command).await?;
                if let Some(d) = stdin {
                    ch.data(d).await?;
                }
                ch.eof().await?;
                let (mut out, mut err, mut code, mut signal) = (Vec::new(), Vec::new(), None, false);
                while let Some(msg) = ch.wait().await {
                    match msg {
                        ChannelMsg::Data { data } => out.extend_from_slice(&data[..data.len().min(cap.saturating_sub(out.len()))]),
                        ChannelMsg::ExtendedData { data, .. } => err.extend_from_slice(&data[..data.len().min(cap.saturating_sub(err.len()))]),
                        ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status as i32),
                        ChannelMsg::ExitSignal { .. } => signal = true,
                        _ => {}
                    }
                }
                Ok::<_, russh::Error>((out, err, code, signal))
            };
            let res = tokio::time::timeout(timeout, run).await;
            let _ = ch.close().await;
            match res {
                Err(_) => fail(crate::ptr!("phone.no_response", secs = timeout.as_secs())),
                Ok(Err(e)) => fail(crate::ssh_text::explain(&e.to_string())),
                Ok(Ok((out, err, code, signal))) => {
                    let mut err = String::from_utf8_lossy(&err).trim().to_string();
                    if code.is_none() {
                        let why = if signal { crate::phone_lang::t("phone.killed_by_signal") } else { crate::phone_lang::t("phone.closed_no_exit") };
                        err = if err.is_empty() { why.into() } else { format!("{why}: {err}") };
                    }
                    Output { code: code.unwrap_or(-1), out: String::from_utf8_lossy(&out).into_owned(), err }
                }
            }
        })
    }

    /// Канал с терминалом (pty `xterm-256color`): `command` - строка для `exec` (как `ssh -t host <команда>` трея),
    /// без неё - оболочка пользователя.
    pub fn open_pty(&self, cols: u32, rows: u32, command: Option<&str>) -> Result<russh::Channel<client::Msg>, String> {
        let Some(handle) = &self.handle else { return Err(crate::phone_lang::t("phone.session_closed").into()) };
        rt().block_on(async {
            let timed = |e: russh::Error| crate::ssh_text::explain(&e.to_string());
            let ch = tokio::time::timeout(CONNECT_TIMEOUT, handle.channel_open_session()).await.map_err(|_| crate::ssh_text::explain("timed out"))?.map_err(timed)?;
            ch.request_pty(true, "xterm-256color", cols, rows, 0, 0, &[]).await.map_err(timed)?;
            match command {
                Some(c) => ch.exec(true, c).await,
                None => ch.request_shell(true).await,
            }
            .map_err(timed)?;
            Ok(ch)
        })
    }

    /// Канал для команды без терминала, чтобы гнать данные потоком (файлы): ввод и вывод читает вызывающий.
    pub fn open_exec(&self, command: &str) -> Result<russh::Channel<client::Msg>, String> {
        let Some(handle) = &self.handle else { return Err(crate::phone_lang::t("phone.session_closed").into()) };
        rt().block_on(async {
            let timed = |e: russh::Error| crate::ssh_text::explain(&e.to_string());
            let ch = tokio::time::timeout(CONNECT_TIMEOUT, handle.channel_open_session()).await.map_err(|_| crate::ssh_text::explain("timed out"))?.map_err(timed)?;
            ch.exec(true, command).await.map_err(timed)?;
            Ok(ch)
        })
    }

    pub fn close(self) {}
}

impl Drop for Session {
    fn drop(&mut self) {
        // закрываем в фоне: Drop может случиться где угодно; сначала целевую сессию, потом прыжок
        let (h, j) = (self.handle.take(), self.jump.take());
        rt().spawn(async move {
            for x in [h, j].into_iter().flatten() {
                let _ = x.disconnect(russh::Disconnect::ByApplication, "", "en").await;
            }
        });
    }
}

/// Опрос машины как в трее: тот же сценарий `poll::script`, тот же разбор. `{SUDO}` в сценарии опроса
/// нет (его используют только действия), поэтому здесь ничего не подставляется.
pub fn poll_machine(s: &Session, m: &Machine) -> Result<poll::Status, String> {
    let script = poll::script(m);
    // как `ssh::script_args` в трее: сценарий уходит в одинарных кавычках, значит, кавычек в нём быть не должно
    if script.chars().any(|c| "\"'%`\r\n".contains(c)) {
        return Err(crate::phone_lang::t("phone.bad_poll_script").into());
    }
    let out = s.exec(&format!("sh -c 'export LC_ALL=C; {script}'"), None, Duration::from_secs(20), 4 << 20);
    poll::parse(&out.out, m, None).ok_or_else(|| {
        if out.err.is_empty() { crate::phone_lang::t("phone.answer_not_understood").into() } else { crate::ssh_text::explain(&out.err) }
    })
}

/// Сценарий действия на машине в фоне, как `run_action` трея: `sh -c 'export LC_ALL=C; ...'` без терминала.
/// Сценарий уходит в одинарных кавычках, поэтому кавычек в нём быть не должно (как в `ssh::script_args` трея).
pub fn run_script(s: &Session, script: &str, timeout: Duration, cap: usize) -> Result<Output, String> {
    if script.chars().any(|c| "\"'%`\r\n".contains(c)) {
        return Err(crate::phone_lang::t("phone.bad_script").into());
    }
    Ok(s.exec(&format!("sh -c 'export LC_ALL=C; {script}'"), None, timeout, cap))
}
