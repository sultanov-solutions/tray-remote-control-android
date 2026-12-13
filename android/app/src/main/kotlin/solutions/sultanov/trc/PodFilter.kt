package solutions.sultanov.trc

import uniffi.trc_core.PodHealth
import uniffi.trc_core.PodInfo

/** Выбор подов на экране кластера. `namespaces == null` - все пространства имён из ответа. */
data class PodFilter(val namespaces: Set<String>? = null, val query: String = "", val onlyBad: Boolean = false)

/** Как у фильтров в трее: текст без `*` - подстрока, со `*` - шаблон на всё имя; регистр не важен. `glob` - `pod_name_matches` ядра. */
fun podMatches(query: String, name: String, glob: (String, String) -> Boolean): Boolean {
    // несколько шаблонов через запятую или пробел - подходит любой из них
    val parts = query.lowercase().split(',', ' ', ';').map { it.trim() }.filter { it.isNotEmpty() }
    if (parts.isEmpty()) return true
    val n = name.lowercase()
    return parts.any { glob(if ('*' in it) it else "*$it*", n) }
}

/** Поды, подходящие выбору; «с ошибками» - как счёт трея (не хорошо и не завершён). */
fun filterPods(pods: List<PodInfo>, f: PodFilter, glob: (String, String) -> Boolean): List<PodInfo> =
    pods.filter { p ->
        (f.namespaces == null || p.ns in f.namespaces) &&
            (!f.onlyBad || (p.health != PodHealth.GOOD && p.health != PodHealth.DONE)) &&
            podMatches(f.query, p.name, glob)
    }

/** Включает или выключает пространство; выбраны все - снова `null`, чтобы новые пространства попадали в список. */
/** «Все»: выбраны все - снять все (пустой выбор), иначе выбрать все. */
fun toggleAllNamespaces(f: PodFilter): PodFilter = f.copy(namespaces = if (f.namespaces == null) emptySet() else null)

fun toggleNamespace(f: PodFilter, all: List<String>, ns: String): PodFilter {
    val now = (f.namespaces ?: all.toSet()).let { if (ns in it) it - ns else it + ns }
    return f.copy(namespaces = if (now.containsAll(all)) null else now)
}

/**
 * Фильтр кластера: сохранённый; пока его нет - пространства имён из настроек на компьютере (выбор компьютера), если они
 * есть в кластере; иначе все. Один и тот же для экрана кластера и для счёта в строке машин.
 */
fun effectiveFilter(saved: PodFilter?, fromSettings: List<String>, all: List<String>): PodFilter =
    saved ?: PodFilter(fromSettings.filter { it in all }.toSet().takeIf { it.isNotEmpty() })
