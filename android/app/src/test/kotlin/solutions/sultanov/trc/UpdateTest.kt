package solutions.sultanov.trc

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateTest {
    private val sha = "a".repeat(40)
    private val json = """{"tag_name":"v0.3.0","body":"notes\ncommit: $sha\n","assets":[
        {"name":"trc-android-v0.3.0-arm64-v8a-release.apk","browser_download_url":"https://github.com/x/a1"},
        {"name":"trc-android-v0.3.0-universal-release.apk","browser_download_url":"https://github.com/x/a2"}]}"""

    @Test fun parsesRelease() {
        val r = parseRelease(json)
        assertEquals("v0.3.0", r.tag)
        assertEquals("https://github.com/x/a2", r.assets["trc-android-v0.3.0-universal-release.apk"])
        assertEquals(sha, nightlyCommit(r.notes))
    }

    @Test fun pickApkByAbi() {
        val names = parseRelease(json).assets.keys
        assertEquals("trc-android-v0.3.0-arm64-v8a-release.apk", pickApk(names, listOf("arm64-v8a", "armeabi-v7a")))
        assertEquals("trc-android-v0.3.0-universal-release.apk", pickApk(names, listOf("armeabi-v7a")))
        assertEquals("trc-android-v0.3.0-universal-release.apk", pickApk(names, listOf("mips")))
        assertEquals("trc-android-beta-x86_64.apk", pickApk(listOf("trc-android-beta-universal.apk", "trc-android-beta-x86_64.apk", "trc-android-beta-x86_64.apk.sha256"), listOf("x86_64")))
        assertNull(pickApk(listOf("notes.txt"), listOf("arm64-v8a")))
    }

    @Test fun nightlyRule() {
        val r = { notes: String -> Release("nightly", notes, emptyMap()) }
        assertFalse(isUpdate("nightly", r("Building..."), "0.2.0", sha)) // без строки commit сборка ещё идёт
        assertFalse(isUpdate("nightly", r("commit: $sha"), "0.2.0", sha))
        assertTrue(isUpdate("nightly", r("commit: ${"b".repeat(40)}"), "0.2.0", sha))
    }

    @Test fun releaseRule() {
        val r = { tag: String -> Release(tag, "", emptyMap()) }
        assertTrue(isUpdate("release", r("v0.10.0"), "0.9.5", ""))
        assertFalse(isUpdate("release", r("v0.2.0"), "0.2.0", ""))
        assertFalse(isUpdate("release", r("v0.1.9"), "0.2.0", ""))
    }

    @Test fun parsesSha256File() {
        val h = "0123456789abcdef".repeat(4)
        assertEquals(h, parseSha256("${h.uppercase()}  trc.apk\n"))
        assertNull(parseSha256("not a hash"))
    }
}
