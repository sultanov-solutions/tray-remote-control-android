package solutions.sultanov.trc

import android.app.KeyguardManager
import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Ключ телефона. `line` - открытый ключ OpenSSH без комментария, `blob` - он же в бинарном виде (base64; только у аппаратных), `bound` - подпись требует отпечатка / блокировки экрана. */
data class KeyInfo(val id: String, val name: String, val hardware: Boolean, val algorithm: String, val line: String, val fingerprint: String, val blob: String, val bound: Boolean = false)

/** Файлы, настройки и Keystore приложения. Всё лежит в закрытом хранилище приложения. */
class Repo(ctx: Context) {
    private val dir = ctx.filesDir
    private val prefs = ctx.getSharedPreferences("trusted_hosts", Context.MODE_PRIVATE)
    private val settingsFile = File(dir, "settings.json")
    private val keyguard = ctx.getSystemService(KeyguardManager::class.java)
    private val keyFile = File(dir, "key.enc") // единственный ключ первых версий, см. migrateOldKey

    fun settingsText(): String? = if (settingsFile.exists()) settingsFile.readText() else null

    /** В файле настроек секретов нет, хранится обычным текстом. */
    fun saveSettings(text: String) {
        val tmp = File(dir, "settings.json.tmp")
        tmp.writeText(text)
        check(tmp.renameTo(settingsFile)) { "rename failed" }
    }

    private val metaPrefs = ctx.getSharedPreferences("trc_settings_meta", Context.MODE_PRIVATE)

    /** Id машин, удалённых на телефоне: импорт не возвращает их сам, а спрашивает. */
    fun deletedIds(): Set<String> = metaPrefs.getStringSet("deleted", emptySet())?.toSet() ?: emptySet()
    fun setDeletedIds(ids: Set<String>) = metaPrefs.edit().putStringSet("deleted", ids).apply()

    /** Есть ли на телефоне защищённая блокировка экрана (PIN, графический ключ, пароль, отпечаток). */
    fun deviceSecure(): Boolean = keyguard.isDeviceSecure

    /** Блокировка приложения включена пользователем (по умолчанию да). */
    fun lockEnabled(): Boolean = metaPrefs.getBoolean("lock", true)
    fun setLockEnabled(on: Boolean) = metaPrefs.edit().putBoolean("lock", on).apply()

    fun fingerprints(): Map<String, String> = prefs.all.mapNotNull { (k, v) -> (v as? String)?.let { k to it } }.toMap()
    fun trust(key: String, fingerprint: String) = prefs.edit().putString(key, fingerprint).apply()
    fun forget(key: String) = prefs.edit().remove(key).apply()

    // ---- ключи телефона ----
    // Список ключей и ключ по умолчанию лежат в закрытых настройках приложения; закрытая часть - либо в
    // Keystore (созданные ключи, не извлекается), либо в файле keys/<id>.enc под ключом-обёрткой (импортированные).
    // Ни один закрытый ключ не показывается, не экспортируется и не отдаётся другим приложениям.

    private val keyPrefs = ctx.getSharedPreferences("trc_keys", Context.MODE_PRIVATE)
    private val keysDir = File(dir, "keys")

    fun keys(): List<KeyInfo> {
        val arr = JSONArray(keyPrefs.getString("list", "[]"))
        return (0 until arr.length()).map { arr.getJSONObject(it).let { o -> KeyInfo(o.getString("id"), o.getString("name"), o.getBoolean("hw"), o.getString("alg"), o.getString("line"), o.getString("fp"), o.optString("blob"), o.optBoolean("auth")) } }
    }

    fun defaultKeyId(): String? = keyPrefs.getString("default", null)?.takeIf { id -> keys().any { it.id == id } } ?: keys().firstOrNull()?.id

    fun setDefault(id: String) = keyPrefs.edit().putString("default", id).apply()

    private fun saveKeys(list: List<KeyInfo>) {
        val arr = JSONArray()
        list.forEach { arr.put(JSONObject().put("id", it.id).put("name", it.name).put("hw", it.hardware).put("alg", it.algorithm).put("line", it.line).put("fp", it.fingerprint).put("blob", it.blob).put("auth", it.bound)) }
        keyPrefs.edit().putString("list", arr.toString()).apply()
    }

