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
import uniffi.trc_core.MachineInfo
import uniffi.trc_core.PollResult
import uniffi.trc_core.SshException
import uniffi.trc_core.parseSettings
import uniffi.trc_core.poll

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
    val hasKey: Boolean = false,
    val fingerprints: Map<String, String> = emptyMap(),
    val rows: Map<String, Row> = emptyMap(),
    val prompts: List<TrustPrompt> = emptyList(),
)

class MainViewModel(private val app: Application) : AndroidViewModel(app) {
    private val repo = Repo(app)
    private val _s = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _s
    private val jobs = HashMap<String, Job>()

    init {
        _s.update { it.copy(hasKey = repo.hasKey(), fingerprints = repo.fingerprints()) }
        applySettings(repo.settingsText())
        refreshAll()
    }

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
        val (pem, pass) = try { repo.loadKey() } catch (e: Exception) { null } ?: return Row.Error(app.getString(R.string.err_no_key))
        return try {
            Row.Online(poll(st.settings ?: "", id, pem, pass, st.fingerprints))
        } catch (e: SshException.HostKeyUnknown) {
            val p = TrustPrompt(hostKey(e.host, e.port.toInt()), e.host, e.fingerprint, null)
            enqueue(p)
            Row.Untrusted(p.key, false)
        } catch (e: SshException.HostKeyChanged) {
            val p = TrustPrompt(hostKey(e.host, e.port.toInt()), e.host, e.got, e.expected)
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

    fun importKey(uri: Uri, passphrase: String?) = viewModelScope.launch {
        val pem = withContext(Dispatchers.IO) { readText(uri) }
        if (pem.isNullOrBlank()) return@launch toast(R.string.msg_key_bad)
        withContext(Dispatchers.IO) { repo.saveKey(pem, passphrase) }
        _s.update { it.copy(hasKey = true) }
        refreshAll()
        toast(R.string.msg_key_ok)
    }

    /** Читает не больше 1 МБ: файл настроек и ключ намного меньше. */
    private fun readText(uri: Uri): String? = try {
        app.contentResolver.openInputStream(uri)?.use { it.readNBytes(MAX_BYTES + 1) }?.takeIf { it.size <= MAX_BYTES }?.let { String(it) }
    } catch (e: Exception) {
        null
    }

    private fun toast(res: Int) = Toast.makeText(app, res, Toast.LENGTH_SHORT).show()

    private companion object {
        const val MAX_BYTES = 1 shl 20
    }
}
