//! Кластеры Kubernetes на телефоне (только телефон): kubeconfig, клиент REST API сервера Kubernetes,
//! поды, журнал пода, удаление пода. kubectl на телефоне нет, поэтому запросы делаем сами:
//! TLS на rustls (корни из kubeconfig), HTTP/1.1 с `Connection: close` (один запрос - одно соединение),
//! поверх TCP напрямую или поверх канала direct-tcpip на машине `via` (общее SSH-соединение пула).
//! Разбор подов, состояние и фильтры - общий код трея (`kube.rs`).
//!
//! Содержимое kubeconfig - секрет: ядро получает его текстом на один вызов, нигде не хранит и не пишет в журнал.

use crate::config::{Cluster, Config};
use crate::kube;
use crate::transport::{rt, Session, SshError};
use crate::{keys, machine, open, phone_lang, KeySigner, PhoneKey};
use base64::Engine;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Больше kubeconfig не бывает; ограничивает и разбор YAML.
const MAX_KUBECONFIG: usize = 1 << 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Самый большой ответ: список подов (как у трея) и журнал.
const MAX_BODY: usize = 16 << 20;
const MAX_LOG_LINES: u32 = 5000;

fn t(key: &str) -> &'static str {
    phone_lang::t(key)
}

// ---------------------------------------------------------------- kubeconfig

/// Всё, что нужно для запроса к серверу API. Нет `Debug`: внутри секреты.
pub struct Creds {
    host: String,
    port: u16,
    /// Путь перед `/api/...` у серверов за общим входом (Rancher и подобные); без хвостового `/`.
    prefix: String,
    /// Имя, по которому проверяется сертификат сервера (`tls-server-name` или хост из адреса).
    tls_name: String,
    /// Корни доверия (PEM) из kubeconfig; без них - корни webpki.
    ca: Option<Vec<u8>>,
    /// `insecure-skip-tls-verify: true` написано в kubeconfig явно; приложение показывает предупреждение.
    pub insecure: bool,
    token: Option<String>,
    basic: Option<(String, String)>,
    client: Option<(Vec<u8>, Vec<u8>)>,
}

/// Глубже в настоящем kubeconfig не бывает.
const MAX_YAML_DEPTH: usize = 64;

/// Значения YAML как строки: пароль `12345` или флаг `true` для разбора не отличаются от текста.
/// Глубже `MAX_YAML_DEPTH` - `null` (`check_yaml` такое отсекает раньше).
fn yaml_json(y: &yaml_rust2::Yaml, depth: usize) -> Value {
    use yaml_rust2::Yaml;
    if depth > MAX_YAML_DEPTH {
        return Value::Null;
    }
    let sub = |v| yaml_json(v, depth + 1);
    match y {
        Yaml::String(s) | Yaml::Real(s) => Value::String(s.clone()),
        Yaml::Integer(i) => Value::String(i.to_string()),
        Yaml::Boolean(b) => Value::String(b.to_string()),
        Yaml::Array(a) => Value::Array(a.iter().map(sub).collect()),
        Yaml::Hash(h) => Value::Object(h.iter().filter_map(|(k, v)| Some((k.as_str()?.to_string(), sub(v)))).collect()),
        _ => Value::Null,
    }
}

/// До загрузки в дерево: псевдонимы (`*a`, «бомба» из вложенных ссылок) и вложенность глубже `MAX_YAML_DEPTH` отвергаются.
/// Настоящему kubeconfig ни то, ни другое не нужно.
fn check_yaml(text: &str) -> Result<(), ()> {
    use yaml_rust2::parser::{Event, Parser};
    let (mut parser, mut depth) = (Parser::new_from_str(text), 0usize);
    loop {
        match parser.next_token().map_err(|_| ())?.0 {
            Event::Alias(_) => return Err(()),
            Event::SequenceStart(..) | Event::MappingStart(..) => {
                depth += 1;
                if depth > MAX_YAML_DEPTH {
                    return Err(());
                }
            }
            Event::SequenceEnd | Event::MappingEnd => depth = depth.saturating_sub(1),
            Event::StreamEnd => return Ok(()),
            _ => {}
        }
    }
}