    private fun add(k: KeyInfo) {
        val first = keys().isEmpty()
        saveKeys(keys() + k)
        if (first) setDefault(k.id)
    }

    fun rename(id: String, name: String) = saveKeys(keys().map { if (it.id == id) it.copy(name = name) else it })

    fun delete(id: String) {
        val k = keys().firstOrNull { it.id == id } ?: return
        val wasDefault = defaultKeyId() == id
        if (k.hardware) ks().deleteEntry(alias(id)) else File(keysDir, "$id.enc").delete()
        val rest = keys().filter { it.id != id }
        saveKeys(rest)
        if (wasDefault) rest.firstOrNull()?.let { setDefault(it.id) } ?: keyPrefs.edit().remove("default").apply()
    }

    // ---- kubeconfig кластеров ----
    // Файл kubeconfig - секрет: шифруется ключом-обёрткой, как импортированный ключ SSH (kube/<hex id>.enc), нигде не
    // показывается и не экспортируется. Выбранный контекст - не секрет, лежит в настройках приложения.

    private val kubeDir = File(dir, "kube")
    private val kubePrefs = ctx.getSharedPreferences("trc_kube", Context.MODE_PRIVATE)
    private fun kubeFile(id: String) = File(kubeDir, id.toByteArray().joinToString("") { "%02x".format(it) } + ".enc")

    fun hasKubeconfig(id: String) = kubeFile(id).exists()
    fun saveKubeconfig(id: String, text: String) {
        kubeDir.mkdirs()
        writeSecret(kubeFile(id), text, null)
        kubePrefs.edit().remove("ctx.$id").apply()
    }

    /** Расшифровывает только в памяти, для одного вызова ядра. */
    fun loadKubeconfig(id: String): String? = kubeFile(id).takeIf { it.exists() }?.let { runCatching { readSecret(it).first }.getOrNull() }
    fun removeKubeconfig(id: String) { kubeFile(id).delete(); kubePrefs.edit().remove("ctx.$id").apply() }
    fun kubeContext(id: String): String? = kubePrefs.getString("ctx.$id", null)
    fun setKubeContext(id: String, name: String) = kubePrefs.edit().putString("ctx.$id", name).apply()

    /** Выбор подов на экране кластера, отдельно для каждого кластера; `null` - выбора ещё не было (признак - сохранённый текст поиска, он пишется при любом изменении). */
    fun podFilter(id: String) = if (!kubePrefs.contains("q.$id")) null else PodFilter(kubePrefs.getStringSet("ns.$id", null), kubePrefs.getString("q.$id", "").orEmpty(), kubePrefs.getBoolean("bad.$id", false))
    fun setPodFilter(id: String, f: PodFilter) = kubePrefs.edit().putStringSet("ns.$id", f.namespaces).putString("q.$id", f.query).putBoolean("bad.$id", f.onlyBad).apply()

