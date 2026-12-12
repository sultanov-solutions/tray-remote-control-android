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
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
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

/// Соединение с машиной; закрывается при освобождении (в фоне: Drop может случиться где угодно).
struct Link(Option<Handle<Check>>);

impl std::ops::Deref for Link {
    type Target = Handle<Check>;
    fn deref(&self) -> &Handle<Check> {
        self.0.as_ref().expect("link")
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            rt().spawn(async move {
                let _ = h.disconnect(russh::Disconnect::ByApplication, "", "en").await;
            });
        }
    }
}

/// Соединение с целью и (если есть) с машиной-прыжком; прыжок общий для всех машин за ним.
struct Conn {
    link: Link,
    // держит общий прыжок живым, пока жива эта сессия
    _jump: Option<Arc<Link>>,
}

/// Выдаёт данные входа в момент подключения: ключ телефона не лежит в памяти, пока соединения нет.
pub type AuthFn = Arc<dyn Fn() -> Result<Auth, SshError> + Send + Sync>;

/// Одна ступень маршрута для пула: `key` - всё, от чего зависит соединение (машина, адрес, ключ,
/// ожидаемый отпечаток); при любом отличии пул не отдаёт чужое соединение.
#[derive(Clone)]
pub struct Leg {
    pub key: String,
    pub target: Target,
    pub fp: Option<String>,
    pub auth: AuthFn,
}

#[derive(Clone)]
pub struct Route {
    pub leg: Leg,
    pub jump: Option<Leg>,
}

type Dial = Box<dyn Fn() -> Result<Conn, SshError> + Send + Sync>;

/// Сессия: одно соединение, по которому открываются каналы. Из пула приходит общей (`Arc`);
/// закрывается, когда её отпустили все и пул тоже.
pub struct Session {
    conn: Mutex<Arc<Conn>>,
    /// Как подключиться заново, если соединение умерло (только у сессий из пула).
    redial: Option<Dial>,
    redial_lock: Mutex<()>,
    dead: AtomicBool,
    used: Mutex<Instant>,
}

const POOL_MAX: usize = 16;
static IDLE_MS: AtomicU64 = AtomicU64::new(300_000);
static POOL: Mutex<BTreeMap<String, Arc<Session>>> = Mutex::new(BTreeMap::new());
static JUMPS: Mutex<BTreeMap<String, (Arc<Link>, Instant)>> = Mutex::new(BTreeMap::new());

/// Через сколько без использования закрывать соединение пула (по умолчанию 5 минут).
pub fn set_idle_timeout(d: Duration) {
    IDLE_MS.store(d.as_millis() as u64, Ordering::Relaxed);
}

fn idle() -> Duration {
    Duration::from_millis(IDLE_MS.load(Ordering::Relaxed))
}

/// Закрывает всё, что простаивает или умерло, раз в секунду (поток запускается при первом входе).
fn start_reaper() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        rt().spawn(async {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let idle = idle();
                // соединение, которое держит терминал или операция (счётчик больше 1), не трогаем
                POOL.lock().unwrap().retain(|_, s| !s.dead() && (Arc::strong_count(s) > 1 || s.used.lock().unwrap().elapsed() < idle));
                JUMPS.lock().unwrap().retain(|_, (l, at)| !l.is_closed() && (Arc::strong_count(l) > 1 || at.elapsed() < idle));
            }
        });
    });
}

/// Закрывает все соединения пула (приложение ушло в фон). Занятые операцией закроются по её окончании.
pub fn close_all() {
    POOL.lock().unwrap().clear();
    JUMPS.lock().unwrap().clear();
}

/// Забывает соединения машины (изменились её настройки, ключ или доверенный отпечаток).
pub fn forget(machine_id: &str) {
    let prefix = format!("{machine_id}|");
    POOL.lock().unwrap().retain(|k, _| !k.starts_with(&prefix));
    JUMPS.lock().unwrap().retain(|k, _| !k.starts_with(&prefix));
}

fn wrap_jump(jt: &Target, e: SshError) -> SshError {
    match e {
        SshError::Failed { text } => SshError::Failed { text: crate::ptr!("phone.jump_failed", host = jt.host, text = text) },
        e => e,
    }
}

