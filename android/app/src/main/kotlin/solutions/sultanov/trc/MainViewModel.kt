package solutions.sultanov.trc

import android.app.Application
import android.content.Intent
import android.os.Build
import android.provider.Settings
import java.io.File
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.security.keystore.UserNotAuthenticatedException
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
import uniffi.trc_core.ActionResult
import uniffi.trc_core.ClusterAnswer
import uniffi.trc_core.ClusterEdit
import uniffi.trc_core.ClusterInfo
import uniffi.trc_core.ContainerOp
import uniffi.trc_core.EditException
import uniffi.trc_core.ImportedKey
import uniffi.trc_core.KeyKind
import uniffi.trc_core.KeySigner
import uniffi.trc_core.MachineActions
import uniffi.trc_core.MachineEdit
import uniffi.trc_core.MachineInfo
import uniffi.trc_core.MergeResult
import uniffi.trc_core.PairException
import uniffi.trc_core.PairHost
import uniffi.trc_core.PairPreview
import uniffi.trc_core.PhoneKey
import uniffi.trc_core.PollResult
import uniffi.trc_core.clusterGet
import uniffi.trc_core.clusterPodDelete
import uniffi.trc_core.clusterPodLog
import uniffi.trc_core.clusterPods
import uniffi.trc_core.clusterPut
import uniffi.trc_core.containerAction
import uniffi.trc_core.kubeconfigContexts
import uniffi.trc_core.machineActions
import uniffi.trc_core.machineDelete
import uniffi.trc_core.machineGet
import uniffi.trc_core.machinePut
import uniffi.trc_core.mergeSettings
import uniffi.trc_core.SshException
import uniffi.trc_core.pairOpen as corePairOpen
import uniffi.trc_core.parseSettings
import uniffi.trc_core.poll
import uniffi.trc_core.publicKeyOf
import uniffi.trc_core.FilesTarget
import uniffi.trc_core.TermKind
import uniffi.trc_core.Terminal
import uniffi.trc_core.TerminalSink
import uniffi.trc_core.serviceSet
import uniffi.trc_core.sessionsCloseAll
import uniffi.trc_core.terminalOpen
import java.util.Base64
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/** Состояние машины в списке. */
sealed interface Row {
    data object Polling : Row
    data class Online(val r: PollResult) : Row
    data class Error(val text: String) : Row
    /** Ключ хоста не принят (или не успели спросить): `changed` - ключ изменился. */
    data class Untrusted(val key: String, val changed: Boolean) : Row
}

/** Состояние кластера в списке. */
sealed interface KubeRow {
    data object Polling : KubeRow
    /** kubeconfig ещё не импортирован. */
    data object NoConfig : KubeRow
    data class Ready(val a: ClusterAnswer) : KubeRow
    data class Error(val text: String, val insecure: Boolean) : KubeRow
    /** Ключ хоста машины входа не принят (или не успели спросить). */
    data class Untrusted(val key: String, val changed: Boolean) : KubeRow
}

/** Выбор контекста kubeconfig кластера: ждёт ответа пользователя. */
/** `insecure` - контексты без проверки сертификата; `via` - название машины входа (пусто - напрямую). */
data class KubePick(val cluster: String, val contexts: List<String>, val insecure: Set<String>, val via: String)

/** Итог действия на машине для экрана машины: фраза в снэкбар и хвост вывода (может быть пустым). */
data class Notice(val machine: String, val text: String, val output: String)

data class UiState(
    val settings: String? = null,
    val machines: List<MachineInfo> = emptyList(),
    val clusters: List<ClusterInfo> = emptyList(),
    val kubeRows: Map<String, KubeRow> = emptyMap(),
    val kubePick: KubePick? = null,
    val problems: List<String> = emptyList(),
    val keys: List<KeyInfo> = emptyList(),
    val defaultKey: String? = null,
    val fingerprints: Map<String, String> = emptyMap(),
    val rows: Map<String, Row> = emptyMap(),
    val prompts: List<TrustPrompt> = emptyList(),
    /** Машина -> какое действие на ней идёт ("svc:id", "ctr:имя"); пока идёт, остальные действия машины недоступны. */
    val busy: Map<String, String> = emptyMap(),
    val notice: Notice? = null,
)

