package solutions.sultanov.trc

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TrustTest {
    @Test
    fun newHostIsAdded() = assertEquals("a b", mergeTrust(null, listOf("a", "b")))

    @Test
    fun sameHostIsKept() = assertEquals("a b", mergeTrust("a b", listOf("b")))

    @Test
    fun differentFingerprintIsConflict() {
        assertNull(mergeTrust("a", listOf("x")))
        assertNull(mergeTrust("a", listOf("a", "x")))
    }
}
