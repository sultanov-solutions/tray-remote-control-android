package solutions.sultanov.trc

import android.app.Application
import android.net.Uri
import android.widget.Toast
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.trc_core.ImportedKey
import uniffi.trc_core.KeyKind
import uniffi.trc_core.KeySigner
import uniffi.trc_core.MachineInfo
import uniffi.trc_core.PairException
import uniffi.trc_core.PairHost
import uniffi.trc_core.PairPreview
import uniffi.trc_core.PhoneKey
import uniffi.trc_core.PollResult
import uniffi.trc_core.SshException
import uniffi.trc_core.pairOpen as corePairOpen
import uniffi.trc_core.parseSettings
import uniffi.trc_core.poll
import uniffi.trc_core.publicKeyOf
import java.util.Base64

/** Состояние машины в списке. */
sealed interface Row {
    data object Polling : Row
    data class Online(val r: PollResult) : Row
    data class Error(val text: String) : Row
    /** Ключ хоста не принят (или не успели спросить): `changed` - ключ изменился. */
    data class Untrusted(val key: String, val changed: Boolean) : Row
}

data class UiState(
    val settings: String? = null,
    val machines: List<MachineInfo> = emptyList(),
    val problems: List<String> = emptyList(),
    val keys: List<KeyInfo> = emptyList(),
    val defaultKey: String? = null,
    val fingerprints: Map<String, String> = emptyMap(),
    val rows: Map<String, Row> = emptyMap(),
    val prompts: List<TrustPrompt> = emptyList(),
)

/** Хост из QR для показа; `conflict` - уже доверенное другое значение (тогда отпечатки из QR не импортируются). */
data class PlannedHost(val host: PairHost, val conflict: String?)

/** Расшифрованный QR и что из него будет сделано при импорте; `add` - новые значения доверенных по ключу доверия. */
data class PairPlan(val preview: PairPreview, val hosts: List<PlannedHost>, val add: Map<String, String>)

/** Импорт по QR. До `pairImport` ничего не сохраняется. `text` - прочитанный QR (ждём код), `plan` - расшифровано. */
data class PairState(val text: String? = null, val wrong: Int = 0, val busy: Boolean = false, val error: String? = null, val plan: PairPlan? = null)

const val PAIR_PREFIX = "TRC1:"
const val PAIR_MAX_TRIES = 5

class MainViewModel(private val app: Application) : AndroidViewModel(app) {
    private val repo = Repo(app)
    private val _s = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _s
    private val jobs = HashMap<String, Job>()
    private val _p = MutableStateFlow(PairState())
    val pair: StateFlow<PairState> = _p

    /** Подписывает аппаратными ключами по просьбе ядра; закрытый ключ остаётся в Keystore. */
    private val signer = object : KeySigner {
        override fun sign(keyName: String, data: ByteArray): ByteArray {
            val k = repo.keys().firstOrNull { it.hardware && it.name == keyName } ?: throw SshException.Failed(app.getString(R.string.err_no_key))
            return try { repo.sign(k.id, data) } catch (e: Exception) { throw SshException.Failed(e.message ?: e.toString()) }
        }

        /** Расшифровывает импортированный ключ только когда ядро выбрало его для входа; экземпляр нигде не храним и не логируем. */
        override fun load(keyName: String): ImportedKey {
            val k = repo.keys().firstOrNull { !it.hardware && it.name == keyName } ?: throw SshException.Failed(app.getString(R.string.err_no_key))
            val (pem, pass) = try { repo.loadSecret(k.id) } catch (e: Exception) { null } ?: throw SshException.Failed(app.getString(R.string.err_no_key))
            return ImportedKey(pem, pass)
        }
    }

    init {
        // ключ первых версий (key.enc) переезжает в новое хранилище ключей под именем «imported»
        try { repo.migrateOldKey { pem, pass -> runCatching { publicKeyOf(pem, pass) }.getOrNull()?.let { Triple(it.algorithm, it.line, it.fingerprint) } } } catch (e: Exception) { /* останется key.enc, попробуем при следующем запуске */ }
        _s.update { it.copy(fingerprints = repo.fingerprints()) }
        reloadKeys()
        applySettings(repo.settingsText())
        refreshAll()
    }

    private fun reloadKeys() = _s.update { it.copy(keys = repo.keys(), defaultKey = repo.defaultKeyId()) }

