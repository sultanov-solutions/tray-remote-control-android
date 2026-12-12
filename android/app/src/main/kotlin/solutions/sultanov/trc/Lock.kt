package solutions.sultanov.trc

/** Через сколько в фоне приложение блокируется снова. */
const val LOCK_AFTER_MS = 60_000L

/**
 * Нужна ли блокировка. `leftAt` - когда приложение ушло в фон (`null` - это запуск); `now` - в тех же часах.
 * Ровно минута ещё не блокирует.
 */
fun lockNeeded(enabled: Boolean, leftAt: Long?, now: Long) = enabled && (leftAt == null || now - leftAt > LOCK_AFTER_MS)