fn load(text: &str) -> Result<Value, String> {
    if text.len() > MAX_KUBECONFIG || check_yaml(text).is_err() {
        return Err(t("phone.kube_config_bad").into());
    }
    let docs = yaml_rust2::YamlLoader::load_from_str(text).map_err(|_| t("phone.kube_config_bad").to_string())?;
    match docs.first().map(|d| yaml_json(d, 0)) {
        Some(v @ Value::Object(_)) => Ok(v),
        _ => Err(t("phone.kube_config_bad").into()),
    }
}

fn named<'a>(v: &'a Value, list: &str, name: &str) -> Option<&'a Value> {
    v[list].as_array()?.iter().find(|e| e["name"].as_str() == Some(name))
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

/// Контексты kubeconfig, текущий (`current-context`, пусто - не выбран) и контексты, у которых проверка сертификата отключена.
pub fn contexts(text: &str) -> Result<(Vec<String>, String, Vec<String>), String> {
    let v = load(text)?;
    let list: Vec<String> = v["contexts"].as_array().map(|l| l.iter().filter_map(|c| c["name"].as_str()).filter(|n| kube::context_ok(n)).map(String::from).collect()).unwrap_or_default();
    let insecure = list
        .iter()
        .filter(|n| named(&v, "contexts", n).and_then(|c| named(&v, "clusters", str_of(&c["context"], "cluster"))).is_some_and(|k| str_of(&k["cluster"], "insecure-skip-tls-verify") == "true"))
        .cloned()
        .collect();
    Ok((list, str_of(&v, "current-context").to_string(), insecure))
}

fn data(v: &Value, key: &str) -> Result<Option<Vec<u8>>, String> {
    let b64 = str_of(v, key);
    if b64.is_empty() {
        return Ok(None);
    }
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(clean).map(Some).map_err(|_| t("phone.kube_config_bad").to_string())
}

/// Значение попадает в заголовок HTTP: переводы строк недопустимы.
fn header_safe(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_control())
}