/** Хост из QR для показа; `conflict` - уже доверенное другое значение (тогда отпечатки из QR не импортируются). */
data class PlannedHost(val host: PairHost, val conflict: String?)

/**
 * Что будет сделано при импорте (QR или файл): слияние с машинами телефона. `pv` - расшифрованный QR (у файла нет),
 * `deletedIds` - машины, удалённые на телефоне раньше (вернуть можно галочкой, `alsoAdd`), `add` - новые значения
 * доверенных отпечатков (только для добавляемых машин).
 */
data class PairPlan(
    val imported: String,
    val pv: PairPreview?,
    val merge: MergeResult,
    val deletedIds: List<String>,
    val alsoAdd: Set<String>,
    val labels: Map<String, String>,
    val problems: List<String>,
    val hosts: List<PlannedHost>,
    val add: Map<String, String>,
)

/** Импорт по QR. До `pairImport` ничего не сохраняется. `text` - прочитанный QR (ждём код), `plan` - расшифровано. */
data class PairState(val text: String? = null, val wrong: Int = 0, val busy: Boolean = false, val error: String? = null, val plan: PairPlan? = null)

const val PAIR_PREFIX = "TRC1:"
const val PAIR_MAX_TRIES = 5

class UpdateInfo(val version: String, val notes: String, val apkUrl: String, val shaUrl: String)

data class UpdateState(val busy: Boolean = false, val found: UpdateInfo? = null, val message: String? = null, val dialog: Boolean = false, val waitPermission: Boolean = false)

class MainViewModel(private val app: Application) : AndroidViewModel(app) {
    private val repo = Repo(app)
    private val _s = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _s
    private val jobs = HashMap<String, Job>()
    private val _p = MutableStateFlow(PairState())
    val pair: StateFlow<PairState> = _p

    // ---- блокировка приложения ----
    // Пока `locked`: нет содержимого, нет опросов, ключи не используются. Запрос отпечатка / PIN показывает Activity.

    private val _locked = MutableStateFlow(lockNeeded(repo.lockEnabled() && repo.deviceSecure(), null, 0))
    val locked: StateFlow<Boolean> = _locked
    private val _lockOn = MutableStateFlow(repo.lockEnabled())
    /** Настройка «спрашивать отпечаток / PIN» (действует, только если на телефоне есть блокировка экрана). */
    val lockOn: StateFlow<Boolean> = _lockOn
    val deviceSecure get() = repo.deviceSecure()

    /** Когда приложение ушло в фон (elapsedRealtime), `null` - не уходило. */
    var leftAt: Long? = null

    /** Запрос проверки пользователя; ставит Activity. Результат `true` - прошёл. */
    var askAuth: (((Boolean) -> Unit) -> Unit)? = null

    fun confirm(done: (Boolean) -> Unit) { askAuth?.invoke(done) ?: done(false) }

    fun unlock() { _locked.value = false; refreshAll() }

    /** Вернулись из фона: либо блокируем, либо обновляем состояние машин (соединения закрыты). */
    fun returned(now: Long) {
        val left = leftAt ?: return
        leftAt = null
        if (lockNeeded(repo.lockEnabled() && repo.deviceSecure(), left, now)) _locked.value = true else refreshAll()
    }

    fun setLock(on: Boolean) { repo.setLockEnabled(on); _lockOn.value = on }

    private val authLock = Any()
    private var lastAuth = 0L

    /** Для потока ввода-вывода: повторный запрос, когда окно проверки истекло. Параллельные запросы сливаются в один. */
    private fun reauth(since: Long): Boolean = synchronized(authLock) {
        if (lastAuth > since) return true
        val f = CompletableFuture<Boolean>()
        Handler(Looper.getMainLooper()).post { confirm { f.complete(it) } }
        val ok = try { f.get(120, TimeUnit.SECONDS) } catch (e: Exception) { false }
        if (ok) lastAuth = SystemClock.elapsedRealtime()
        ok
    }

