//! Ключи телефона: выбор ключа для машины и перевод подписи из DER (так отдаёт Android Keystore)
//! в подпись SSH. Закрытые ключи сюда не попадают: аппаратный ключ только подписывает, а ядро видит
//! лишь открытую часть и результат подписи.

use serde_json::Value;

const ALG: &str = "ecdsa-sha2-nistp256";

/// Имя ключа из раздела `keys` настроек трея, на которое ссылается `identity` машины. `config.rs` хранит
/// у машины уже готовый путь, а имя теряет, поэтому смотрим в исходный текст. Путь или пусто - `None`.
pub fn tray_key_name(settings: &str, machine_id: &str) -> Option<String> {
    let v: Value = serde_json::from_str(settings).ok()?;
    let ident = v.get("machines")?.get(machine_id)?.get("identity")?.as_str()?.trim();
    v.get("keys")?.get(ident)?;
    Some(ident.to_string())
}

/// Поле `jump` машины как написано в настройках. `config.rs` молча стирает его, если машины входа нет
/// (или она `local`, или сама входит через другую), и вход шёл бы напрямую; ядро должно это заметить.
pub fn raw_jump(settings: &str, machine_id: &str) -> Option<String> {
    let v: Value = serde_json::from_str(settings).ok()?;
    let j = v.get("machines")?.get(machine_id)?.get("jump")?.as_str()?.trim();
    (!j.is_empty()).then(|| j.to_string())
}

/// Поле `via` кластера как написано в настройках (см. `raw_jump`: `config` стирает его, если машины нет).
pub fn raw_cluster_via(settings: &str, cluster_id: &str) -> Option<String> {
    let plain = crate::config::strip_comments(settings.trim_start_matches('\u{feff}'));
    let v: Value = serde_json::from_str(&plain).ok()?;
    let j = v.get("clusters")?.get(cluster_id)?.get("via")?.as_str()?.trim();
    (!j.is_empty()).then(|| j.to_string())
}

/// Ключ для машины: одноимённый ключ телефона (имена без учёта регистра), иначе ключ по умолчанию.
pub fn pick<'a, T>(keys: &'a [T], name_of: impl Fn(&T) -> &str, wanted: Option<&str>, default: Option<&str>) -> Option<&'a T> {
    let by = |n: &str| keys.iter().find(|k| name_of(k).eq_ignore_ascii_case(n));
    wanted.and_then(by).or_else(|| default.and_then(by))
}

fn put_string(out: &mut Vec<u8>, b: &[u8]) {
    out.extend((b.len() as u32).to_be_bytes());
    out.extend(b);
}

/// Длина DER: короткая форма или `0x81 nn`; больше подписи P-256 не бывает. Возвращает длину и остаток.
fn der_len(b: &[u8]) -> Option<(usize, &[u8])> {
    let (&f, r) = b.split_first()?;
    match f {
        0..=0x7f => Some((f as usize, r)),
        0x81 => r.split_first().filter(|(&n, _)| n >= 0x80).map(|(&n, r)| (n as usize, r)),
        _ => None,
    }
}

/// DER INTEGER -> mpint SSH (без лишних нулей; ведущий 0, если старший бит занят). Отрицательные,
/// нулевые и длиннее 32 байт значений быть не может.
fn mpint(v: &[u8]) -> Option<Vec<u8>> {
    if v.first()? & 0x80 != 0 {
        return None;
    }
    let v = &v[v.iter().position(|&b| b != 0)?..];
    if v.len() > 32 {
        return None;
    }
    let mut o = Vec::with_capacity(33);
    if v[0] & 0x80 != 0 {
        o.push(0);
    }
    o.extend(v);
    Some(o)
}