/// Данные для запросов по kubeconfig и контексту (`context` пусто - текущий, а если он не назван и контекст один - он).
pub fn credentials(text: &str, context: &str) -> Result<Creds, String> {
    let v = load(text)?;
    let name = if !context.is_empty() {
        context.to_string()
    } else if !str_of(&v, "current-context").is_empty() {
        str_of(&v, "current-context").to_string()
    } else {
        match v["contexts"].as_array().map(|l| l.as_slice()) {
            Some([only]) => str_of(only, "name").to_string(),
            _ => return Err(t("phone.kube_choose_context").into()),
        }
    };
    let ctx = named(&v, "contexts", &name).ok_or_else(|| crate::lang::t("kube.there_is_no_such_context").to_string())?;
    let (cluster_name, user_name) = (str_of(&ctx["context"], "cluster"), str_of(&ctx["context"], "user"));
    let cluster = &named(&v, "clusters", cluster_name).ok_or_else(|| t("phone.kube_config_incomplete").to_string())?["cluster"];
    let user = named(&v, "users", user_name).map(|u| &u["user"]).unwrap_or(&Value::Null);

    // помощники (exec, облачные плагины) на телефоне не запустить
    if user["exec"].is_object() {
        return Err(crate::ptr!("phone.kube_needs_helper", name = kube::clean_text(str_of(&user["exec"], "command"), 40)));
    }
    if user["auth-provider"].is_object() {
        return Err(crate::ptr!("phone.kube_needs_helper", name = kube::clean_text(str_of(&user["auth-provider"], "name"), 40)));
    }
    // ссылки на файлы компьютера не работают: данные должны лежать в самом файле
    let file_ref = |v: &Value, file: &str, inline: &str| !str_of(v, file).is_empty() && str_of(v, inline).is_empty();
    if file_ref(cluster, "certificate-authority", "certificate-authority-data") || file_ref(user, "tokenFile", "token") || file_ref(user, "client-certificate", "client-certificate-data") || file_ref(user, "client-key", "client-key-data") {
        return Err(t("phone.kube_needs_files").into());
    }

    // как kubectl: отключить проверку и дать корень одновременно нельзя
    let insecure = str_of(cluster, "insecure-skip-tls-verify") == "true";
    if insecure && !str_of(cluster, "certificate-authority-data").is_empty() {
        return Err(t("phone.kube_insecure_with_ca").into());
    }
    let server = str_of(cluster, "server");
    let rest = server.strip_prefix("https://").ok_or_else(|| t("phone.kube_bad_server").to_string())?;
    let (authority, path) = rest.split_once('/').map(|(a, p)| (a, format!("/{p}"))).unwrap_or((rest, String::new()));
    let (host, port) = match authority.strip_prefix('[') {
        Some(r) => {
            let (h, tail) = r.split_once(']').ok_or_else(|| t("phone.kube_bad_server").to_string())?;
            (h.to_string(), tail.strip_prefix(':').map(str::parse::<u16>).unwrap_or(Ok(443)))
        }
        None => match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse::<u16>()),
            None => (authority.to_string(), Ok(443)),
        },
    };
    let port = port.map_err(|_| t("phone.kube_bad_server").to_string())?;
    // адрес идёт в строку запроса и заголовок Host: только знаки имени и адреса
    let host_ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c));
    if !host_ok || path.chars().any(|c| c.is_control() || c == ' ' || c == '?' || c == '#') {
        return Err(t("phone.kube_bad_server").into());
    }
    let tls_name = Some(str_of(cluster, "tls-server-name")).filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| host.clone());

    let token = Some(str_of(user, "token")).filter(|x| !x.is_empty()).map(String::from);
    let basic = (!str_of(user, "username").is_empty()).then(|| (str_of(user, "username").to_string(), str_of(user, "password").to_string()));
    let client = match (data(user, "client-certificate-data")?, data(user, "client-key-data")?) {
        (Some(c), Some(k)) => Some((c, k)),
        (None, None) => None,
        _ => return Err(t("phone.kube_config_incomplete").into()),
    };
    if token.as_deref().is_some_and(|x| !header_safe(x)) || basic.as_ref().is_some_and(|(u, p)| !header_safe(u) || p.chars().any(|c| c.is_control()) || u.contains(':')) {
        return Err(t("phone.kube_config_bad").into());
    }
    if token.is_none() && basic.is_none() && client.is_none() {
        return Err(t("phone.kube_no_credentials").into());
    }
    Ok(Creds { host, port, prefix: path.trim_end_matches('/').to_string(), tls_name, ca: data(cluster, "certificate-authority-data")?, insecure, token, basic, client })
}

impl Creds {
    /// Заголовок `Host` как у kubectl: адрес сервера из `server` (не `tls-server-name`; SNI берётся из него отдельно),
    /// IPv6 в скобках, порт - если не 443.
    fn host_header(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == 443 { host } else { format!("{host}:{}", self.port) }
    }
}

// ---------------------------------------------------------------- TLS и HTTP

/// Поток до сервера API - сокет или канал SSH.
trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// Проверка сертификата отключена (`insecure-skip-tls-verify` в kubeconfig); подписи рукопожатия всё же проверяются.
#[derive(Debug)]
struct NoVerify(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: rustls::pki_types::UnixTime) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

// у ring-провайдера rustls 0.23.48+ нет постквантовых обменов ключами (они только в aws-lc, который нам не нужен)
#[allow(deprecated)]
fn tls_config(k: &Creds) -> Result<rustls::ClientConfig, String> {
    let bad = || t("phone.kube_config_bad").to_string();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
    let builder = if k.insecure {
        builder.dangerous().with_custom_certificate_verifier(Arc::new(NoVerify(provider)))
    } else {
        let mut roots = rustls::RootCertStore::empty();
        match &k.ca {
            Some(pem) => {
                // сертификатов в kubeconfig может быть несколько (цепочка корней)
                for c in CertificateDer::pem_slice_iter(pem) {
                    roots.add(c.map_err(|_| t("phone.kube_bad_ca").to_string())?).map_err(|_| t("phone.kube_bad_ca").to_string())?;
                }
                if roots.is_empty() {
                    return Err(t("phone.kube_bad_ca").into());
                }
            }
            None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
        }
        builder.with_root_certificates(roots)
    };
    Ok(match &k.client {
        Some((cert, key)) => {
            let chain = CertificateDer::pem_slice_iter(cert).collect::<Result<Vec<_>, _>>().map_err(|_| bad())?;
            builder.with_client_auth_cert(chain, PrivateKeyDer::from_pem_slice(key).map_err(|_| bad())?).map_err(|_| bad())?
        }
        None => builder.with_no_client_auth(),
    })
}