    private fun requireUnlocked() { if (_locked.value) throw SshException.Failed(app.getString(R.string.err_locked)) }

    /** Подписывает аппаратными ключами по просьбе ядра; закрытый ключ остаётся в Keystore. */
    private val signer = object : KeySigner {
        override fun sign(keyName: String, data: ByteArray): ByteArray {
            requireUnlocked()
            val k = repo.keys().firstOrNull { it.hardware && it.name == keyName } ?: throw SshException.Failed(app.getString(R.string.err_no_key))
            val t0 = SystemClock.elapsedRealtime()
            return try {
                try { repo.sign(k.id, data) } catch (e: UserNotAuthenticatedException) {
                    // окно в 10 минут истекло (например, долгое переподключение терминала): один повторный запрос
                    if (!reauth(t0)) throw SshException.Failed(app.getString(R.string.err_auth_cancelled))
                    repo.sign(k.id, data)
                }
            } catch (e: SshException) { throw e } catch (e: Exception) { throw SshException.Failed(e.message ?: e.toString()) }
        }

        /** Расшифровывает импортированный ключ только когда ядро выбрало его для входа; экземпляр нигде не храним и не логируем. */
        override fun load(keyName: String): ImportedKey {
            requireUnlocked()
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
        refreshAll() // пока заблокировано, poll ничего не делает; после разблокировки опрос идёт заново
    }

    // --- обновление приложения (GitHub: выпуски или ночная сборка, см. Update.kt) ---
    private val updatePrefs = app.getSharedPreferences("update", 0)
    private val apkFile = File(app.cacheDir, "update/trc.apk")
    private val _u = MutableStateFlow(UpdateState())
    val update: StateFlow<UpdateState> = _u

    init {
        // тихая проверка обновления не чаще раза в сутки
        if (System.currentTimeMillis() - updatePrefs.getLong("checked", 0) > 24 * 3600_000L) checkUpdate(false)
    }

    /** `manual`: из настроек, с ответом пользователю; тихая проверка молчит об ошибках. */
    fun checkUpdate(manual: Boolean) {
        if (_u.value.busy) return
        _u.update { it.copy(busy = true, message = null) }
        viewModelScope.launch {
            val res = runCatching { withContext(Dispatchers.IO) { fetchRelease(BuildConfig.CHANNEL) } }
            updatePrefs.edit().putLong("checked", System.currentTimeMillis()).apply()
            val rel = res.getOrNull()
            val apk = rel?.let { pickApk(it.assets.keys, Build.SUPPORTED_ABIS.toList()) }
            val found = if (rel != null && apk != null && isUpdate(BuildConfig.CHANNEL, rel, BuildConfig.VERSION_NAME, BuildConfig.COMMIT))
                UpdateInfo(if (BuildConfig.CHANNEL == "nightly") nightlyCommit(rel.notes)!!.take(7) else rel.tag.removePrefix("v"), rel.notes.lines().filterNot { it.startsWith("commit: ") }.joinToString("\n").trim(), rel.assets.getValue(apk), rel.assets[apk + ".sha256"] ?: "")
            else null
            _u.update { it.copy(busy = false, found = found, message = when {
                !manual -> null
                res.isFailure -> updateError(res.exceptionOrNull()!!)
                found == null -> app.getString(R.string.update_none)
                else -> null
            }) }
        }
    }

    private fun updateError(e: Throwable) = app.getString(if (e is RateLimited) R.string.update_rate_limited else R.string.update_failed, e.message ?: "")

    fun showUpdate(on: Boolean) = _u.update { it.copy(dialog = on) }

    /** Скачать, сверить сумму, установить; без разрешения на установку открывается экран системы, дальше - [updateResume]. */
    fun installUpdate() {
        val f = _u.value.found ?: return
        _u.update { it.copy(dialog = false, busy = true, message = app.getString(R.string.update_downloading)) }
        viewModelScope.launch {
            val err = runCatching { withContext(Dispatchers.IO) { downloadApk(f.apkUrl, f.shaUrl, apkFile) } }.exceptionOrNull()
            _u.update { it.copy(busy = false, message = err?.let(::updateError)) }
            if (err == null) commitInstall()
        }
    }

    private fun commitInstall() {
        if (!app.packageManager.canRequestPackageInstalls()) {
            _u.update { it.copy(waitPermission = true, message = app.getString(R.string.update_allow)) }
            app.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + app.packageName)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } else {
            _u.update { it.copy(waitPermission = false, message = null) }
            runCatching { installApk(app, apkFile) }.onFailure { e -> _u.update { it.copy(message = updateError(e)) } }
        }
    }