    private fun applySettings(text: String?) {
        val sum = text?.let { parseSettings(it) }
        // `local` - этот компьютер, на телефоне его нет
        _s.update { it.copy(settings = text, machines = sum?.machines?.filter { m -> !m.local } ?: emptyList(), problems = sum?.problems ?: emptyList(), rows = emptyMap()) }
    }

    fun refreshAll() = _s.value.machines.forEach { poll(it.id) }

    fun poll(id: String) {
        jobs[id]?.cancel()
        setRow(id, Row.Polling)
        jobs[id] = viewModelScope.launch {
            val row = withContext(Dispatchers.IO) { runPoll(id) }
            setRow(id, row)
        }
    }

    private fun setRow(id: String, row: Row) = _s.update { it.copy(rows = it.rows + (id to row)) }

    private fun runPoll(id: String): Row {
        val st = _s.value
        if (st.keys.isEmpty()) return Row.Error(app.getString(R.string.err_no_key))
        val keys = st.keys.map { k -> PhoneKey(k.name, if (k.hardware) KeyKind.Hardware(Base64.getDecoder().decode(k.blob)) else KeyKind.Imported) }
        return try {
            val r = poll(st.settings ?: "", id, keys, st.keys.firstOrNull { it.id == st.defaultKey }?.name, signer, st.fingerprints)
            if (r.online) Row.Online(r) else Row.Error(r.error)
        } catch (e: SshException.HostKeyUnknown) {
            val p = TrustPrompt(e.trustKey, e.label, e.jump, e.fingerprint, null)
            enqueue(p)
            Row.Untrusted(p.key, false)
        } catch (e: SshException.HostKeyChanged) {
            val p = TrustPrompt(e.trustKey, e.label, e.jump, e.got, e.expected)
            enqueue(p)
            Row.Untrusted(p.key, true)
        } catch (e: Exception) {
            Row.Error(e.message ?: e.toString())
        }
    }

    private fun enqueue(p: TrustPrompt) = _s.update { it.copy(prompts = it.prompts.plusPrompt(p)) }

    /** Отказ: строки остаются красными, повторный опрос спросит снова. */
    fun dismissPrompt() = _s.update { it.copy(prompts = it.prompts.drop(1)) }

    /** Доверие только по явному действию владельца; сохраняется ровно тот отпечаток, что показан в диалоге. */
    fun trust(p: TrustPrompt) {
        repo.trust(p.key, p.fingerprint)
        _s.update { it.copy(prompts = it.prompts.filter { q -> q.key != p.key }, fingerprints = repo.fingerprints()) }
        // повторно опрашиваем машины, ждавшие решения по этому хосту; прочие строки не трогаем
        _s.value.rows.filterValues { it is Row.Untrusted && it.key == p.key }.keys.forEach { poll(it) }
    }

    fun forget(key: String) {
        repo.forget(key)
        _s.update { it.copy(fingerprints = repo.fingerprints()) }
    }

    fun importSettings(uri: Uri) = viewModelScope.launch {
        val text = withContext(Dispatchers.IO) { readText(uri) }
        if (text == null || parseSettings(text).machines.none { !it.local }) return@launch toast(R.string.msg_settings_bad)
        withContext(Dispatchers.IO) { repo.saveSettings(text) }
        applySettings(text)
        refreshAll()
        toast(R.string.msg_settings_ok)
    }

    fun pairReset() { _p.value = PairState() }

    /** Текст из камеры или файла: принимаем только QR настроек, дальше ждём код. */
    fun pairText(text: String?) {
        val t = text?.trim()
        if (t == null || !t.startsWith(PAIR_PREFIX)) return _p.update { it.copy(error = app.getString(R.string.pair_not_qr)) }
        _p.value = PairState(text = t)
    }

    fun pairFile(uri: Uri) = viewModelScope.launch { pairText(withContext(Dispatchers.IO) { readText(uri, PAIR_MAX_BYTES) }) }

