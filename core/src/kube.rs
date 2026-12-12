//! Проверки имён Kubernetes из настроек (кластеры только разбираются, kubectl ядро не запускает).

/// Имя по DNS-1123 (label): строчные латинские буквы, цифры и дефис, до 63 знаков. Так называются
/// пространства имён и контейнеры.
pub fn label_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !s.starts_with('-') && !s.ends_with('-')
}

/// Имя по DNS-1123 (subdomain): ещё и точки, до 253 знаков. Так называются поды.
pub fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.split('.').all(label_ok)
}

/// Фильтр имён подов: те же знаки и звёздочка - «что угодно».
pub fn pattern_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.*".contains(&b))
}

/// Имя контекста из kubeconfig: оно идёт в командную строку, поэтому без кавычек, пробелов и процентов.
pub fn context_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-:@/+=".contains(c))
}

/// Подходит ли имя под фильтр со звёздочками (весь текст целиком).
pub fn glob(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.as_bytes(), name.as_bytes());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && p[pi] != b'*' && p[pi] == n[ni] {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&b| b == b'*')
}