/// Разбор ответа HTTP/1.1, прочитанного до закрытия соединения: код и тело (с учётом `chunked` и `Content-Length`).
fn parse_response(raw: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let bad = || crate::lang::t("kube.unexpected_answer_from_the_cluster").to_string();
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(bad)?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.strip_prefix("HTTP/1.1 ").or_else(|| l.strip_prefix("HTTP/1.0 "))).and_then(|l| l.get(..3)).and_then(|c| c.parse::<u16>().ok()).ok_or_else(bad)?;
    let header = |name: &str| lines.clone().find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
    let body = &raw[end + 4..];
    if header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        let (mut out, mut rest) = (Vec::new(), body);
        loop {
            let nl = rest.windows(2).position(|w| w == b"\r\n").ok_or_else(bad)?;
            let size_text = String::from_utf8_lossy(&rest[..nl]);
            let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad())?;
            rest = &rest[nl + 2..];
            if size == 0 {
                return Ok((status, out));
            }
            // кусок не больше того, что ещё помещается в предел ответа
            if size > MAX_BODY - out.len().min(MAX_BODY) {
                return Err(crate::lang::t("kube.the_cluster_answer_is_too").into());
            }
            let end = size.checked_add(2).ok_or_else(bad)?;
            if rest.len() < end || &rest[size..end] != b"\r\n" {
                return Err(bad());
            }
            out.extend_from_slice(&rest[..size]);
            rest = &rest[end..];
        }
    }
    if let Some(n) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        // короче заявленного - соединение оборвалось посреди ответа
        return if body.len() >= n { Ok((status, body[..n].to_vec())) } else { Err(bad()) };
    }
    Ok((status, body.to_vec()))
}

/// Соединение с сервером API: сокет (или готовый канал SSH) и рукопожатие TLS.
async fn connect_tls(k: &Creds, stream: Option<Box<dyn Io>>) -> Result<tokio_rustls::client::TlsStream<Box<dyn Io>>, String> {
    let stream: Box<dyn Io> = match stream {
        Some(s) => s,
        None => match tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect((k.host.as_str(), k.port))).await {
            Err(_) => return Err(crate::lang::t("kube.the_api_server_is_not").into()),
            Ok(Err(e)) => {
                let text = e.to_string().to_lowercase();
                return Err(if text.contains("lookup address") || text.contains("resolve") || text.contains("name or service not known") { kube::explain("no such host") } else { kube::explain(&text) });
            }
            Ok(Ok(s)) => {
                let _ = s.set_nodelay(true);
                Box::new(s)
            }
        },
    };
    let name = ServerName::try_from(k.tls_name.clone()).map_err(|_| t("phone.kube_bad_server").to_string())?;
    tokio_rustls::TlsConnector::from(Arc::new(tls_config(k)?)).connect(name, stream).await.map_err(|e| kube::explain(&format!("tls: {e}")))
}

/// Строка заголовка `Authorization` (с переводом строки) или пусто.
fn auth_line(k: &Creds) -> String {
    if let Some(tok) = &k.token {
        format!("Authorization: Bearer {tok}\r\n")
    } else if let Some((u, p)) = &k.basic {
        format!("Authorization: Basic {}\r\n", base64::engine::general_purpose::STANDARD.encode(format!("{u}:{p}")))
    } else {
        String::new()
    }
}