/// Подпись ECDSA P-256 из DER (`SEQUENCE { INTEGER r, INTEGER s }`) в блок подписи SSH:
/// `string "ecdsa-sha2-nistp256", string(mpint r || mpint s)`. Любое отклонение от формата - `None`.
pub fn der_to_ssh_signature(der: &[u8]) -> Option<Vec<u8>> {
    let (&tag, r) = der.split_first()?;
    let (n, r) = der_len(r)?;
    if tag != 0x30 || n != r.len() {
        return None;
    }
    let mut ints = Vec::new();
    let mut rest = r;
    for _ in 0..2 {
        let (&t, r) = rest.split_first()?;
        let (n, r) = der_len(r)?;
        if t != 0x02 || r.len() < n {
            return None;
        }
        let (v, r) = r.split_at(n);
        put_string(&mut ints, &mpint(v)?);
        rest = r;
    }
    if !rest.is_empty() {
        return None;
    }
    let mut blob = Vec::new();
    put_string(&mut blob, ALG.as_bytes());
    put_string(&mut blob, &ints);
    Some(blob)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(b: &[u8]) -> Vec<u8> {
        let mut o = (b.len() as u32).to_be_bytes().to_vec();
        o.extend(b);
        o
    }
    /// Ожидаемый блок подписи по готовым mpint.
    fn want(r: &[u8], sv: &[u8]) -> Vec<u8> {
        let mut inner = s(r);
        inner.extend(s(sv));
        let mut o = s(ALG.as_bytes());
        o.extend(s(&inner));
        o
    }
    fn der(r: &[u8], sv: &[u8]) -> Vec<u8> {
        let mut body = vec![2, r.len() as u8];
        body.extend(r);
        body.extend([2, sv.len() as u8]);
        body.extend(sv);
        let mut o = vec![0x30];
        if body.len() >= 0x80 {
            o.extend([0x81, body.len() as u8]);
        } else {
            o.push(body.len() as u8);
        }
        o.extend(body);
        o
    }

    #[test]
    fn plain_values() {
        assert_eq!(der_to_ssh_signature(&der(&[0x11, 0x22], &[0x33])).unwrap(), want(&[0x11, 0x22], &[0x33]));
    }

    #[test]
    fn high_bit_keeps_der_pad_and_gets_mpint_zero() {
        // в DER старший бит занят - есть ведущий 0; в mpint он остаётся ровно один
        assert_eq!(der_to_ssh_signature(&der(&[0, 0x80, 1], &[0, 0xff])).unwrap(), want(&[0, 0x80, 1], &[0, 0xff]));
    }

    #[test]
    fn redundant_leading_zeros_are_stripped() {
        assert_eq!(der_to_ssh_signature(&der(&[0, 0, 0x05], &[0, 0x7f])).unwrap(), want(&[5], &[0x7f]));
    }

    #[test]
    fn full_length_values() {
        let big = [&[0u8][..], &[0x90; 32]].concat(); // 33 байта: ведущий 0 и 32 байта с занятым старшим битом
        assert_eq!(der_to_ssh_signature(&der(&big, &big)).unwrap(), want(&big, &big));
    }

    #[test]
    fn long_length_form() {
        // настоящая подпись короче 128 байт; длинную форму проверяем нулями-заполнителями
        let padded = [&[0u8; 70][..], &[5]].concat();
        let d = der(&padded, &padded);
        assert_eq!(d[1], 0x81);
        assert_eq!(der_to_ssh_signature(&d).unwrap(), want(&[5], &[5]));
    }

    #[test]
    fn rejects_malformed() {
        let ok = der(&[1], &[2]);
        assert!(der_to_ssh_signature(&ok).is_some());
        for cut in 0..ok.len() {
            assert!(der_to_ssh_signature(&ok[..cut]).is_none(), "cut {cut}");
        }
        let mut tail = ok.clone();
        tail.push(0);
        assert!(der_to_ssh_signature(&tail).is_none());
        assert!(der_to_ssh_signature(&der(&[0x80], &[1])).is_none(), "negative r");
        assert!(der_to_ssh_signature(&der(&[0], &[1])).is_none(), "zero r");
        assert!(der_to_ssh_signature(&der(&[], &[1])).is_none(), "empty r");
        assert!(der_to_ssh_signature(&der(&[0x01; 33], &[1])).is_none(), "r longer than 32 bytes");
        let mut bad_tag = ok.clone();
        bad_tag[0] = 0x31;
        assert!(der_to_ssh_signature(&bad_tag).is_none());
        assert!(der_to_ssh_signature(&[0x30, 0x84, 0, 0, 0, 6, 2, 1, 1, 2, 1, 2]).is_none(), "unsupported length form");
        let mut lie = ok.clone();
        lie[3] = 9; // длина r больше остатка
        assert!(der_to_ssh_signature(&lie).is_none());
    }

    #[test]
    fn tray_key_name_only_for_names() {
        let t = r#"{ "keys": { "work": "/k/id" }, "machines": { "a": { "identity": "work" }, "b": { "identity": "/k/id" }, "c": {} } }"#;
        assert_eq!(tray_key_name(t, "a").as_deref(), Some("work"));
        assert_eq!(tray_key_name(t, "b"), None);
        assert_eq!(tray_key_name(t, "c"), None);
        assert_eq!(tray_key_name(t, "zz"), None);
        assert_eq!(tray_key_name("{", "a"), None);
    }

    #[test]
    fn pick_prefers_same_name_then_default() {
        let k = ["Work", "home", "def"];
        let f = |w, d| pick(&k, |s| s, w, d).copied();
        assert_eq!(f(Some("work"), Some("def")), Some("Work"));
        assert_eq!(f(Some("nope"), Some("def")), Some("def"));
        assert_eq!(f(None, Some("home")), Some("home"));
        assert_eq!(f(None, None), None);
        assert_eq!(pick::<&str>(&[], |s| s, None, Some("def")), None);
    }
}
