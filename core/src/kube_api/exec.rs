//! Команда в контейнере пода (`kubectl exec`) по WebSocket на том же TLS-соединении, что и остальные запросы
//! (напрямую или через канал SSH машины `via`). Подпротоколы `v5.channel.k8s.io` и `v4.channel.k8s.io`:
//! первый байт сообщения - канал (0 ввод, 1 вывод, 2 ошибки, 3 состояние в JSON, 4 размер окна), у v5 ещё
//! кадр `[255, канал]` закрывает ввод (нужно записи файла: `cat > файл` ждёт конца ввода).
//!
//! WebSocket написан здесь (около 150 строк), а не взят из `tokio-tungstenite`: тому нужны ещё sha1, httparse,
//! http, rand и прочее, а нам хватает клиентских кадров с маской и чтения кадров сервера. Ответ сервера
//! `Sec-WebSocket-Accept` не проверяется (нужен SHA-1): соединение защищено TLS и идёт к серверу API напрямую.

use super::*;
use tokio::io::{ReadHalf, WriteHalf};
use tokio::sync::{mpsc, Mutex};

type Tls = tokio_rustls::client::TlsStream<Box<dyn Io>>;

/// Самое большое сообщение сервера (и кадр): kubelet режет вывод на куски по 32 КиБ.
const MAX_MSG: usize = 256 << 10;
/// Столько ввода в одном кадре.
const CHUNK: usize = 32 << 10;
/// Заголовок ответа на запрос соединения больше этого не бывает.
const MAX_HEAD: usize = 64 << 10;
const PROTO: &str = "v5.channel.k8s.io, v4.channel.k8s.io";

/// Что пришло от команды в поде.
pub(crate) enum Ev {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    /// Код выхода команды (из канала состояния).
    Exit(i32),
    /// Сбой не по коду выхода: сервер сообщил об ошибке или соединение оборвалось (текст для человека).
    Failure(String),
}

pub(crate) struct Exec {
    w: Option<Arc<Mutex<WriteHalf<Tls>>>>,
    /// Сервер умеет закрывать ввод (v5).
    pub v5: bool,
    rx: mpsc::Receiver<Ev>,
    reader: tokio::task::JoinHandle<()>,
}

impl Drop for Exec {
    fn drop(&mut self) {
        self.reader.abort();
        // канал SSH под TLS при закрытии требует runtime, а Exec может освободиться в любом потоке
        let _in_runtime = rt().enter();
        self.w.take();
    }
}

/// Процентное кодирование значения в строке запроса: всё, кроме безопасных знаков.
fn pct(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Один кадр из начала `b`; `None` - кадр пришёл не весь.
/// Кадр: последний ли, код, содержимое, сколько байт занял.
type Frame<'a> = (bool, u8, &'a [u8], usize);

fn parse_frame(b: &[u8]) -> Result<Option<Frame<'_>>, String> {
    if b.len() < 2 {
        return Ok(None);
    }
    // сервер не маскирует кадры, а зарезервированные биты без расширений равны нулю
    if b[0] & 0x70 != 0 || b[1] & 0x80 != 0 {
        return Err(crate::lang::t("kube.unexpected_answer_from_the_cluster").into());
    }
    let (len, off) = match b[1] & 0x7f {
        126 if b.len() >= 4 => (u16::from_be_bytes([b[2], b[3]]) as u64, 4),
        127 if b.len() >= 10 => (u64::from_be_bytes(b[2..10].try_into().unwrap_or_default()), 10),
        126 | 127 => return Ok(None),
        n => (n as u64, 2),
    };
    if len > MAX_MSG as u64 {
        return Err(crate::lang::t("kube.the_cluster_answer_is_too").into());
    }
    let end = off + len as usize;
    Ok((b.len() >= end).then(|| (b[0] & 0x80 != 0, b[0] & 0x0f, &b[off..end], end)))
}

/// Состояние команды из канала 3: успех, код выхода или текст ошибки.
fn status(data: &[u8]) -> Ev {
    let v: Value = serde_json::from_slice(data).unwrap_or(Value::Null);
    if v["status"] == "Success" {
        return Ev::Exit(0);
    }
    let code = v["details"]["causes"].as_array().and_then(|l| l.iter().find(|c| c["reason"] == "ExitCode")).and_then(|c| c["message"].as_str()?.parse::<i32>().ok());
    match code {
        Some(c) => Ev::Exit(c),
        None => Ev::Failure(kube::clean_text(v["message"].as_str().unwrap_or(""), 300)),
    }
}