async fn exchange(k: &Creds, stream: Option<Box<dyn Io>>, method: &str, path: &str, body: Option<&str>) -> Result<(u16, Vec<u8>), String> {
    let mut tls = connect_tls(k, stream).await?;
    let mut req = format!("{method} {}{path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: trc-android\r\nAccept: */*\r\nConnection: close\r\n", k.prefix, k.host_header());
    req.push_str(&auth_line(k));
    if let Some(b) = body {
        req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    req.push_str(body.unwrap_or(""));
    tls.write_all(req.as_bytes()).await.map_err(|e| kube::explain(&e.to_string()))?;
    tls.flush().await.map_err(|e| kube::explain(&e.to_string()))?;
    let (mut raw, mut buf) = (Vec::new(), vec![0u8; 16384]);
    loop {
        match tls.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_BODY + 65536 {
                    return Err(crate::lang::t("kube.the_cluster_answer_is_too").into());
                }
            }
            // сервер закрыл TLS без close_notify: длину проверит разбор (Content-Length, chunked)
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(kube::explain(&e.to_string())),
        }
    }
    parse_response(&raw)
}

/// Один запрос: код ответа и тело. `via` - сессия машины, через которую идёт вход (иначе напрямую).
fn call(k: &Creds, via: Option<&Session>, method: &str, path: &str, body: Option<&str>) -> Result<(u16, Vec<u8>), String> {
    // канал открывается блокирующим вызовом сессии, поэтому до `block_on`
    let stream: Option<Box<dyn Io>> = match via {
        Some(s) => Some(Box::new(s.open_tcp(&k.host, k.port).map_err(|e| format!("{}: {e}", crate::lang::t("kube.could_not_reach_the_cluster")))?)),
        None => None,
    };
    rt().block_on(async { tokio::time::timeout(REQUEST_TIMEOUT, exchange(k, stream, method, path, body)).await }).unwrap_or_else(|_| Err(crate::lang::t("kube.the_api_server_is_not").into()))
}

/// Тело успешного ответа или понятная причина отказа (тексты трея: 401, 403, прочее).
fn ok_body(status: u16, body: Vec<u8>) -> Result<Vec<u8>, String> {
    if (200..300).contains(&status) {
        return Ok(body);
    }
    let message = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["message"].as_str().map(String::from)).unwrap_or_default();
    Err(match status {
        401 => kube::explain("Unauthorized"),
        403 => kube::explain(&format!("Forbidden: {message}")),
        404 => t("phone.kube_not_found").into(),
        _ => kube::explain(&format!("{status} {message}")),
    })
}

// ---------------------------------------------------------------- запросы

fn names_ok(ns: &str, pod: &str, container: Option<&str>) -> Result<(), String> {
    if kube::label_ok(ns) && kube::name_ok(pod) && container.is_none_or(kube::label_ok) {
        Ok(())
    } else {
        Err(t("phone.kube_bad_name").into())
    }
}

/// Самое большее подов и пространств имён при обходе по одному (как `MAX_PODS` в `kube.rs`).
const MAX_PODS: usize = 3000;
const MAX_NAMESPACES: usize = 50;

/// Все поды кластера для телефона: фильтры настроек (пространства имён и шаблоны имён подов) не применяются,
/// выбирает сам телефон.
pub fn list_pods(c: &Cluster, k: &Creds, via: Option<&Session>) -> Result<kube::Answer, String> {
    list_pods_uids(c, k, via).map(|(a, _, _)| a)
}