/// Вход на машину-прыжок.
async fn jump_link(jt: &Target, ja: &Auth, jfp: Option<String>) -> Result<Link, SshError> {
    let h = handshake(tcp(jt).await?, jt, ja, jfp, &trust_key(jt, None), true).await.map_err(|e| wrap_jump(jt, e))?;
    Ok(Link(Some(h)))
}

/// Вход на цель через туннель машины-прыжка.
async fn via_jump(jh: &Link, jt: &Target, target: &Target, auth: &Auth, fp: Option<String>) -> Result<Link, SshError> {
    let ch = tokio::time::timeout(CONNECT_TIMEOUT, jh.channel_open_direct_tcpip(target.host.clone(), target.port as u32, "127.0.0.1", 0))
        .await
        .map_err(|_| failed("timed out"))
        .and_then(|r| r.map_err(|e| failed(&e.to_string())))
        .map_err(|e| wrap_jump(jt, e))?;
    Ok(Link(Some(handshake(ch.into_stream(), target, auth, fp, &trust_key(target, Some(jt)), false).await?)))
}

/// Соединение с машиной-прыжком из пула или новое. Ключ хоста проверяется при каждом новом входе.
fn jump_get(j: &Leg) -> Result<Arc<Link>, SshError> {
    if let Some((l, at)) = JUMPS.lock().unwrap().get_mut(&j.key).filter(|(l, _)| !l.is_closed()) {
        *at = Instant::now();
        return Ok(l.clone());
    }
    let auth = (j.auth)()?;
    let l = Arc::new(rt().block_on(jump_link(&j.target, &auth, j.fp.clone()))?);
    let mut p = JUMPS.lock().unwrap();
    if p.len() >= POOL_MAX {
        if let Some(old) = p.iter().min_by_key(|(_, (_, at))| *at).map(|(k, _)| k.clone()) {
            p.remove(&old);
        }
    }
    p.insert(j.key.clone(), (l.clone(), Instant::now()));
    start_reaper();
    Ok(l)
}

fn dial_route(r: &Route) -> Result<Conn, SshError> {
    let auth = (r.leg.auth)()?;
    let t = &r.leg.target;
    match &r.jump {
        None => Ok(Conn { link: Link(Some(rt().block_on(async { handshake(tcp(t).await?, t, &auth, r.leg.fp.clone(), &trust_key(t, None), false).await })?)), _jump: None }),
        Some(j) => {
            let jh = jump_get(j)?;
            let link = rt().block_on(via_jump(&jh, &j.target, t, &auth, r.leg.fp.clone()))?;
            Ok(Conn { link, _jump: Some(jh) })
        }
    }
}

impl Session {
    fn new(conn: Conn, redial: Option<Dial>) -> Session {
        Session { conn: Mutex::new(Arc::new(conn)), redial, redial_lock: Mutex::new(()), dead: AtomicBool::new(false), used: Mutex::new(Instant::now()) }
    }

