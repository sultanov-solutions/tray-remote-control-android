package solutions.sultanov.trc

/**
 * Вопрос о ключе хоста. `key` - ключ доверия, посчитанный ядром ("host:port" или "прыжок:порт>host:port"),
 * хранится и ищется ровно как есть. `jump` - это машина входа, а не цель; `label` - название машины.
 * `expected == null`: хост не известен; иначе ключ изменился. `fingerprint` - увиденный сейчас.
 */
data class TrustPrompt(val key: String, val label: String, val jump: Boolean, val fingerprint: String, val expected: String?)

/** Очередь вопросов: один вопрос на ключ доверия (несколько машин могут упереться в один и тот же). */
fun List<TrustPrompt>.plusPrompt(p: TrustPrompt): List<TrustPrompt> = if (any { it.key == p.key }) this else this + p

/** Ключ доверия для показа: (цель, прыжок или null). */
fun routeOf(key: String): Pair<String, String?> = key.substringAfter('>').let { target -> target to key.substringBefore('>', "").takeIf { it.isNotEmpty() } }

/**
 * Что записать в доверенные для ключа `key` при импорте по QR. `existing` - уже доверенное значение (отпечатки через пробел),
 * `incoming` - отпечатки из QR. Результат: новое значение, либо `null` = конфликт (в QR есть отпечаток, которого нет у уже
 * доверенного хоста): старое остаётся, менять его можно только через «забыть хост» в настройках.
 */
fun mergeTrust(existing: String?, incoming: List<String>): String? {
    if (existing.isNullOrEmpty()) return incoming.joinToString(" ")
    return existing.takeIf { have -> incoming.all { it in have.split(' ') } }
}
