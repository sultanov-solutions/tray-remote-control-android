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
