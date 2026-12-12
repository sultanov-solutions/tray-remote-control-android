package solutions.sultanov.trc

/** Ключ отпечатка в хранилище и в `poll()`: "host:port". */
fun hostKey(host: String, port: Int) = "$host:$port"

/** Вопрос о ключе хоста. `expected == null`: хост не известен; иначе ключ изменился. `fingerprint` - увиденный сейчас. */
data class TrustPrompt(val key: String, val host: String, val fingerprint: String, val expected: String?)

/** Очередь вопросов: один вопрос на хост (несколько машин могут упереться в один и тот же). */
fun List<TrustPrompt>.plusPrompt(p: TrustPrompt): List<TrustPrompt> = if (any { it.key == p.key }) this else this + p