    /** Вернулись с экрана «установка из неизвестных источников»: продолжаем, если разрешили. */
    fun updateResume() {
        if (_u.value.waitPermission && app.packageManager.canRequestPackageInstalls()) commitInstall()
    }

    private fun reloadKeys() = _s.update { it.copy(keys = repo.keys(), defaultKey = repo.defaultKeyId()) }

    /** `keepRows`: после правки одной машины остальные строки не сбрасываются. */
    private fun applySettings(text: String?, keepRows: Boolean = false) {
        val sum = text?.let { parseSettings(it) }
        // `local` - этот компьютер, на телефоне его нет
        val machines = sum?.machines?.filter { m -> !m.local } ?: emptyList()
        val clusters = sum?.clusters ?: emptyList()
        _s.update { it.copy(settings = text, machines = machines, clusters = clusters, problems = sum?.problems ?: emptyList(), rows = if (keepRows) it.rows.filterKeys { k -> machines.any { m -> m.id == k } } else emptyMap(), kubeRows = if (keepRows) it.kubeRows.filterKeys { k -> clusters.any { c -> c.id == k } } else emptyMap()) }
    }

    fun machineEdit(id: String): MachineEdit = machineGet(_s.value.settings ?: "", id)

    /** Сохраняет новую (`old` = null) или правленую машину; возвращает текст ошибки проверки или null. */
    fun saveMachine(old: String?, e: MachineEdit): String? {
        val text = try { machinePut(_s.value.settings ?: "", old, e) } catch (x: EditException.Failed) { return x.text }
        repo.saveSettings(text)
        sessionsCloseAll() // настройки машины изменились: старое соединение не годится
        // создание или возврат машины с этим id отменяет «удалена на телефоне»
        repo.setDeletedIds(repo.deletedIds() - e.id.trim())
        applySettings(text, keepRows = true)
        poll(e.id.trim())
        return null
    }

    fun deleteMachine(id: String) {
        val text = machineDelete(_s.value.settings ?: "", id)
        repo.saveSettings(text)
        sessionsCloseAll()
        repo.setDeletedIds(repo.deletedIds() + id)
        applySettings(text, keepRows = true)
    }

    // ---- кластеры Kubernetes ----

    fun clusterEdit(id: String): ClusterEdit = clusterGet(_s.value.settings ?: "", id)

    /** Сохраняет название, контекст и машину входа кластера; возвращает текст ошибки проверки или null. */
    fun saveCluster(id: String, e: ClusterEdit): String? {
        val text = try { clusterPut(_s.value.settings ?: "", id, e) } catch (x: EditException.Failed) { return x.text }
        repo.saveSettings(text)
        sessionsCloseAll() // машина входа изменилась: старое соединение не годится
        applySettings(text, keepRows = true)
        pollCluster(id)
        return null
    }

    /** Контексты импортированного kubeconfig для выбора; пусто, если файла нет или он не читается. Блокирующий вызов. */
    fun kubeContexts(id: String): List<String> = runCatching { kubeCall(id) { _, cfg, _ -> kubeconfigContexts(cfg).contexts } }.getOrDefault(emptyList())

    fun podFilter(id: String): PodFilter? = repo.podFilter(id)
    fun setPodFilter(id: String, f: PodFilter) = repo.setPodFilter(id, f)

    private val kubeJobs = HashMap<String, Job>()