/// Читает кадры сервера и отдаёт события; ответ на ping идёт тем же соединением. Заканчивается закрытием
/// соединения, ошибкой (последнее событие - `Failure`) или уходом получателя.
async fn read_loop(mut r: ReadHalf<Tls>, mut buf: Vec<u8>, w: Arc<Mutex<WriteHalf<Tls>>>, tx: mpsc::Sender<Ev>) {
    let mut msg: Vec<u8> = Vec::new();
    let mut text = false;
    loop {
        loop {
            let (fin, op, payload, used) = match parse_frame(&buf) {
                Ok(Some(f)) => (f.0, f.1, f.2.to_vec(), f.3),
                Ok(None) => break,
                Err(e) => return drop(tx.send(Ev::Failure(e)).await),
            };
            buf.drain(..used);
            match op {
                8 => return,
                9 => {
                    let _ = send(&w, 10, &payload).await;
                }
                0..=2 => {
                    if op != 0 {
                        msg.clear();
                        text = op == 1;
                    }
                    msg.extend_from_slice(&payload);
                    if msg.len() > MAX_MSG {
                        return drop(tx.send(Ev::Failure(crate::lang::t("kube.the_cluster_answer_is_too").into())).await);
                    }
                    if fin && !text {
                        let ev = match msg.split_first() {
                            Some((1, d)) if !d.is_empty() => Some(Ev::Stdout(d.to_vec())),
                            Some((2, d)) if !d.is_empty() => Some(Ev::Stderr(d.to_vec())),
                            Some((3, d)) if !d.is_empty() => Some(status(d)),
                            _ => None,
                        };
                        if let Some(ev) = ev {
                            if tx.send(ev).await.is_err() {
                                return;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        match r.read_buf(&mut buf).await {
            Ok(0) => return,
            Ok(_) => {}
            // сервер закрыл TLS без close_notify
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return,
            Err(e) => return drop(tx.send(Ev::Failure(kube::explain(&e.to_string()))).await),
        }
    }
}

/// Кадр клиента: с маской (так требует протокол), один кусок.
async fn send(w: &Mutex<WriteHalf<Tls>>, op: u8, payload: &[u8]) -> Result<(), String> {
    let mut f = vec![0x80 | op];
    match payload.len() {
        n if n < 126 => f.push(0x80 | n as u8),
        n if n <= 0xffff => (f.push(0x80 | 126), f.extend_from_slice(&(n as u16).to_be_bytes())).0,
        n => (f.push(0x80 | 127), f.extend_from_slice(&(n as u64).to_be_bytes())).0,
    }
    let mut mask = [0u8; 4];
    getrandom::fill(&mut mask).map_err(|e| e.to_string())?;
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    let mut w = w.lock().await;
    w.write_all(&f).await.map_err(|e| kube::explain(&e.to_string()))?;
    w.flush().await.map_err(|e| kube::explain(&e.to_string()))
}

impl Exec {
    /// Соединение, рукопожатие WebSocket и запуск `argv` в контейнере. Под и контейнер должны существовать.
    async fn open(k: &Creds, stream: Option<Box<dyn Io>>, ns: &str, pod: &str, container: &str, argv: &[&str], tty: bool) -> Result<Exec, String> {
        let mut tls = connect_tls(k, stream).await?;
        let mut key = [0u8; 16];
        getrandom::fill(&mut key).map_err(|e| e.to_string())?;
        let command: String = argv.iter().map(|a| format!("&command={}", pct(a))).collect();
        // как kubectl: у терминала ошибки идут в общий вывод
        let query = format!("container={container}{command}&stdin=true&stdout=true&stderr={}&tty={tty}", !tty);
        let req = format!(
            "GET {}/api/v1/namespaces/{ns}/pods/{pod}/exec?{query} HTTP/1.1\r\nHost: {}\r\nUser-Agent: trc-android\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Protocol: {PROTO}\r\n{}\r\n",
            k.prefix,
            k.host_header(),
            base64::engine::general_purpose::STANDARD.encode(key),
            auth_line(k)
        );
        tls.write_all(req.as_bytes()).await.map_err(|e| kube::explain(&e.to_string()))?;
        tls.flush().await.map_err(|e| kube::explain(&e.to_string()))?;
        let bad = || crate::lang::t("kube.unexpected_answer_from_the_cluster").to_string();
        let mut raw = Vec::new();
        let end = loop {
            if let Some(p) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break p;
            }
            if raw.len() > MAX_HEAD || tls.read_buf(&mut raw).await.map_err(|e| kube::explain(&e.to_string()))? == 0 {
                return Err(bad());
            }
        };
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        let code = head.lines().next().and_then(|l| l.strip_prefix("HTTP/1.1 ")).and_then(|l| l.get(..3)).and_then(|c| c.parse::<u16>().ok()).ok_or_else(bad)?;
        if code != 101 {
            // тело отказа дочитывается недолго: соединение могут держать открытым
            let _ = tokio::time::timeout(Duration::from_secs(3), async {
                while parse_response(&raw).is_err() && raw.len() < MAX_HEAD && tls.read_buf(&mut raw).await.is_ok_and(|n| n > 0) {}
            })
            .await;
            let body = parse_response(&raw).map(|r| r.1).unwrap_or_default();
            return Err(ok_body(code, body).err().unwrap_or_else(bad));
        }
        let proto = head.lines().find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case("sec-websocket-protocol")).map(|(_, v)| v.trim().to_string())).unwrap_or_default();
        let v5 = match proto.as_str() {
            "v5.channel.k8s.io" => true,
            "v4.channel.k8s.io" => false,
            _ => return Err(t("phone.kube_exec_old").into()),
        };
        let (r, w) = tokio::io::split(tls);
        let w = Arc::new(Mutex::new(w));
        let (tx, rx) = mpsc::channel(32);
        let reader = tokio::spawn(read_loop(r, raw[end + 4..].to_vec(), w.clone(), tx));
        Ok(Exec { w: Some(w), v5, rx, reader })
    }

    fn w(&self) -> &Mutex<WriteHalf<Tls>> {
        self.w.as_deref().expect("писатель живёт до Drop")
    }

    pub async fn next(&mut self) -> Option<Ev> {
        self.rx.recv().await
    }

    pub async fn stdin(&self, data: &[u8]) -> Result<(), String> {
        for c in data.chunks(CHUNK) {
            send(self.w(), 2, &[&[0u8][..], c].concat()).await?;
        }
        Ok(())
    }

    /// Конец ввода. Только v5; у v4 ввод закрыть нельзя (звать лишь после `v5`-проверки: команда ждала бы его вечно).
    pub async fn close_stdin(&self) -> Result<(), String> {
        if self.v5 {
            send(self.w(), 2, &[255, 0]).await?;
        }
        Ok(())
    }

    pub async fn resize(&self, cols: u32, rows: u32) {
        let _ = send(self.w(), 2, &[&[4u8][..], format!(r#"{{"Width":{cols},"Height":{rows}}}"#).as_bytes()].concat()).await;
    }

    /// Вежливое закрытие; сервер завершит команду, когда оборвётся соединение.
    pub async fn close(&self) {
        let _ = send(self.w(), 8, &1000u16.to_be_bytes()).await;
    }
}

/// Контейнер пода, готовый к командам: данные входа и сверенные имена. Держит сессию машины `via`.
pub(crate) struct PodConn {
    creds: Creds,
    via: Option<Arc<Session>>,
    ns: String,
    pod: String,
    container: String,
}

impl PodConn {
    /// Запускает `argv` в контейнере (блокирующий вызов, как `call`: канал через машину открывается до `block_on`).
    pub fn open(&self, argv: &[&str], tty: bool) -> Result<Exec, String> {
        let stream: Option<Box<dyn Io>> = match &self.via {
            Some(s) => Some(Box::new(s.open_tcp(&self.creds.host, self.creds.port).map_err(|e| format!("{}: {e}", crate::lang::t("kube.could_not_reach_the_cluster")))?)),
            None => None,
        };
        rt().block_on(async { tokio::time::timeout(REQUEST_TIMEOUT, Exec::open(&self.creds, stream, &self.ns, &self.pod, &self.container, argv, tty)).await }).unwrap_or_else(|_| Err(crate::lang::t("kube.the_api_server_is_not").into()))
    }
}

/// Вход в контейнер пода: имена проверяются до сети, под и контейнер - по свежему списку подов кластера
/// (с его фильтрами, как у трея). Внешняя ошибка - ключ хоста машины `via`, внутренняя - текст для человека.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pod_conn(settings_text: &str, cluster_id: &str, kubeconfig: &str, context: Option<&str>, ns: &str, pod: &str, container: &str, keys: &[PhoneKey], default_key: Option<&str>, signer: &Arc<dyn KeySigner>, fingerprints: &HashMap<String, String>) -> Result<PodConn, SshError> {
    names_ok(ns, pod, Some(container)).map_err(failed)?;
    let (cluster, creds, via) = prepare(settings_text, cluster_id, kubeconfig, context, keys, default_key, signer, fingerprints)?.map_err(failed)?;
    let a = list_pods(&cluster, &creds, via.as_deref()).map_err(failed)?;
    if !a.pods.iter().any(|p| p.ns == ns && p.name == pod && p.containers.iter().any(|c| c == container)) {
        return Err(failed(crate::ptr!("phone.kube_pod_unknown", name = pod)));
    }
    Ok(PodConn { creds, via, ns: ns.into(), pod: pod.into(), container: container.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_status() {
        // кадр целиком, по частям и с длиной 126
        assert_eq!(parse_frame(&[0x82, 3, 1, b'a', b'b']).unwrap().map(|f| (f.0, f.1, f.2.to_vec(), f.3)), Some((true, 2, vec![1, b'a', b'b'], 5)));
        assert!(parse_frame(&[0x82, 3, 1]).unwrap().is_none());
        let mut big = vec![0x82, 126, 1, 0];
        big.extend(vec![7u8; 256]);
        assert_eq!(parse_frame(&big).unwrap().unwrap().3, 260);
        // замаскированный кадр сервера и слишком большой кадр отвергаются
        assert!(parse_frame(&[0x82, 0x83, 0, 0, 0, 0]).is_err());
        assert!(parse_frame(&[0x82, 127, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff]).is_err());
        assert_eq!(pct("a b/$'"), "a%20b%2F%24%27");
        assert!(matches!(status(br#"{"status":"Success"}"#), Ev::Exit(0)));
        assert!(matches!(status(br#"{"status":"Failure","details":{"causes":[{"reason":"ExitCode","message":"3"}]}}"#), Ev::Exit(3)));
        assert!(matches!(status(br#"{"status":"Failure","message":"boom"}"#), Ev::Failure(m) if m == "boom"));
    }
}
