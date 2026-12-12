package solutions.sultanov.trc

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.math.BigInteger

class SshKeysTest {
    // ключ от `ssh-keygen -t ecdsa -b 256`, одноразовый: только открытая часть
    private val x = BigInteger("6571f7e46475b37034ed831cdf0b0855f1f342c6cf2c2f6cc1e67ec1714c5908", 16)
    private val y = BigInteger("c4bd9bac6f08ffa53d889167652b8686a32dfc492dc97a0a284864011c9d1159", 16)
    private val line = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBGVx9+RkdbNwNO2DHN8LCFXx80LGzywvbMHmfsFxTFkIxL2brG8I/6U9iJFnZSuGhqMt/EktyXoKKEhkARydEVk="

    @Test fun lineMatchesSshKeygen() = assertEquals(line, openSshKey(ecdsaP256Blob(x, y)))

    @Test fun fingerprintMatchesSshKeygen() = assertEquals("SHA256:gwRKv0PbAhQa5KWhtlp9LCnJ2MuLemgWe0Cjge3BMYA", fingerprintOf(ecdsaP256Blob(x, y)))

    @Test fun authorizedKeysLineHasComment() = assertEquals("$line trc-phone-work", publicLine(line, "work"))

    @Test fun coordinatesArePaddedToTheCurveSize() {
        assertEquals(32, fixed32(BigInteger.ONE).size)
        assertEquals(1, fixed32(BigInteger.ONE)[31].toInt())
        // старший бит занят: toByteArray() добавляет нулевой знаковый байт, его быть не должно
        val hi = BigInteger("ff" + "00".repeat(31), 16)
        assertEquals(33, hi.toByteArray().size)
        assertEquals(32, fixed32(hi).size)
        assertEquals(-1, fixed32(hi)[0].toInt())
        assertEquals(65 + 4 + 19 + 4 + 8 + 4, ecdsaP256Blob(BigInteger.ONE, BigInteger.TWO).size)
    }

    @Test(expected = IllegalArgumentException::class) fun tooLongCoordinateIsRefused() {
        fixed32(BigInteger.ONE.shiftLeft(256))
    }

    @Test fun nameRules() {
        for (ok in listOf("a", "work", "My-key_1.2", "0day", "x".repeat(40))) assertTrue(ok, validKeyName(ok))
        for (bad in listOf("", " ", "a b", "-a", ".a", "_a", "ключ", "a/b", "a:b", "a\n", "x".repeat(41))) assertFalse(bad, validKeyName(bad))
    }

    @Test fun namesAreUniqueIgnoringCase() {
        assertEquals(NameCheck.Taken, checkKeyName("WORK", listOf("home", "work")))
        assertEquals(NameCheck.Ok, checkKeyName("new", listOf("home", "work")))
        assertEquals(NameCheck.Invalid, checkKeyName("bad name", listOf("home")))
    }

    @Test fun renameMayKeepOrChangeCaseOfOwnName() {
        assertEquals(NameCheck.Ok, checkKeyName("Work", listOf("home", "work"), self = "work"))
        assertEquals(NameCheck.Taken, checkKeyName("home", listOf("home", "work"), self = "work"))
    }

    @Test fun limitIsTenKeys() {
        val nine = (1..9).map { "k$it" }
        assertEquals(NameCheck.Ok, checkKeyName("k10", nine))
        val ten = nine + "k10"
        assertEquals(NameCheck.Limit, checkKeyName("k11", ten))
        // переименование при полном наборе допустимо
        assertEquals(NameCheck.Ok, checkKeyName("renamed", ten, self = "k10"))
        // занятость имени важнее лимита
        assertEquals(NameCheck.Taken, checkKeyName("K1", ten))
    }
}
