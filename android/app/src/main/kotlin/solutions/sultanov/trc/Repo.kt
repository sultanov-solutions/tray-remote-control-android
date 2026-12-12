package solutions.sultanov.trc

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Файлы, настройки и Keystore приложения. Всё лежит в закрытом хранилище приложения. */
class Repo(ctx: Context) {
    private val dir = ctx.filesDir
    private val prefs = ctx.getSharedPreferences("trusted_hosts", Context.MODE_PRIVATE)
    private val settingsFile = File(dir, "settings.json")
    private val keyFile = File(dir, "key.enc")

    fun settingsText(): String? = if (settingsFile.exists()) settingsFile.readText() else null

    /** В файле настроек секретов нет, хранится обычным текстом. */
    fun saveSettings(text: String) {
        val tmp = File(dir, "settings.json.tmp")
        tmp.writeText(text)
        check(tmp.renameTo(settingsFile)) { "rename failed" }
    }

    fun fingerprints(): Map<String, String> = prefs.all.mapNotNull { (k, v) -> (v as? String)?.let { k to it } }.toMap()
    fun trust(key: String, fingerprint: String) = prefs.edit().putString(key, fingerprint).apply()
    fun forget(key: String) = prefs.edit().remove(key).apply()

    fun hasKey() = keyFile.exists()

    /** Ключ и фраза-пароль шифруются AES-256-GCM ключом из Keystore; на диске IV + шифртекст. */
    fun saveKey(pem: String, passphrase: String?) {
        val c = Cipher.getInstance(AES).apply { init(Cipher.ENCRYPT_MODE, wrapKey()) }
        // PEM не содержит NUL: он отделяет фразу-пароль
        val plain = (pem + (passphrase?.let { "\u0000$it" } ?: "")).toByteArray()
        keyFile.writeBytes(c.iv + c.doFinal(plain))
    }

    /** Расшифровывает только в памяти, для одного вызова `poll()`. */
    fun loadKey(): Pair<String, String?>? {
        if (!keyFile.exists()) return null
        val b = keyFile.readBytes()
        val c = Cipher.getInstance(AES).apply { init(Cipher.DECRYPT_MODE, wrapKey(), GCMParameterSpec(128, b, 0, IV_LEN)) }
        val s = String(c.doFinal(b, IV_LEN, b.size - IV_LEN))
        val i = s.indexOf('\u0000')
        return if (i < 0) s to null else s.substring(0, i) to s.substring(i + 1)
    }

    private fun wrapKey(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        g.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return g.generateKey()
    }

    private companion object {
        const val ALIAS = "trc-key-wrap"
        const val AES = "AES/GCM/NoPadding"
        const val IV_LEN = 12
    }
}