    /** `insecure` - флаг из свежего файла kubeconfig; без него при ошибке остаётся прежний известный флаг строки. */
    fun pollCluster(id: String, keep: Boolean = false, insecure: Boolean? = null) {
        if (_locked.value) return
        val known = insecure ?: when (val r = _s.value.kubeRows[id]) {
            is KubeRow.Ready -> r.a.insecure
            is KubeRow.Error -> r.insecure
            else -> false
        }
        kubeJobs[id]?.cancel()
        if (!keep) setKube(id, KubeRow.Polling)
        kubeJobs[id] = viewModelScope.launch {
            val row = withContext(Dispatchers.IO) { runPollCluster(id, known) }
            setKube(id, row)
        }
    }

    private fun setKube(id: String, row: KubeRow) = _s.update { it.copy(kubeRows = it.kubeRows + (id to row)) }

    private fun runPollCluster(id: String, known: Boolean): KubeRow {
        if (!repo.hasKubeconfig(id)) return KubeRow.NoConfig
        return try {
            val a = kubeCall(id) { st, cfg, ctx -> clusterPods(st.settings ?: "", id, cfg, ctx, phoneKeys(st), defaultKeyName(st), signer, st.fingerprints) }
            if (a.error.isEmpty()) KubeRow.Ready(a) else KubeRow.Error(a.error, a.insecure || known)
        } catch (e: SshException) {
            untrusted(e)?.let { KubeRow.Untrusted(it.key, it.changed) } ?: KubeRow.Error(e.message ?: e.toString(), known)
        } catch (e: Exception) {
            KubeRow.Error(e.message ?: e.toString(), known)
        }
    }

    /** kubeconfig расшифровывается на один вызов ядра (только когда приложение разблокировано); ключ хоста не принят - вопрос в очередь. */
    private fun <T> kubeCall(id: String, call: (UiState, String, String?) -> T): T {
        requireUnlocked()
        val cfg = repo.loadKubeconfig(id) ?: throw SshException.Failed(app.getString(R.string.kube_no_file))
        try {
            return call(_s.value, cfg, repo.kubeContext(id))
        } catch (e: SshException) {
            untrusted(e)
            throw e
        }
    }

    /** Консоль контейнера пода: kubeconfig расшифровывается на один вызов ядра. Блокирующий вызов. */
    fun podConsoleKind(cluster: String, ns: String, pod: String, container: String): TermKind =
        kubeCall(cluster) { _, cfg, ctx -> TermKind.PodConsole(cluster, cfg, ctx, ns, pod, container) }

    /** Цель файлов в контейнере пода (kubeconfig - на один вызов ядра). Блокирующий вызов. */
    fun podFilesTarget(cluster: String, ns: String, pod: String, container: String): FilesTarget =
        kubeCall(cluster) { _, cfg, ctx -> FilesTarget.Pod(cluster, cfg, ctx, ns, pod, container) }

    /** Последние 200 строк журнала контейнера. Блокирующий вызов: не из главного потока. */
    fun podLog(cluster: String, ns: String, pod: String, container: String): String =
        kubeCall(cluster) { st, cfg, ctx -> clusterPodLog(st.settings ?: "", cluster, cfg, ctx, ns, pod, container, 200u, phoneKeys(st), defaultKeyName(st), signer, st.fingerprints) }

    /** Удаляет под («перезапуск»), потом кластер опрашивается заново. Блокирующий вызов. */
    fun podDelete(cluster: String, ns: String, pod: String, uid: String) {
        kubeCall(cluster) { st, cfg, ctx -> clusterPodDelete(st.settings ?: "", cluster, cfg, ctx, ns, pod, uid, phoneKeys(st), defaultKeyName(st), signer, st.fingerprints) }
        pollCluster(cluster, keep = true)
    }