    fn dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed) || self.conn.lock().unwrap().link.is_closed()
    }

    /// Соединение без пула (тесты транспорта): подключается как есть, переподключения нет.
    pub fn connect(target: &Target, auth: &Auth, known_fingerprint: Option<&str>, jump: Option<&Hop>) -> Result<Session, SshError> {
        rt().block_on(async {
            let fp = known_fingerprint.map(str::to_string);
            let Some((jt, ja, jfp)) = jump else {
                let h = handshake(tcp(target).await?, target, auth, fp, &trust_key(target, None), false).await?;
                return Ok(Session::new(Conn { link: Link(Some(h)), _jump: None }, None));
            };
            let jh = jump_link(jt, ja, jfp.clone()).await?;
            let link = via_jump(&jh, jt, target, auth, fp).await?;
            Ok(Session::new(Conn { link, _jump: Some(Arc::new(jh)) }, None))
        })
    }

    /// Сессия машины из пула, если для этого маршрута (машина, адрес, ключ, отпечатки) есть живая;
    /// иначе новое подключение с проверкой ключа хоста и помещение в пул.
    pub fn open(route: Route) -> Result<Arc<Session>, SshError> {
        let key = match &route.jump {
            Some(j) => format!("{}>{}", route.leg.key, j.key),
            None => route.leg.key.clone(),
        };
        let live = |p: &BTreeMap<String, Arc<Session>>| p.get(&key).filter(|s| !s.dead()).map(|s| {
            *s.used.lock().unwrap() = Instant::now();
            s.clone()
        });
        if let Some(s) = live(&POOL.lock().unwrap()) {
            return Ok(s);
        }
        let dial = move |r: &Route| dial_route(r);
        let r = route.clone();
        let s = Arc::new(Session::new(dial(&route)?, Some(Box::new(move || dial(&r)))));
        let mut p = POOL.lock().unwrap();
        // другой вызов успел раньше: берём его соединение, своё закроется
        if let Some(other) = live(&p) {
            return Ok(other);
        }
        if p.len() >= POOL_MAX {
            if let Some(old) = p.iter().min_by_key(|(_, s)| *s.used.lock().unwrap()).map(|(k, _)| k.clone()) {
                p.remove(&old);
            }
        }
        p.insert(key, s.clone());
        start_reaper();
        Ok(s)
    }

    /// Открывает канал сеанса на общем соединении (см. `open_with`).
    fn channel(&self) -> Result<russh::Channel<client::Msg>, String> {
        self.open_with(|c| async move { c.link.channel_open_session().await })
    }

    /// Поток TCP от машины до `host:port` (канал direct-tcpip): так телефон доходит до сервера API кластера за машиной.
    pub fn open_tcp(&self, host: &str, port: u16) -> Result<russh::ChannelStream<client::Msg>, String> {
        let host = host.to_string();
        Ok(self.open_with(move |c| {
            let host = host.clone();
            async move { c.link.channel_open_direct_tcpip(host, port as u32, "127.0.0.1", 0).await }
        })?
        .into_stream())
    }

    /// Открывает канал на общем соединении. Не вышло из-за умершего соединения (закрыто или нет ответа) -
    /// подключаемся заново ОДИН раз и пробуем снова; второй сбой - ошибка как раньше.
    fn open_with<F, Fut>(&self, open: F) -> Result<russh::Channel<client::Msg>, String>
    where
        F: Fn(Arc<Conn>) -> Fut,
        Fut: std::future::Future<Output = Result<russh::Channel<client::Msg>, russh::Error>>,
    {
        *self.used.lock().unwrap() = Instant::now();
        let mut retried = false;
        loop {
            let conn = self.conn.lock().unwrap().clone();
            let res = rt().block_on(async { tokio::time::timeout(CONNECT_TIMEOUT, open(conn.clone())).await });
            let (err, gone) = match res {
                Ok(Ok(c)) => return Ok(c),
                Ok(Err(e)) => (crate::ssh_text::explain(&e.to_string()), conn.link.is_closed()),
                Err(_) => (crate::ssh_text::explain("timed out"), true),
            };
            let Some(dial) = self.redial.as_ref().filter(|_| gone && !retried) else { return Err(err) };
            retried = true;
            let _one_at_a_time = self.redial_lock.lock().unwrap();
            if Arc::ptr_eq(&conn, &self.conn.lock().unwrap()) {
                match dial() {
                    Ok(c) => *self.conn.lock().unwrap() = Arc::new(c),
                    Err(e) => {
                        self.dead.store(true, Ordering::Relaxed);
                        return Err(e.to_string());
                    }
                }
            }
        }
    }

    /// Команда на машине. Вывод обрезается до `cap` байт на поток, по `timeout` канал закрывается.
    /// Как `run_limited` в трее: сбой возвращается кодом -1 и текстом в `err`.
    pub fn exec(&self, command: &str, stdin: Option<&[u8]>, timeout: Duration, cap: usize) -> Output {
        let fail = |err: String| Output { code: -1, out: String::new(), err };
        let mut ch = match self.channel() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        rt().block_on(async {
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
        let ch = self.channel()?;
        rt().block_on(async {
            let timed = |e: russh::Error| crate::ssh_text::explain(&e.to_string());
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
        let ch = self.channel()?;
        rt().block_on(async {
            ch.exec(true, command).await.map_err(|e| crate::ssh_text::explain(&e.to_string()))?;
            Ok(ch)
        })
    }

    pub fn close(self) {}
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
