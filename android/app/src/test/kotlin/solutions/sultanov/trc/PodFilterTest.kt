package solutions.sultanov.trc

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.trc_core.PodHealth
import uniffi.trc_core.PodInfo

class PodFilterTest {
    // та же семантика, что у glob ядра: `*` - любая последовательность, остальное буквально
    private val glob = { p: String, n: String -> Regex(p.split("*").joinToString(".*") { Regex.escape(it) }).matches(n) }

    private fun pod(ns: String, name: String, h: PodHealth = PodHealth.GOOD) =
        PodInfo(ns, name, "Running", 1u, 1u, 0u, "1m", "n", listOf("c"), h, "")

    private val pods = listOf(
        pod("shop", "shop-api-1"), pod("shop", "shop-db-0", PodHealth.BAD),
        pod("kube-system", "dns-1", PodHealth.WAIT), pod("jobs", "migrate-1", PodHealth.DONE),
    )
    private fun names(f: PodFilter) = filterPods(pods, f, glob).map { it.name }

    @Test fun defaultShowsAll() = assertEquals(4, names(PodFilter()).size)
    @Test fun namespaceSelection() = assertEquals(listOf("shop-api-1", "shop-db-0"), names(PodFilter(setOf("shop"))))
    @Test fun plainTextIsSubstring() = assertEquals(listOf("shop-db-0"), names(PodFilter(query = "DB")))
    @Test fun starIsGlobOnWholeName() {
        assertEquals(listOf("shop-api-1", "shop-db-0"), names(PodFilter(query = "shop-*")))
        assertEquals(emptyList<String>(), names(PodFilter(query = "api*")))
    }
    @Test fun onlyFailingKeepsBadAndWait() = assertEquals(listOf("shop-db-0", "dns-1"), names(PodFilter(onlyBad = true)))
    @Test fun allTogether() = assertEquals(listOf("shop-db-0"), names(PodFilter(setOf("shop", "jobs"), "-", true)))

    @Test fun toggleOffAndBackToAll() {
        val all = listOf("a", "b")
        val off = toggleNamespace(PodFilter(), all, "a")
        assertEquals(setOf("b"), off.namespaces)
        assertNull(toggleNamespace(off, all, "a").namespaces)
    }

    @Test fun settingsNamespacesUntilOwnChoice() {
        val all = listOf("a", "b")
        assertEquals(setOf("a"), effectiveFilter(null, listOf("a", "gone"), all).namespaces)
        assertNull(effectiveFilter(null, listOf("gone"), all).namespaces)
        assertNull(effectiveFilter(PodFilter(), listOf("a"), all).namespaces) // «Все» выбрано самим пользователем
    }

    @org.junit.Test
    fun severalPatternsAndAllToggle() {
        val g = { p: String, n: String -> Regex(p.replace(".", "\\.").replace("*", ".*")).matches(n) }
        org.junit.Assert.assertTrue(podMatches("imarket-toolbox-*, octane", "imarket-octane-1", g))
        org.junit.Assert.assertTrue(podMatches("imarket-toolbox-*,", "imarket-toolbox-x", g))
        org.junit.Assert.assertFalse(podMatches("a*, b*", "c1", g))
        val f = PodFilter()
        org.junit.Assert.assertEquals(emptySet<String>(), toggleAllNamespaces(f).namespaces)
        org.junit.Assert.assertNull(toggleAllNamespaces(toggleAllNamespaces(f)).namespaces)
    }
}