    /** Файл kubeconfig из выбора файла: ядро проверяет, что это YAML; сохраняется зашифрованным. */
    fun importKubeconfig(id: String, uri: Uri) = viewModelScope.launch {
        val text = withContext(Dispatchers.IO) { readText(uri) }
        val info = text?.let { kubeconfigContexts(it) }
        if (text == null || info == null || info.error.isNotEmpty()) return@launch toast(app.getString(R.string.kube_bad_file, info?.error ?: app.getString(R.string.msg_settings_bad)))
        try {
            withContext(Dispatchers.IO) { repo.saveKubeconfig(id, text) }
        } catch (e: Exception) {
            return@launch toast(e.message ?: e.toString())
        }
        val cluster = _s.value.clusters.firstOrNull { it.id == id }
        // контекст, которым будет пользоваться кластер; пусто - в файле их несколько и выбирает пользователь
        val ctx = cluster?.context?.takeIf { it.isNotEmpty() } ?: info.current.ifEmpty { info.contexts.singleOrNull().orEmpty() }
        val insecure = if (ctx.isEmpty()) info.insecure.isNotEmpty() else ctx in info.insecure
        toast(app.getString(R.string.kube_saved) + if (insecure) ". " + app.getString(R.string.kube_insecure) else "")
        // контекст не назван в настройках и в файле их несколько: спрашиваем
        if (cluster?.context.isNullOrEmpty() && info.contexts.size > 1) _s.update { it.copy(kubePick = KubePick(id, info.contexts, info.insecure.toSet(), cluster?.via.orEmpty())) }
        pollCluster(id, insecure = if (ctx.isEmpty()) false else insecure)
    }

    fun removeKubeconfig(id: String) {
        repo.removeKubeconfig(id)
        setKube(id, KubeRow.NoConfig)
    }

    /** «Сменить контекст»: список читается из сохранённого файла. */
    fun pickContext(id: String) {
        viewModelScope.launch {
            try {
                // расшифровка тем же путём, что у остальных вызовов: только при снятой блокировке и не в главном потоке
                val info = withContext(Dispatchers.IO) { kubeCall(id) { _, cfg, _ -> kubeconfigContexts(cfg) } }
                if (info.contexts.size > 1) _s.update { it.copy(kubePick = KubePick(id, info.contexts, info.insecure.toSet(), it.clusters.firstOrNull { c -> c.id == id }?.via.orEmpty())) }
            } catch (e: Exception) {
                toast(e.message ?: e.toString())
            }
        }
    }

    fun chooseContext(name: String?) {
        val p = _s.value.kubePick ?: return
        _s.update { it.copy(kubePick = null) }
        if (name != null) { repo.setKubeContext(p.cluster, name); pollCluster(p.cluster, insecure = name in p.insecure) }
    }

    fun hasKubeconfig(id: String) = repo.hasKubeconfig(id)

    /** Ключи для выпадающего списка машины: имена ключей телефона. */
    fun keyNames(): List<String> = _s.value.keys.map { it.name }

    fun refreshAll() {
        _s.value.machines.forEach { poll(it.id) }
        _s.value.clusters.forEach { pollCluster(it.id) }
    }

    /** `keep`: после действия экран не мигает - прежние данные остаются, пока идёт повторный опрос. */
    fun poll(id: String, keep: Boolean = false) {
        if (_locked.value) return
        jobs[id]?.cancel()
        if (!keep) setRow(id, Row.Polling)
        jobs[id] = viewModelScope.launch {
            val row = withContext(Dispatchers.IO) { runPoll(id) }
            setRow(id, row)
        }
    }

    private fun setRow(id: String, row: Row) = _s.update { it.copy(rows = it.rows + (id to row)) }

    private fun runPoll(id: String): Row {
        val st = _s.value
        if (st.keys.isEmpty()) return Row.Error(app.getString(R.string.err_no_key))
        return try {
            val r = poll(st.settings ?: "", id, phoneKeys(st), defaultKeyName(st), signer, st.fingerprints)
            if (r.online) Row.Online(r) else Row.Error(r.error)
        } catch (e: SshException) {
            untrusted(e) ?: Row.Error(e.message ?: e.toString())
        } catch (e: Exception) {
            Row.Error(e.message ?: e.toString())
        }
    }

    private fun phoneKeys(st: UiState) = st.keys.map { k -> PhoneKey(k.name, if (k.hardware) KeyKind.Hardware(Base64.getDecoder().decode(k.blob)) else KeyKind.Imported) }