    /** Argon2 (64 МиБ) считается не в главном потоке. Неверный код - попытка; после PAIR_MAX_TRIES нужен новый QR. */
    fun pairOpen(code: String) {
        val st = _p.value
        val text = st.text ?: return
        if (st.busy || st.wrong >= PAIR_MAX_TRIES) return
        _p.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            try {
                val pv = withContext(Dispatchers.Default) { corePairOpen(text, code) }
                _p.update { it.copy(busy = false, plan = plan(pv)) }
            } catch (e: PairException.WrongCode) {
                _p.update { it.copy(busy = false, wrong = it.wrong + 1, error = e.text) }
            } catch (e: PairException.Failed) {
                _p.value = PairState(error = e.text) // просрочен или не тот формат: код тут не поможет, нужен другой QR
            } catch (e: Exception) {
                _p.value = PairState(error = e.message ?: e.toString())
            }
        }
    }

    private fun plan(pv: PairPreview): PairPlan {
        val work = HashMap(_s.value.fingerprints)
        val hosts = pv.hosts.map { h ->
            val merged = mergeTrust(work[h.trustKey], h.fingerprints)
            if (merged == null) PlannedHost(h, work[h.trustKey]) else { work[h.trustKey] = merged; PlannedHost(h, null) }
        }
        return PairPlan(pv, hosts, work.filter { (k, v) -> _s.value.fingerprints[k] != v })
    }

    /** Подтверждённый импорт: настройки заменяются целиком, отпечатки без конфликтов добавляются, машины опрашиваются заново. */
    fun pairImport() = viewModelScope.launch {
        val plan = _p.value.plan ?: return@launch
        try {
            withContext(Dispatchers.IO) {
                repo.saveSettings(plan.preview.settings)
                plan.add.forEach { (k, v) -> repo.trust(k, v) }
            }
        } catch (e: Exception) {
            return@launch toast(e.message ?: e.toString())
        }
        _s.update { it.copy(fingerprints = repo.fingerprints()) }
        applySettings(plan.preview.settings)
        refreshAll()
        pairReset()
        toast(R.string.msg_settings_ok)
    }

    /** Ключ с таким именем можно завести/переименовать? (то же правило, что в диалоге) */
    fun check(name: String, self: KeyInfo? = null) = checkKeyName(name, _s.value.keys.map { it.name }, self?.name)

    /** Создаёт аппаратный ключ; ошибка (например, нет доступа к Keystore) - сообщением. */
    fun createKey(name: String) = viewModelScope.launch {
        if (check(name) != NameCheck.Ok) return@launch
        try {
            withContext(Dispatchers.IO) { repo.createKey(name) }
            toast(R.string.msg_key_created)
        } catch (e: Exception) {
            toast(app.getString(R.string.msg_key_create_failed, e.message ?: e.toString()))
        }
        reloadKeys()
        refreshAll()
    }

    fun importKey(uri: Uri, passphrase: String?, name: String) = viewModelScope.launch {
        if (check(name) != NameCheck.Ok) return@launch
        val pem = withContext(Dispatchers.IO) { readText(uri) }
        // ядро разбирает ключ и достаёт открытую часть: так сразу видно и неверный формат, и неверную фразу-пароль
        val pub = pem?.let { p -> withContext(Dispatchers.IO) { runCatching { publicKeyOf(p, passphrase) }.getOrNull() } }
        if (pem.isNullOrBlank() || pub == null) return@launch toast(R.string.msg_key_bad)
        withContext(Dispatchers.IO) { repo.importKey(name, pem, passphrase, pub.algorithm, pub.line, pub.fingerprint) }
        reloadKeys()
        refreshAll()
        toast(R.string.msg_key_ok)
    }

    fun renameKey(k: KeyInfo, name: String) {
        if (check(name, k) != NameCheck.Ok) return
        repo.rename(k.id, name)
        reloadKeys()
        refreshAll() // ключ выбирается по имени: машины с этим именем в identity теперь могут получить другой ключ
    }

    fun deleteKey(k: KeyInfo) {
        repo.delete(k.id)
        reloadKeys()
        refreshAll()
    }

    fun setDefaultKey(k: KeyInfo) {
        repo.setDefault(k.id)
        reloadKeys()
        refreshAll()
    }

    /** Читает не больше 1 МБ (для QR из файла - 4 МиБ): файл настроек и ключ намного меньше. */
    private fun readText(uri: Uri, max: Int = MAX_BYTES): String? = try {
        app.contentResolver.openInputStream(uri)?.use { it.readNBytes(max + 1) }?.takeIf { it.size <= max }?.let { String(it) }
    } catch (e: Exception) {
        null
    }

    private fun toast(res: Int) = toast(app.getString(res))
    private fun toast(text: String) = Toast.makeText(app, text, Toast.LENGTH_SHORT).show()

    private companion object {
        const val MAX_BYTES = 1 shl 20
        const val PAIR_MAX_BYTES = 4 shl 20
    }
}
