//! Терминал на машине: SSH-сессия с pty, которую приложение показывает на экране. Вход идёт тем же путём,
//! что опрос и действия (`open`: ключ хоста, ключи, машина входа). Что запускать, выбирает приложение из
//! трёх постоянных вариантов; свободного текста в командную строку нет: команда берётся из проверенных
//! настроек по id, контейнер - из свежего списка машины.

use crate::actions::{find_container, session};
use crate::transport::{rt, SshError};
use crate::{machine, phone_config, phone_lang, KeySigner, PhoneKey};
use russh::ChannelMsg;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Терминал машины: tmux (`trc`), иначе screen, иначе оболочка пользователя. Постоянная строка, без подстановок.
pub const LAUNCHER: &str = "sh -c 'if command -v tmux >/dev/null 2>&1; then exec tmux new -A -s trc; elif command -v screen >/dev/null 2>&1; then exec screen -xRR -S trc; else exec \"${SHELL:-sh}\" -l; fi'";
/// Оболочка ВНУТРИ контейнера, как в трее: bash, если он есть в образе, иначе sh.
const INNER: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";
/// Сколько кусков вывода ждёт приложение (кусок до ~32 КБ): дальше чтение с машины останавливается
/// и окно SSH не пополняется, поэтому память не растёт, если приложение не успевает.
const BACKLOG: usize = 64;

#[derive(uniffi::Enum)]
pub enum TermKind {
    /// Терминал машины (tmux / screen / оболочка).
    Shell,
    /// Команда из `commands` настроек машины, как `ssh -t машина команда` в трее.
    Command { id: String },
    /// Консоль контейнера: `docker exec -it имя` с оболочкой внутри, как в трее.
    Console { container: String },
}

/// Приёмник вывода терминала. Зовётся из отдельного потока ядра, не из runtime: может ждать (так приложение
/// притормаживает чтение), но не должно ждать долго.
#[uniffi::export(with_foreign)]
pub trait TerminalSink: Send + Sync {
    fn on_data(&self, data: Vec<u8>);
    /// Сеанс кончился. Пустая `reason` - программа на машине завершилась сама; иначе связь оборвалась
    /// (текст для человека), и приложение может подключиться заново. После `Terminal::disconnect` не зовётся.
    fn on_closed(&self, reason: String);
}

enum In {
    Data(Vec<u8>),
    Resize(u32, u32),
    Close,
}

enum Out {
    Data(Vec<u8>),
    Closed(String),
}

#[derive(uniffi::Object)]
pub struct Terminal {
    tx: mpsc::UnboundedSender<In>,
}

#[uniffi::export]
impl Terminal {
    /// Ввод с клавиатуры или вставка (байты UTF-8 и управляющие последовательности).
    pub fn write(&self, data: Vec<u8>) {
        let _ = self.tx.send(In::Data(data));
    }

    pub fn resize(&self, cols: u32, rows: u32) {
        if size_ok(cols, rows) {
            let _ = self.tx.send(In::Resize(cols, rows));
        }
    }

    /// Закрывает сеанс (имя не `close`: оно занято у объектов UniFFI в Kotlin); программа на машине получает обрыв (tmux / screen сохраняют состояние).
    pub fn disconnect(&self) {
        let _ = self.tx.send(In::Close);
    }
}

fn size_ok(cols: u32, rows: u32) -> bool {
    (1..=1000).contains(&cols) && (1..=1000).contains(&rows)
}

/// Открывает терминал на машине. Вход блокирующий (как `poll`): звать не из главного потока. Ключ хоста
/// и ошибки входа - как у `poll`: неизвестный или изменившийся ключ приходит ошибкой, прочее - `Failed`.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn terminal_open(settings_text: String, machine_id: String, kind: TermKind, cols: u32, rows: u32, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>, sink: Arc<dyn TerminalSink>) -> Result<Arc<Terminal>, SshError> {
    let failed = |text: String| SshError::Failed { text };
    if !size_ok(cols, rows) {
        return Err(failed(phone_lang::t("phone.bad_terminal_size").into()));
    }
    let cfg = phone_config(&settings_text);
    let m = machine(&cfg, &machine_id)?;
    // что запускать - до входа, чтобы плохой запрос не доходил до сети
    let command = match &kind {
        TermKind::Shell => LAUNCHER.to_string(),
        TermKind::Command { id } => match m.commands.iter().find(|c| c.id == *id) {
            Some(c) => c.run.clone(),
            None => return Err(failed(crate::ptr!("phone.no_command", id = id))),
        },
        TermKind::Console { container } => {
            if !m.docker {
                return Err(failed(phone_lang::t("phone.docker_off").into()));
            }
            if !crate::config::safe_container(container) {
                return Err(failed(phone_lang::t("phone.bad_container").into()));
            }
            String::new()
        }
    };
    let s = session(&settings_text, m, &cfg, &keys, &default_key, &signer, &fingerprints)?.map_err(|r| failed(r.text))?;
    let command = match &kind {
        TermKind::Console { container } => {
            let c = find_container(&s, container).map_err(|r| failed(r.text))?;
            format!("docker exec -it {} sh -c '{INNER}'", c.name)
        }
        _ => command,
    };
    let ch = s.open_pty(cols, rows, Some(&command)).map_err(failed)?;

    let (tx, mut rx) = mpsc::unbounded_channel::<In>();
    let (out_tx, mut out_rx) = mpsc::channel::<Out>(BACKLOG);
    // доставка в приложение - в своём потоке: ожидание приложения не занимает потоки runtime
    std::thread::Builder::new().name("trc-terminal".into()).spawn(move || {
        while let Some(o) = out_rx.blocking_recv() {
            match o {
                Out::Data(d) => sink.on_data(d),
                Out::Closed(r) => return sink.on_closed(r),
            }
        }
    }).map_err(|e| failed(e.to_string()))?;

    rt().spawn(async move {
        let _session = s; // живёт, пока жив сеанс; при выходе закрывается (в том числе машина входа)
        let mut ch = ch;
        let mut exited = false;
        let reason = loop {
            tokio::select! {
                msg = ch.wait() => match msg {
                    Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                        if out_tx.send(Out::Data(data.to_vec())).await.is_err() {
                            break None;
                        }
                    }
                    Some(ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. }) => exited = true,
                    Some(ChannelMsg::Close) | None => {
                        break Some(if exited { String::new() } else { phone_lang::t("phone.closed_no_exit").into() });
                    }
                    Some(_) => {}
                },
                cmd = rx.recv() => match cmd {
                    Some(In::Data(d)) => {
                        if let Err(e) = ch.data(&d[..]).await {
                            break Some(crate::ssh_text::explain(&e.to_string()));
                        }
                    }
                    Some(In::Resize(c, r)) => {
                        let _ = ch.window_change(c, r, 0, 0).await;
                    }
                    Some(In::Close) | None => break None,
                },
            }
        };
        let _ = ch.close().await;
        if let Some(r) = reason {
            let _ = out_tx.send(Out::Closed(r)).await;
        }
    });
    Ok(Arc::new(Terminal { tx }))
}
