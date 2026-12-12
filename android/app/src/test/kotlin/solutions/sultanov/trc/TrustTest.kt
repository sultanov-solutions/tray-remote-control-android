package solutions.sultanov.trc

import org.junit.Assert.assertEquals
import org.junit.Test

class TrustTest {
    private fun p(host: String, fp: String = "SHA256:a") = TrustPrompt(hostKey(host, 22), host, fp, null)

    @Test fun keyIsHostAndPort() = assertEquals("example.com:2222", hostKey("example.com", 2222))

    @Test fun queueKeepsOnePromptPerHost() {
        val q = emptyList<TrustPrompt>().plusPrompt(p("a")).plusPrompt(p("b")).plusPrompt(p("a", "SHA256:other"))
        assertEquals(listOf("a:22", "b:22"), q.map { it.key })
        assertEquals("SHA256:a", q[0].fingerprint)
    }
}
