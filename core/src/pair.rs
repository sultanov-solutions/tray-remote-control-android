//! Перенос настроек на телефон по QR-коду: шифрование и разбор. Формат - docs/settings-qr.md
//! приложения для Android. ЭТОТ ФАЙЛ ОБЩИЙ с ядром Android (копируется синхронизацией): только std
//! и его крейты, никаких `crate::ssh`, `platform`, `lang`, процессов.
//!
//! Тестовый вектор (телефон проверяет тот же):
//!   код      K7Q2-9MXP
//!   salt     16 байт 0x11
//!   nonce    12 байт 0x22
//!   открытый текст  {"v":1,"settings":"{}","hosts":{},"from":"test","created":0}
//!   текст QR TRC1:AREREREREREREREREREREREiIiIiIiIiIiIiIiL0foQDVXSx5kma3o9Oi_n1r5nmt9gMy6dSTwjtbDSCKAB93rbn9t14YcXktzKUnj4r8EFRJOnAqF4Go4x4vXQ31jgG_YPFWKHKjVXxJZTGFTo
//!
//! Схема: raw DEFLATE -> Argon2id(код, salt, 64 МиБ, t=3, p=1, 32 байта) -> AES-256-GCM
//! (AAD "TRC1" || первые 29 байт блока: версия, salt, nonce) -> 0x01 || salt || nonce || шифртекст+тег -> "TRC1:" + base64url без «=».

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use zeroize::Zeroize;

const PREFIX: &str = "TRC1:";
const AAD: &[u8] = b"TRC1";
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Самый длинный текст QR, который вообще разбирается (файл `.trcpair` мог подсунуть кто угодно).
const MAX_TEXT: usize = 4 << 20;
/// Потолок распакованного текста: бомба из нулей не должна съесть память.
const MAX_PLAIN: usize = 1 << 20;
const BAD: &str = "wrong code or damaged QR";

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(b)
}

/// Новый одноразовый код `XXXX-XXXX` из случайных байтов системы (по 5 бит на знак - без перекоса).
pub fn new_code() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("random");
    let s: String = b.iter().map(|x| ALPHABET[(x & 31) as usize] as char).collect();
    format!("{}-{}", &s[..4], &s[4..])
}

/// Код как набрал человек -> 8 знаков алфавита; `None`, если это не код.
pub fn normalize_code(input: &str) -> Option<String> {
    let s: String = input
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    (s.len() == 8 && s.bytes().all(|b| ALPHABET.contains(&b))).then_some(s)
}

fn derive(code: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let params = Params::new(65536, 3, 1, Some(32)).map_err(|e| e.to_string())?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(code.as_bytes(), salt, &mut key).map_err(|e| e.to_string())?;
    Ok(key)
}

/// Шифрует `plain` кодом: текст для QR (или файла `.trcpair`).
pub fn seal(plain: &[u8], code: &str) -> Result<String, String> {
    seal_with(plain, code, random::<16>()?, random::<12>()?)
}

/// То же с заданными salt и nonce (для проверки по вектору; в работе их нельзя повторять).
pub(crate) fn seal_with(plain: &[u8], code: &str, salt: [u8; 16], nonce: [u8; 12]) -> Result<String, String> {
    let code = normalize_code(code).ok_or("the code must be 8 characters")?;
    let packed = miniz_oxide::deflate::compress_to_vec(plain, 9);
    let mut key = derive(&code, &salt)?;
    // версия, salt и nonce тоже под защитой: они идут в AAD после "TRC1"
    let mut blob = vec![1u8];
    blob.extend_from_slice(&salt);
    blob.extend_from_slice(&nonce);
    let aad = [AAD, &blob].concat();
    let sealed = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?.encrypt((&nonce).into(), Payload { msg: &packed, aad: &aad }).map_err(|_| "encryption failed".to_string());
    key.zeroize();
    blob.extend_from_slice(&sealed?);
    Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(blob)))
}

/// Расшифровывает текст QR кодом. Неверный код и порча дают одну и ту же ошибку.
pub fn open(text: &str, code: &str) -> Result<Vec<u8>, String> {
    if text.len() > MAX_TEXT {
        return Err("the QR code is damaged".into());
    }
    let body = text.trim().strip_prefix(PREFIX).ok_or("this is not a settings QR code")?;
    let blob = URL_SAFE_NO_PAD.decode(body).map_err(|_| "the QR code is damaged".to_string())?;
    // версия + salt + nonce + тег GCM
    if blob.len() < 1 + 16 + 12 + 16 {
        return Err("the QR code is damaged".into());
    }
    if blob[0] != 1 {
        return Err("unsupported format version".into());
    }
    let aad = [AAD, &blob[..29]].concat();
    let (salt, rest) = blob[1..].split_at(16);
    let (nonce, sealed) = rest.split_at(12);
    let nonce: [u8; 12] = nonce.try_into().map_err(|_| "the QR code is damaged".to_string())?;
    let code = normalize_code(code).ok_or(BAD)?;
    let mut key = derive(&code, salt)?;
    let packed = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?.decrypt((&nonce).into(), Payload { msg: sealed, aad: &aad });
    key.zeroize();
    let packed = packed.map_err(|_| BAD.to_string())?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, MAX_PLAIN).map_err(|_| BAD.to_string())
}
