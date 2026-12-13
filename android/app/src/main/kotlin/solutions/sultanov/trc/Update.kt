package solutions.sultanov.trc

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.widget.Toast
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** Выпуск GitHub: тег, текст, ресурсы (имя -> адрес). */
class Release(val tag: String, val notes: String, val assets: Map<String, String>)

/** GitHub ответил 403/429: лимит запросов. */
class RateLimited : IOException()

private const val REPO = "sultanov-solutions/tray-remote-control-android"
/** Скачивать можно только отсюда (переход GitHub на objects.githubusercontent.com разрешён). */
internal const val DOWNLOAD_PREFIX = "https://github.com/$REPO/releases/download/"
private val ABIS = listOf("arm64-v8a", "armeabi-v7a", "x86_64")

internal fun parseRelease(json: String): Release {
    val o = JSONObject(json)
    val assets = o.getJSONArray("assets")
    return Release(o.getString("tag_name"), o.optString("body", ""), (0 until assets.length()).associate {
        assets.getJSONObject(it).let { a -> a.getString("name") to a.getString("browser_download_url") }
    })
}

/** Строка `commit: <sha>` в тексте ночной сборки; её нет, пока сборка ещё идёт. */
internal fun nightlyCommit(notes: String): String? = Regex("(?m)^commit: ([0-9a-f]{40})\\s*$").find(notes)?.groupValues?.get(1)

private fun versionParts(v: String) = v.removePrefix("v").substringBefore('-').substringBefore('+').split('.').map { it.toIntOrNull() ?: 0 }

internal fun isNewerVersion(tag: String, current: String): Boolean {
    val a = versionParts(tag)
    val b = versionParts(current)
    for (i in 0 until maxOf(a.size, b.size)) {
        val d = a.getOrElse(i) { 0 }.compareTo(b.getOrElse(i) { 0 })
        if (d != 0) return d > 0
    }
    return false
}

/** Есть ли обновление: выпуск - тег новее версии; ночная - коммит в тексте отличается от встроенного. */
internal fun isUpdate(channel: String, rel: Release, version: String, commit: String): Boolean =
    if (channel == "nightly") nightlyCommit(rel.notes).let { it != null && it != commit } else isNewerVersion(rel.tag, version)

/** APK под процессор: первый из ABI устройства среди известных, иначе универсальный; null, если такого файла нет. */
internal fun pickApk(names: Collection<String>, deviceAbis: List<String>): String? =
    (deviceAbis.filter { it in ABIS } + "universal").firstNotNullOfOrNull { abi ->
        names.firstOrNull { it.endsWith(".apk") && it.removeSuffix(".apk").removeSuffix("-release").endsWith("-$abi") }
    }

/** Первое слово файла `.sha256` (формат sha256sum), если это 64 шестнадцатеричных знака. */
internal fun parseSha256(text: String): String? = text.trim().substringBefore(' ').lowercase().takeIf { Regex("[0-9a-f]{64}").matches(it) }

private fun open(url: String): HttpURLConnection = (URL(url).openConnection() as HttpURLConnection).apply {
    connectTimeout = 15_000
    readTimeout = 30_000
    setRequestProperty("User-Agent", "trc-android")
    setRequestProperty("Accept", "application/vnd.github+json")
    if (responseCode == 403 || responseCode == 429) throw RateLimited()
    if (responseCode != 200) throw IOException("HTTP $responseCode")
}

/** Последний выпуск или ночная сборка (блокирующий сетевой вызов: только из Dispatchers.IO). */
fun fetchRelease(channel: String): Release =
    parseRelease(open("https://api.github.com/repos/$REPO/releases/" + if (channel == "nightly") "tags/nightly" else "latest").inputStream.use { it.readBytes().decodeToString() })

/** Скачивает APK в [dest], сверяет SHA-256 с файлом `.sha256`; при несовпадении исключение. */
fun downloadApk(apkUrl: String, shaUrl: String, dest: File) {
    check(apkUrl.startsWith(DOWNLOAD_PREFIX) && shaUrl.startsWith(DOWNLOAD_PREFIX)) { "bad url" }
    val want = parseSha256(open(shaUrl).inputStream.use { it.readNBytes(1024).decodeToString() }) ?: throw IOException("bad sha256 file")
    val md = MessageDigest.getInstance("SHA-256")
    dest.parentFile?.mkdirs()
    open(apkUrl).inputStream.use { i -> dest.outputStream().use { o ->
        val buf = ByteArray(64 * 1024)
        while (true) { val n = i.read(buf); if (n < 0) break; md.update(buf, 0, n); o.write(buf, 0, n) }
    } }
    if (md.digest().joinToString("") { "%02x".format(it) } != want) { dest.delete(); throw IOException("sha256 mismatch") }
}

/** Отдаёт APK установщику Android; подпись он проверяет сам. */
fun installApk(ctx: Context, apk: File) {
    val pi = ctx.packageManager.packageInstaller
    val id = pi.createSession(PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL))
    pi.openSession(id).use { s ->
        apk.inputStream().use { i -> s.openWrite("trc.apk", 0, apk.length()).use { o -> i.copyTo(o); s.fsync(o) } }
        // MUTABLE нужен: установщик добавляет в Intent статус
        val pending = android.app.PendingIntent.getBroadcast(ctx, id, Intent(ctx, InstallReceiver::class.java), android.app.PendingIntent.FLAG_MUTABLE or android.app.PendingIntent.FLAG_UPDATE_CURRENT)
        s.commit(pending.intentSender)
    }
}

/** Ответ установщика: подтверждение у пользователя или ошибка. */
class InstallReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, i: Intent) {
        when (i.getIntExtra(PackageInstaller.EXTRA_STATUS, -1)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION ->
                @Suppress("DEPRECATION") i.getParcelableExtra<Intent>(Intent.EXTRA_INTENT)?.let { ctx.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            PackageInstaller.STATUS_SUCCESS -> {}
            else -> Toast.makeText(ctx, ctx.getString(R.string.update_install_failed, i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: ""), Toast.LENGTH_LONG).show()
        }
    }
}