/// То же, UID подов (для удаления с условием, см. `pod_uids`) и пространства имён кластера (по возможности и пустые).
/// Сначала один запрос ко всем пространствам имён; запрещён (403) - обход по одному: названные в настройках и все из
/// списка пространств имён, если его читать можно.
pub fn list_pods_uids(c: &Cluster, k: &Creds, via: Option<&Session>) -> Result<(kube::Answer, PodUids, Vec<String>), String> {
    let uids = std::cell::RefCell::new(HashMap::new());
    // ошибка: (запрет именно на это пространство имён, понятный текст)
    let ask = |ns: Option<&str>| -> Result<Vec<kube::Pod>, (bool, String)> {
        let path = match ns {
            Some(n) if kube::label_ok(n) => format!("/api/v1/namespaces/{n}/pods"),
            Some(_) => return Err((false, t("phone.kube_bad_name").into())),
            None => "/api/v1/pods".to_string(),
        };
        let (status, body) = call(k, via, "GET", &path, None).map_err(|e| (false, e))?;
        let denied = status == 403;
        let body = ok_body(status, body).map_err(|e| (denied, e))?;
        let text = String::from_utf8_lossy(&body);
        uids.borrow_mut().extend(pod_uids(&text));
        kube::parse_pods(&text).map_err(|e| (false, e))
    };
    // список пространств имён нужен выпадающему списку; недоступен - не беда
    let listed: Option<Vec<String>> = call(k, via, "GET", "/api/v1/namespaces", None).ok().and_then(|(st, body)| ok_body(st, body).ok()).and_then(|body| {
        let v: Value = serde_json::from_slice(&body).ok()?;
        Some(v["items"].as_array()?.iter().map(|n| str_of(&n["metadata"], "name")).filter(|n| kube::label_ok(n)).map(String::from).collect())
    });
    let from_settings: Vec<String> = c.only.iter().flatten().map(|(ns, _)| ns.clone()).collect();
    let mut answer = kube::Answer::default();
    match ask(None) {
        Ok(p) => answer.pods = p,
        Err((true, e)) => {
            let mut names = from_settings.clone();
            names.extend(listed.iter().flatten().cloned());
            let mut seen = std::collections::HashSet::new();
            names.retain(|n| seen.insert(n.clone()));
            names.truncate(MAX_NAMESPACES);
            if names.is_empty() {
                return Err(crate::tr!("kube.e_choose_the_namespaces_in", e = e));
            }
            for ns in &names {
                match ask(Some(ns)) {
                    Ok(p) => answer.pods.extend(p),
                    Err((true, e)) => answer.warnings.push(format!("{ns}: {e}")),
                    // нет связи с кластером: остальные пространства имён спрашивать бесполезно
                    Err((false, e)) => return Err(e),
                }
            }
            if answer.warnings.len() == names.len() {
                return Err(answer.warnings[0].clone());
            }
            answer.pods.truncate(MAX_PODS);
            answer.pods.sort_by(|a, b| a.ns.cmp(&b.ns).then_with(|| a.name.cmp(&b.name)));
        }
        Err((false, e)) => return Err(e),
    }
    // `parse_pods` обрезает ответ на том же пределе
    if answer.pods.len() >= MAX_PODS {
        answer.warnings.push(t("phone.kube_too_many_pods").into());
    }
    let mut namespaces = listed.unwrap_or(from_settings);
    namespaces.extend(answer.pods.iter().map(|p| p.ns.clone()));
    namespaces.sort();
    namespaces.dedup();
    Ok((answer, uids.into_inner(), namespaces))
}

/// Последние `lines` строк журнала контейнера. Текст очищен от управляющих знаков (как всё от кластера).
pub fn pod_log(k: &Creds, via: Option<&Session>, ns: &str, pod: &str, container: &str, lines: u32) -> Result<String, String> {
    names_ok(ns, pod, Some(container))?;
    let (status, body) = call(k, via, "GET", &format!("/api/v1/namespaces/{ns}/pods/{pod}/log?tailLines={}&container={container}", lines.clamp(1, MAX_LOG_LINES)), None)?;
    let body = ok_body(status, body)?;
    Ok(String::from_utf8_lossy(&body).lines().map(|l| kube::clean_text(l, 2000)).collect::<Vec<_>>().join("\n"))
}