    private fun defaultKeyName(st: UiState) = st.keys.firstOrNull { it.id == st.defaultKey }?.name

    /** Ключ хоста не принят: ставит вопрос в очередь и отдаёт строку «не доверяем»; для прочих ошибок - null. */
    private fun untrusted(e: SshException): Row.Untrusted? {
        val p = when (e) {
            is SshException.HostKeyUnknown -> TrustPrompt(e.trustKey, e.label, e.jump, e.fingerprint, null)
            is SshException.HostKeyChanged -> TrustPrompt(e.trustKey, e.label, e.jump, e.got, e.expected)
            else -> return null
        }
        enqueue(p)
        return Row.Untrusted(p.key, p.expected != null)
    }

    /** Службы и команды машины из настроек (разбирает ядро). */
    fun actionsOf(id: String): MachineActions = machineActions(_s.value.settings ?: "", id)

    fun setService(id: String, service: String, on: Boolean) = act(id, "svc:$service") { st, keys -> serviceSet(st.settings ?: "", id, service, on, keys, defaultKeyName(st), signer, st.fingerprints) }

    /** Открывает терминал на машине. Вход блокирующий: звать не из главного потока. Ключ хоста не принят - вопрос уходит в очередь, ошибка - тому, кто открывает. */
    fun openTerminal(id: String, kind: TermKind, cols: Int, rows: Int, sink: TerminalSink): Terminal {
        val st = _s.value
        // у пода ключ SSH нужен только при входе через машину: это проверяет ядро
        if (st.keys.isEmpty() && kind !is TermKind.PodConsole) throw SshException.Failed(app.getString(R.string.err_no_key))
        try {
            return terminalOpen(st.settings ?: "", id, kind, cols.toUInt(), rows.toUInt(), phoneKeys(st), defaultKeyName(st), signer, st.fingerprints, sink)
        } catch (e: SshException) {
            untrusted(e)
            throw e
        }
    }

    /** Всё, что ядру нужно для входа на машину: файлы идут тем же путём, что опрос и действия. Звать не из главного потока не обязательно, но нет ключа - ошибка. */
    class Login(val settings: String, val keys: List<PhoneKey>, val defaultKey: String?, val signer: KeySigner, val fingerprints: Map<String, String>)

    fun login(needKey: Boolean = true): Login {
        val st = _s.value
        if (needKey && st.keys.isEmpty()) throw SshException.Failed(app.getString(R.string.err_no_key))
        return Login(st.settings ?: "", phoneKeys(st), defaultKeyName(st), signer, st.fingerprints)
    }

    /** Ключ хоста не принят при работе с файлами: вопрос уходит в очередь, как у остальных действий. */
    fun hostKey(e: SshException) { untrusted(e) }

    fun containerOp(id: String, name: String, op: ContainerOp) = act(id, "ctr:$name") { st, keys -> containerAction(st.settings ?: "", id, name, op, keys, defaultKeyName(st), signer, st.fingerprints) }

    /** Одно действие на машину за раз: итог уходит в `notice`, потом машина опрашивается заново. */
    private fun act(id: String, what: String, call: (UiState, List<PhoneKey>) -> ActionResult) {
        val st = _s.value
        if (id in st.busy) return
        if (st.keys.isEmpty()) return _s.update { it.copy(notice = Notice(id, app.getString(R.string.err_no_key), "")) }
        _s.update { it.copy(busy = it.busy + (id to what)) }
        viewModelScope.launch {
            val r = withContext(Dispatchers.IO) {
                try {
                    call(st, phoneKeys(st))
                } catch (e: SshException) {
                    val text = if (untrusted(e) != null) app.getString(R.string.err_not_trusted) else e.message ?: e.toString()
                    ActionResult(false, -1, "", text)
                } catch (e: Exception) {
                    ActionResult(false, -1, "", e.message ?: e.toString())
                }
            }
            _s.update { it.copy(busy = it.busy - id, notice = Notice(id, r.text, r.output)) }
            poll(id, keep = true)
        }
    }

