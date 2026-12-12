package solutions.sultanov.trc

import org.junit.Assert.assertEquals
import org.junit.Test

class TrustTest {
    private fun p(key: String, fp: String = "SHA256:a") = TrustPrompt(key, "m", false, fp, null)

    @Test fun routeOfDirectAndJumped() {
        assertEquals("example.com:2222" to null, routeOf("example.com:2222"))
        assertEquals("10.0.0.5:22" to "gate:22", routeOf("gate:22>10.0.0.5:22"))
    }

    @Test fun queueKeepsOnePromptPerKey() {
        val q = emptyList<TrustPrompt>().plusPrompt(p("a:22")).plusPrompt(p("b:22")).plusPrompt(p("a:22", "SHA256:other")).plusPrompt(p("g:22>a:22"))
        assertEquals(listOf("a:22", "b:22", "g:22>a:22"), q.map { it.key })
        assertEquals("SHA256:a", q[0].fingerprint)
    }
}