/// UID объекта Kubernetes: 36 знаков, 8-4-4-4-12 шестнадцатеричных цифр.
pub fn uid_ok(uid: &str) -> bool {
    uid.len() == 36 && uid.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// Удаляет под (его пересоздаст контроллер): «перезапуск». Удаляется только под с этим `uid` (из списка подов):
/// если под уже заменён новым, сервер отвечает 409 и ничего не удаляется.
pub fn pod_delete(k: &Creds, via: Option<&Session>, ns: &str, pod: &str, uid: &str) -> Result<(), String> {
    names_ok(ns, pod, None)?;
    if !uid_ok(uid) {
        return Err(t("phone.kube_bad_name").into());
    }
    let opts = format!(r#"{{"kind":"DeleteOptions","apiVersion":"v1","preconditions":{{"uid":"{uid}"}}}}"#);
    let (status, body) = call(k, via, "DELETE", &format!("/api/v1/namespaces/{ns}/pods/{pod}"), Some(&opts))?;
    if status == 409 {
        return Err(t("phone.kube_pod_replaced").into());
    }
    ok_body(status, body).map(|_| ())
}

/// UID подов по `(пространство имён, имя)`.
pub type PodUids = HashMap<(String, String), String>;

/// UID подов из ответа сервера по `(пространство имён, имя)`: общий разбор подов (`kube.rs`) UID не знает.
fn pod_uids(text: &str) -> PodUids {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let items = v["items"].as_array().map(|l| l.as_slice()).unwrap_or(&[]);
    items.iter().filter_map(|p| Some(((str_of(&p["metadata"], "namespace").to_string(), str_of(&p["metadata"], "name").to_string()), Some(str_of(&p["metadata"], "uid")).filter(|u| uid_ok(u))?.to_string()))).collect()
}

// ---------------------------------------------------------------- UniFFI

/// Состояние пода для цвета точки: как `kube::Health` трея.
#[derive(uniffi::Enum)]
pub enum PodHealth {
    Good,
    Done,
    Wait,
    Bad,
}

#[derive(uniffi::Record)]
pub struct PodInfo {
    pub ns: String,
    pub name: String,
    pub status: String,
    pub ready: u32,
    pub total: u32,
    pub restarts: u32,
    pub age: String,
    pub node: String,
    pub containers: Vec<String>,
    pub health: PodHealth,
    /// UID пода из ответа сервера (пусто, если его нет или он не по формату): нужен для удаления.
    pub uid: String,
}

/// Итог опроса кластера. `error` пуст, если связь есть; `insecure` - проверка сертификата отключена в kubeconfig.
#[derive(uniffi::Record)]
pub struct ClusterAnswer {
    pub error: String,
    pub pods: Vec<PodInfo>,
    pub warnings: Vec<String>,
    pub insecure: bool,
    /// Пространства имён кластера (и без подов) для выпадающего списка.
    pub namespaces: Vec<String>,
    /// Пространства имён, выбранные в настройках на компьютере: телефон предлагает их, пока своего выбора нет.
    pub settings_namespaces: Vec<String>,
}

/// Контексты файла kubeconfig для выбора при импорте; `error` - файл не разобран.
#[derive(uniffi::Record)]
pub struct KubeconfigInfo {
    pub contexts: Vec<String>,
    pub current: String,
    /// Контексты, у которых проверка сертификата сервера отключена (`insecure-skip-tls-verify`).
    pub insecure: Vec<String>,
    pub error: String,
}

#[uniffi::export]
pub fn kubeconfig_contexts(text: String) -> KubeconfigInfo {
    match contexts(&text) {
        Ok((contexts, current, insecure)) => KubeconfigInfo { contexts, current, insecure, error: String::new() },
        Err(error) => KubeconfigInfo { contexts: vec![], current: String::new(), insecure: vec![], error },
    }
}

/// Кластер из настроек, данные входа и сессия машины `via`. Внешняя ошибка - ключ хоста и прочее, что разбирает приложение;
/// внутренняя - готовый текст для строки кластера.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn prepare(settings_text: &str, cluster_id: &str, kubeconfig: &str, context: Option<&str>, keys: &[PhoneKey], default_key: Option<&str>, signer: &Arc<dyn KeySigner>, fingerprints: &HashMap<String, String>) -> Result<Result<(Cluster, Creds, Option<Arc<Session>>), String>, SshError> {
    let cfg = Config::from_text(settings_text);
    let Some(cluster) = cfg.clusters.iter().find(|k| k.id == cluster_id) else { return Ok(Err(crate::ptr!("phone.kube_no_cluster", id = cluster_id))) };
    // `config` стирает via, если машины нет (или она local): вход пошёл бы напрямую, а не через машину
    if cluster.via.is_empty() {
        if let Some(raw) = keys::raw_cluster_via(settings_text, cluster_id) {
            return Ok(Err(crate::ptr!("phone.jump_not_found", jump = raw)));
        }
    }
    if kubeconfig.trim().is_empty() {
        return Ok(Err(t("phone.kube_no_kubeconfig").into()));
    }
    let ctx = if cluster.context.is_empty() { context.unwrap_or("") } else { cluster.context.as_str() };
    let creds = match credentials(kubeconfig, ctx) {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    // без проверки сертификата токен или пароль мог бы прочесть любой на пути от машины `via` до сервера
    if !cluster.via.is_empty() && creds.insecure && (creds.token.is_some() || creds.basic.is_some()) {
        return Ok(Err(t("phone.kube_insecure_via").into()));
    }
    let via = if cluster.via.is_empty() {
        None
    } else {
        let m = machine(&cfg, &cluster.via)?;
        match open(&cfg, settings_text, m, keys, default_key, signer, fingerprints)? {
            Ok(s) => Some(s),
            Err(text) => return Ok(Err(text)),
        }
    };
    Ok(Ok((cluster.clone(), creds, via)))
}

fn failed(text: String) -> SshError {
    SshError::Failed { text }
}

/// Поды кластера `cluster_id` из настроек. `context` - выбор пользователя, если в настройках контекст не назван.
/// Нет связи или отказ - `error`; неизвестный ключ хоста у машины `via` - ошибка, как у опроса машин.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn cluster_pods(settings_text: String, cluster_id: String, kubeconfig: String, context: Option<String>, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>) -> Result<ClusterAnswer, SshError> {
    let failure = |error: String, insecure: bool| ClusterAnswer { error, pods: vec![], warnings: vec![], insecure, namespaces: vec![], settings_namespaces: vec![] };
    let (cluster, creds, via) = match prepare(&settings_text, &cluster_id, &kubeconfig, context.as_deref(), &keys, default_key.as_deref(), &signer, &fingerprints)? {
        Ok(r) => r,
        Err(e) => return Ok(failure(e, false)),
    };
    let insecure = creds.insecure;
    Ok(match list_pods_uids(&cluster, &creds, via.as_deref()) {
        Err(e) => failure(e, insecure),
        Ok((a, uids, namespaces)) => {
            let now = kube::now();
            let pods = a
                .pods
                .iter()
                .map(|p| PodInfo {
                    ns: p.ns.clone(),
                    name: p.name.clone(),
                    status: p.status.clone(),
                    ready: p.ready.0,
                    total: p.ready.1,
                    restarts: p.restarts,
                    age: kube::age(p.created, now),
                    node: p.node.clone(),
                    containers: p.containers.clone(),
                    uid: uids.get(&(p.ns.clone(), p.name.clone())).cloned().unwrap_or_default(),
                    health: match p.health() {
                        kube::Health::Good => PodHealth::Good,
                        kube::Health::Done => PodHealth::Done,
                        kube::Health::Wait => PodHealth::Wait,
                        kube::Health::Bad => PodHealth::Bad,
                    },
                })
                .collect();
            ClusterAnswer { error: String::new(), pods, warnings: a.warnings, insecure, namespaces, settings_namespaces: cluster.only.iter().flatten().map(|(ns, _)| ns.clone()).collect() }
        }
    })
}

/// Последние `lines` строк журнала контейнера пода; отказ - `SshError::Failed` с готовым текстом.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn cluster_pod_log(settings_text: String, cluster_id: String, kubeconfig: String, context: Option<String>, ns: String, pod: String, container: String, lines: u32, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>) -> Result<String, SshError> {
    let (_, creds, via) = prepare(&settings_text, &cluster_id, &kubeconfig, context.as_deref(), &keys, default_key.as_deref(), &signer, &fingerprints)?.map_err(failed)?;
    pod_log(&creds, via.as_deref(), &ns, &pod, &container, lines).map_err(failed)
}

/// Удаляет под («перезапуск»: его пересоздаст контроллер); `uid` - из `PodInfo`, заменённый под не удаляется.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn cluster_pod_delete(settings_text: String, cluster_id: String, kubeconfig: String, context: Option<String>, ns: String, pod: String, uid: String, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>) -> Result<(), SshError> {
    let (_, creds, via) = prepare(&settings_text, &cluster_id, &kubeconfig, context.as_deref(), &keys, default_key.as_deref(), &signer, &fingerprints)?.map_err(failed)?;
    pod_delete(&creds, via.as_deref(), &ns, &pod, &uid).map_err(failed)
}

mod exec;
pub(crate) use exec::{pod_conn, Ev, Exec, PodConn};

#[cfg(test)]
mod tests;