    /** Создаёт ключ ECDSA P-256 в Keystore: StrongBox, если он есть, иначе TEE. Закрытая часть не покидает хранилище. */
    fun createKey(name: String): KeyInfo {
        val id = newId()
        // привязка к проверке пользователя: с API 28 и только при защищённой блокировке экрана (иначе генерация падает)
        val bind = Build.VERSION.SDK_INT >= 28 && deviceSecure()
        fun generate(strongBox: Boolean): KeyPair {
            val spec = KeyGenParameterSpec.Builder(alias(id), KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .apply { if (strongBox) setIsStrongBoxBacked(true) }
                .apply { if (bind) bindToUser() }
                .build()
            return KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").apply { initialize(spec) }.generateKeyPair()
        }
        // StrongBoxUnavailableException есть только с API 28; ловим её родителя и пробуем обычное хранилище
        val pair = (if (Build.VERSION.SDK_INT >= 28) runCatching { generate(true) }.getOrNull() else null) ?: generate(false)
        val w = (pair.public as ECPublicKey).w
        val blob = ecdsaP256Blob(w.affineX, w.affineY)
        val k = KeyInfo(id, name, true, "ECDSA P-256", openSshKey(blob), fingerprintOf(blob), Base64.getEncoder().encodeToString(blob), bind)
        add(k)
        return k
    }

    /** Окно в 10 минут после проверки; новый отпечаток ключ не убивает (но снятие блокировки экрана - убьёт, это делает система). */
    private fun KeyGenParameterSpec.Builder.bindToUser() {
        setUserAuthenticationRequired(true)
        setInvalidatedByBiometricEnrollment(false)
        if (Build.VERSION.SDK_INT >= 30) setUserAuthenticationParameters(AUTH_WINDOW_S, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
        else @Suppress("DEPRECATION") setUserAuthenticationValidityDurationSeconds(AUTH_WINDOW_S)
    }

    /** Подпись SHA-256 + ECDSA ключом из Keystore; результат в DER. Закрытый ключ остаётся внутри хранилища. */
    fun sign(id: String, data: ByteArray): ByteArray {
        val key = ks().getKey(alias(id), null) as PrivateKey
        return Signature.getInstance("SHA256withECDSA").apply { initSign(key); update(data) }.sign()
    }

    /** Сохраняет импортированный ключ (шифруется ключом-обёрткой); `pub` - его открытая часть, найденная ядром. */
    fun importKey(name: String, pem: String, passphrase: String?, algorithm: String, line: String, fingerprint: String): KeyInfo {
        val id = newId()
        writeSecret(File(keysDir, "$id.enc"), pem, passphrase)
        val k = KeyInfo(id, name, false, algorithm, line, fingerprint, "")
        add(k)
        return k
    }

    /** Расшифровывает только в памяти, для одного вызова `poll()`. */
    fun loadSecret(id: String): Pair<String, String?>? = File(keysDir, "$id.enc").takeIf { it.exists() }?.let { readSecret(it) }

    /**
     * Старый единственный ключ (key.enc) становится ключом `imported` (или `imported-2`... если имя занято) и ключом
     * по умолчанию. Сначала ключ регистрируется, потом файл переименовывается: при сбое ничего не теряется.
     * Список полон (10 ключей) - key.enc остаётся как есть.
     */
    fun migrateOldKey(derive: (pem: String, pass: String?) -> Triple<String, String, String>?) {
        if (!keyFile.exists()) return
        val have = keys()
        if (have.size >= MAX_KEYS) return
        val name = generateSequence(1) { it + 1 }.map { if (it == 1) "imported" else "imported-$it" }.first { n -> have.none { it.name.equals(n, ignoreCase = true) } }
        val id = newId()
        val info = runCatching { readSecret(keyFile) }.getOrNull()?.let { (pem, pass) -> derive(pem, pass) }
        keysDir.mkdirs()
        add(KeyInfo(id, name, false, info?.first ?: "?", info?.second ?: "", info?.third ?: "", ""))
        if (!keyFile.renameTo(File(keysDir, "$id.enc"))) {
            saveKeys(keys().filter { it.id != id })
            error("rename failed")
        }
    }

    private fun newId() = ByteArray(8).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    private fun alias(id: String) = "trc-ssh-$id"
    private fun ks() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    /** Ключ и фраза-пароль шифруются AES-256-GCM ключом из Keystore; на диске IV + шифртекст. */
    private fun writeSecret(f: File, pem: String, passphrase: String?) {
        keysDir.mkdirs()
        val c = Cipher.getInstance(AES).apply { init(Cipher.ENCRYPT_MODE, wrapKey()) }
        // PEM не содержит NUL: он отделяет фразу-пароль
        val plain = (pem + (passphrase?.let { "\u0000$it" } ?: "")).toByteArray()
        f.writeBytes(c.iv + c.doFinal(plain))
    }

    private fun readSecret(f: File): Pair<String, String?> {
        val b = f.readBytes()
        val c = Cipher.getInstance(AES).apply { init(Cipher.DECRYPT_MODE, wrapKey(), GCMParameterSpec(128, b, 0, IV_LEN)) }
        val s = String(c.doFinal(b, IV_LEN, b.size - IV_LEN))
        val i = s.indexOf('\u0000')
        return if (i < 0) s to null else s.substring(0, i) to s.substring(i + 1)
    }

    private fun wrapKey(): SecretKey {
        val ks = ks()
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
        const val AUTH_WINDOW_S = 600
        const val ALIAS = "trc-key-wrap"
        const val AES = "AES/GCM/NoPadding"
        const val IV_LEN = 12
    }
}
