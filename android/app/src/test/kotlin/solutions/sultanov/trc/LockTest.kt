package solutions.sultanov.trc

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LockTest {
    @Test fun startLocks() = assertTrue(lockNeeded(true, null, 0))
    @Test fun disabledNeverLocks() {
        assertFalse(lockNeeded(false, null, 0))
        assertFalse(lockNeeded(false, 0, 10 * LOCK_AFTER_MS))
    }
    @Test fun shortAbsenceKeepsUnlocked() = assertFalse(lockNeeded(true, 1000, 1000 + 30_000))
    @Test fun exactlyMinuteKeepsUnlocked() = assertFalse(lockNeeded(true, 1000, 1000 + LOCK_AFTER_MS))
    @Test fun overMinuteLocks() = assertTrue(lockNeeded(true, 1000, 1001 + LOCK_AFTER_MS))
}