    fun clearNotice() = _s.update { it.copy(notice = null) }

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
        sessionsCloseAll() // доверие снято: соединение с этим хостом больше не проверено
        _s.update { it.copy(fingerprints = repo.fingerprints()) }
    }

    /** Файл настроек: тот же экран предпросмотра, что и у QR; сохраняется только по «Импорт». */
    fun importSettings(uri: Uri, onReady: () -> Unit) = viewModelScope.launch {
        val text = withContext(Dispatchers.IO) { readText(uri) }
        if (text == null || parseSettings(text).machines.none { !it.local }) return@launch toast(R.string.msg_settings_bad)
        _p.value = PairState(plan = plan(text, null, emptySet()))
        onReady()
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
                _p.update { it.copy(busy = false, plan = plan(pv.settings, pv, emptySet())) }
            } catch (e: PairException.WrongCode) {
                _p.update { it.copy(busy = false, wrong = it.wrong + 1, error = e.text) }
            } catch (e: PairException.Failed) {
                _p.value = PairState(error = e.text) // просрочен или не тот формат: код тут не поможет, нужен другой QR
            } catch (e: Exception) {
                _p.value = PairState(error = e.message ?: e.toString())
            }
        }
    }

    private fun plan(imported: String, pv: PairPreview?, alsoAdd: Set<String>): PairPlan {
        val st = _s.value
        val deleted = repo.deletedIds().toList()
        val m = mergeSettings(st.settings ?: "", imported, deleted, alsoAdd.toList())
        val sum = parseSettings(imported)
        // отпечатки из QR - только для добавляемых машин: у оставшихся машин маршрут телефона, компьютерный отпечаток к ним может не относиться
        val work = HashMap(st.fingerprints)
        val hosts = pv?.hosts.orEmpty().filter { it.machineId in m.added }.map { h ->
            val merged = mergeTrust(work[h.trustKey], h.fingerprints)
            if (merged == null) PlannedHost(h, work[h.trustKey]) else { work[h.trustKey] = merged; PlannedHost(h, null) }
        }
        val ids = if (alsoAdd.isEmpty()) m.deletedBefore else mergeSettings(st.settings ?: "", imported, deleted, emptyList()).deletedBefore
        return PairPlan(imported, pv, m, ids, alsoAdd, sum.machines.associate { it.id to it.label }, sum.problems, hosts, work.filter { (k, v) -> st.fingerprints[k] != v })
    }

    /** Галочка «вернуть» у машины, удалённой на телефоне раньше. */
    fun pairToggle(id: String) {
        val p = _p.value.plan ?: return
        val also = if (id in p.alsoAdd) p.alsoAdd - id else p.alsoAdd + id
        _p.update { it.copy(plan = plan(p.imported, p.pv, also)) }
    }

    /** Подтверждённый импорт: новые машины вливаются в список телефона (версия телефона не меняется), отпечатки без конфликтов добавляются. */
    fun pairImport() = viewModelScope.launch {
        val plan = _p.value.plan ?: return@launch
        try {
            withContext(Dispatchers.IO) {
                repo.saveSettings(plan.merge.text)
                repo.setDeletedIds(repo.deletedIds() - plan.merge.added.toSet())
                plan.add.forEach { (k, v) -> repo.trust(k, v) }
            }
        } catch (e: Exception) {
            return@launch toast(e.message ?: e.toString())
        }
        sessionsCloseAll() // импорт мог изменить машины и отпечатки
        _s.update { it.copy(fingerprints = repo.fingerprints()) }
        applySettings(plan.merge.text)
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
        sessionsCloseAll()
        reloadKeys()
        refreshAll()
        toast(R.string.msg_key_ok)
    }

    fun renameKey(k: KeyInfo, name: String) {
        if (check(name, k) != NameCheck.Ok) return
        repo.rename(k.id, name)
        sessionsCloseAll()
        reloadKeys()
        refreshAll() // ключ выбирается по имени: машины с этим именем в identity теперь могут получить другой ключ
    }

    fun deleteKey(k: KeyInfo) {
        repo.delete(k.id)
        sessionsCloseAll()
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
