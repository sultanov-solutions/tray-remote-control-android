package solutions.sultanov.trc

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row as LRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.trc_core.ByteSink
import uniffi.trc_core.ByteSource
import uniffi.trc_core.FileEntry
import uniffi.trc_core.FileKind
import uniffi.trc_core.FilesTarget
import uniffi.trc_core.Listing
import uniffi.trc_core.MountDir
import uniffi.trc_core.SshException
import uniffi.trc_core.TransferObserver
import uniffi.trc_core.filesContainerFolders
import uniffi.trc_core.filesDelete
import uniffi.trc_core.filesDownload
import uniffi.trc_core.filesDownloadFolder
import uniffi.trc_core.filesList
import uniffi.trc_core.filesMkdir
import uniffi.trc_core.filesRead
import uniffi.trc_core.filesRename
import uniffi.trc_core.filesUpload
import uniffi.trc_core.filesWrite
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.text.DateFormat
import java.util.Date

/** Ход передачи для окна с «Отменить»: ядро зовёт `progress` и спрашивает `cancelled` из потока передачи. */
private class Transfer(title: String) : TransferObserver {
    var title by mutableStateOf(title)
    var done by mutableLongStateOf(0)
    var total by mutableLongStateOf(0)

    @Volatile
    var stop = false
    override fun progress(done: ULong, total: ULong) {
        this.done = done.toLong()
        this.total = total.toLong()
    }
    override fun cancelled() = stop
}

/** Открытый в редакторе файл: `text` - что в поле, `saved` - что на машине. */
private class Editor(val path: String, val name: String, val saved: String) {
    var text by mutableStateOf(saved)
    val dirty get() = text != saved
}

private fun sinkTo(out: java.io.OutputStream) = object : ByteSink {
    override fun write(data: ByteArray) = try { out.write(data) } catch (e: IOException) { throw SshException.Failed(e.message ?: e.toString()) }
}

private fun sourceFrom(ins: InputStream) = object : ByteSource {
    override fun read(max: UInt): ByteArray = try {
        val buf = ByteArray(max.toInt())
        val n = ins.read(buf)
        if (n <= 0) ByteArray(0) else buf.copyOf(n)
    } catch (e: IOException) {
        throw SshException.Failed(e.message ?: e.toString())
    }
}

private fun fmtSize(b: ULong): String {
    val v = b.toDouble()
    return when {
        v < 1024 -> "$b B"
        v < 1024 * 1024 -> "%.1f KB".format(v / 1024)
        v < 1024.0 * 1024 * 1024 -> "%.1f MB".format(v / 1024 / 1024)
        else -> "%.2f GB".format(v / 1024 / 1024 / 1024)
    }
}

private fun fmtDate(sec: ULong): String = if (sec == 0UL) "" else DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT).format(Date(sec.toLong() * 1000))

private fun join(dir: String, name: String) = dir.trimEnd('/') + "/" + name

/** Имя и размер выбранного файла (-1 - неизвестно). */
private fun nameAndSize(ctx: Context, uri: Uri): Pair<String, Long> {
    ctx.contentResolver.query(uri, null, null, null, null)?.use { c ->
        if (c.moveToFirst()) {
            val n = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            val z = c.getColumnIndex(OpenableColumns.SIZE)
            return Pair(if (n >= 0) c.getString(n) else uri.lastPathSegment.orEmpty(), if (z >= 0 && !c.isNull(z)) c.getLong(z) else -1L)
        }
    }
    return Pair(uri.lastPathSegment.orEmpty(), -1L)
}

/** Копирует скачанную папку в выбранную пользователем папку (SAF); отмена или сбой убирают недокопированное. */
private fun copyTree(ctx: Context, from: File, parentDoc: Uri, t: Transfer) {
    val cr = ctx.contentResolver
    val doc = DocumentsContract.createDocument(cr, parentDoc, DocumentsContract.Document.MIME_TYPE_DIR, from.name) ?: throw IOException(from.name)
    try {
        for (f in from.listFiles().orEmpty()) {
            if (t.stop) throw IOException("cancelled")
            if (f.isDirectory) copyTree(ctx, f, doc, t) else {
                val d = DocumentsContract.createDocument(cr, doc, "application/octet-stream", f.name) ?: throw IOException(f.name)
                (cr.openOutputStream(d) ?: throw IOException(f.name)).use { o -> f.inputStream().use { it.copyTo(o) } }
            }
        }
    } catch (e: Exception) {
        runCatching { DocumentsContract.deleteDocument(cr, doc) }
        throw e
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
/** `pod` - `ns/под` для файлов контейнера пода (тогда `id` - кластер, `container` - контейнер пода). */
fun FilesScreen(vm: MainViewModel, id: String, container: String, pod: String, onBack: () -> Unit) {
    val ctx = LocalContext.current
    val s by vm.state.collectAsState()
    val isPod = pod.isNotEmpty()
    val label = s.machines.firstOrNull { it.id == id }?.label ?: s.clusters.firstOrNull { it.id == id }?.label ?: id
    /** Зовётся внутри `core {}`: kubeconfig пода расшифровывается на один вызов. */
    fun target(): FilesTarget = when {
        isPod -> pod.split('/').let { vm.podFilesTarget(id, it[0], it[1], container) }
        container.isEmpty() -> FilesTarget.Machine
        else -> FilesTarget.Container(container)
    }
    val scope = rememberCoroutineScope()
    val snack = remember { SnackbarHostState() }

    var listing by remember { mutableStateOf<Listing?>(null) }
    var loading by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    var folders by remember { mutableStateOf<List<MountDir>>(emptyList()) }
    var menu by remember { mutableStateOf(false) }
    var picked by remember { mutableStateOf<FileEntry?>(null) }
    var delete by remember { mutableStateOf<FileEntry?>(null) }
    var rename by remember { mutableStateOf<FileEntry?>(null) }
    var mkdir by remember { mutableStateOf(false) }
    var editor by remember { mutableStateOf<Editor?>(null) }
    var confirmSave by remember { mutableStateOf(false) }
    var discard by remember { mutableStateOf(false) }
    var transfer by remember { mutableStateOf<Transfer?>(null) }
    var toDownload by remember { mutableStateOf<FileEntry?>(null) }
    var toUpload by remember { mutableStateOf<List<Uri>>(emptyList()) }

    val here = listing?.path ?: "~"
    val tooBig = stringResource(R.string.files_too_big)
    val savedText = stringResource(R.string.files_saved)

    /** Вызов ядра вне главного потока: ключ хоста уходит в очередь вопросов, ошибка - текстом. */
    suspend fun <T> core(call: (MainViewModel.Login) -> T): Result<T> = withContext(Dispatchers.IO) {
        try {
            Result.success(call(vm.login(!isPod)))
        } catch (e: SshException) {
            vm.hostKey(e)
            Result.failure(e)
        } catch (e: Exception) {
            Result.failure(e)
        }
    }

    fun say(text: String) = scope.launch { snack.showSnackbar(text) }

    fun load(path: String) {
        scope.launch {
            loading = true
            core { l -> filesList(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, path) }
                .onSuccess { listing = it; error = null }
                .onFailure { error = it.message ?: it.toString() }
            loading = false
        }
    }

    /** Действие над файлами: успех - обновить список, сбой - текст в снэкбар. */
    fun act(call: (MainViewModel.Login) -> Unit) {
        scope.launch {
            core(call).onFailure { say(it.message ?: it.toString()) }
            load(here)
        }
    }

    /** Передача с окном хода; отмена - флаг, который ядро видит само, и результат без сообщения об ошибке. */
    fun transferring(title: String, work: (MainViewModel.Login, Transfer) -> String?) {
        val t = Transfer(title)
        transfer = t
        scope.launch {
            val r = core { l -> work(l, t) }
            transfer = null
            r.onSuccess { if (!it.isNullOrEmpty()) say(it) }
            r.onFailure { if (!t.stop) say(it.message ?: it.toString()) }
            load(here)
        }
    }

    LaunchedEffect(Unit) {
        var start = "~"
        if (container.isNotEmpty() && !isPod) {
            core { l -> filesContainerFolders(l.settings, id, container, l.keys, l.defaultKey, l.signer, l.fingerprints) }
                .onSuccess { folders = it; start = it.firstOrNull()?.host ?: "~" }
                .onFailure { error = it.message ?: it.toString() }
        }
        if (error == null) load(start) else loading = false
    }
    DisposableEffect(Unit) { onDispose { transfer?.stop = true } }

    val saveFile = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        val e = toDownload
        toDownload = null
        if (uri == null || e == null) return@rememberLauncherForActivityResult
        transferring(ctx.getString(R.string.files_downloading, e.name)) { l, t ->
            val out = ctx.contentResolver.openOutputStream(uri) ?: throw IOException(e.name)
            try {
                out.use { filesDownload(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, join(here, e.name), sinkTo(it), t) }
            } catch (x: Exception) {
                // недокачанный файл не оставляем
                runCatching { DocumentsContract.deleteDocument(ctx.contentResolver, uri) }
                throw x
            }
            ctx.getString(R.string.files_download_done, e.name)
        }
    }
    val saveTree = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { tree ->
        val e = toDownload
        toDownload = null
        if (tree == null || e == null) return@rememberLauncherForActivityResult
        transferring(ctx.getString(R.string.files_downloading, e.name)) { l, t ->
            val tmp = File(ctx.cacheDir, "files-dl").apply { deleteRecursively(); mkdirs() }
            try {
                val r = filesDownloadFolder(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, here, e.name, tmp.path, t)
                copyTree(ctx, File(r.path), DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree)), t)
                r.warning.ifEmpty { ctx.getString(R.string.files_download_done, e.name) }
            } finally {
                tmp.deleteRecursively()
            }
        }
    }
    val pickUpload = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris -> if (uris.isNotEmpty()) toUpload = uris }

    fun startUpload(uris: List<Uri>) {
        transferring(ctx.getString(R.string.files_uploading, "")) { l, t ->
            uris.forEachIndexed { i, u ->
                val (name, size) = nameAndSize(ctx, u)
                t.title = ctx.getString(R.string.files_uploading, "${i + 1}/${uris.size}: $name")
                val ins = ctx.contentResolver.openInputStream(u) ?: throw IOException(name)
                ins.use { filesUpload(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, here, name, size.coerceAtLeast(0).toULong(), sourceFrom(it), t) }
            }
            ctx.getString(R.string.files_upload_done, uris.size)
        }
    }

    fun openText(e: FileEntry) {
        scope.launch {
            loading = true
            core { l -> filesRead(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, join(here, e.name), 1048576UL) }
                .onSuccess { if (it.truncated) say(tooBig) else editor = Editor(join(here, e.name), e.name, it.text) }
                .onFailure { say(it.message ?: it.toString()) }
            loading = false
        }
    }

    BackHandler(editor != null) { if (editor?.dirty == true) discard = true else editor = null }

    // ---- диалоги
    picked?.let { e ->
        val dir = e.kind == FileKind.DIR
        AlertDialog(
            onDismissRequest = { picked = null },
            title = { Text(e.name) },
            text = {
                Column {
                    if (e.kind == FileKind.FILE) FileAction(R.string.files_open_text, e.size <= 1048576UL) { picked = null; openText(e) }
                    if (e.kind != FileKind.OTHER) FileAction(R.string.files_download) { picked = null; toDownload = e; if (dir) saveTree.launch(null) else saveFile.launch(e.name) }
                    FileAction(R.string.files_rename) { picked = null; rename = e }
                    FileAction(R.string.files_delete) { picked = null; delete = e }
                }
            },
            confirmButton = {},
            dismissButton = { TextButton({ picked = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    delete?.let { e ->
        val dir = e.kind == FileKind.DIR
        AlertDialog(
            onDismissRequest = { delete = null },
            title = { Text(stringResource(R.string.files_delete_title)) },
            text = { Text(stringResource(if (dir) R.string.files_delete_folder_text else R.string.files_delete_file_text, e.name, here)) },
            confirmButton = { TextButton({ delete = null; act { l -> filesDelete(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, here, e.name, dir) } }) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ delete = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    rename?.let { e -> NameDialog(R.string.files_rename, e.name, { rename = null }) { n -> rename = null; act { l -> filesRename(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, here, e.name, n) } } }
    if (mkdir) NameDialog(R.string.files_new_folder, "", { mkdir = false }) { n -> mkdir = false; act { l -> filesMkdir(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, here, n) } }
    if (toUpload.isNotEmpty()) {
        val clash = toUpload.map { nameAndSize(ctx, it).first }.filter { n -> listing?.entries?.any { it.name == n } == true }
        if (clash.isEmpty()) {
            val u = toUpload
            toUpload = emptyList()
            startUpload(u)
        } else {
            AlertDialog(
                onDismissRequest = { toUpload = emptyList() },
                title = { Text(stringResource(R.string.files_overwrite_title)) },
                text = { Text(stringResource(R.string.files_replace_text, clash.joinToString(", "))) },
                confirmButton = { TextButton({ val u = toUpload; toUpload = emptyList(); startUpload(u) }) { Text(stringResource(R.string.files_replace)) } },
                dismissButton = { TextButton({ toUpload = emptyList() }) { Text(stringResource(R.string.cancel)) } },
            )
        }
    }
    transfer?.let { t ->
        AlertDialog(
            onDismissRequest = {},
            title = { Text(t.title) },
            text = {
                Column {
                    if (t.total > 0) LinearProgressIndicator({ (t.done.toFloat() / t.total).coerceIn(0f, 1f) }, Modifier.fillMaxWidth()) else LinearProgressIndicator(Modifier.fillMaxWidth())
                    Text(fmtSize(t.done.toULong()) + if (t.total > 0) " / " + fmtSize(t.total.toULong()) else "", style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(top = 8.dp))
                }
            },
            confirmButton = { TextButton({ t.stop = true }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    // ---- редактор
    editor?.let { ed ->
        if (confirmSave) {
            AlertDialog(
                onDismissRequest = { confirmSave = false },
                title = { Text(stringResource(R.string.files_overwrite_title)) },
                text = { Text(stringResource(R.string.files_overwrite_text, ed.path)) },
                confirmButton = {
                    TextButton({
                        confirmSave = false
                        val text = ed.text
                        scope.launch {
                            core { l -> filesWrite(l.settings, id, target(), l.keys, l.defaultKey, l.signer, l.fingerprints, ed.path, text.toByteArray()) }
                                .onSuccess { editor = Editor(ed.path, ed.name, text); say(savedText) }
                                .onFailure { say(it.message ?: it.toString()) }
                        }
                    }) { Text(stringResource(R.string.save)) }
                },
                dismissButton = { TextButton({ confirmSave = false }) { Text(stringResource(R.string.cancel)) } },
            )
        }
        if (discard) {
            AlertDialog(
                onDismissRequest = { discard = false },
                title = { Text(stringResource(R.string.files_unsaved_title)) },
                text = { Text(stringResource(R.string.files_unsaved_text)) },
                confirmButton = { TextButton({ discard = false; editor = null }) { Text(stringResource(R.string.files_discard), color = MaterialTheme.colorScheme.error) } },
                dismissButton = { TextButton({ discard = false }) { Text(stringResource(R.string.cancel)) } },
            )
        }
        Scaffold(snackbarHost = { SnackbarHost(snack) }, topBar = {
            TopAppBar(
                title = { Text(ed.name + if (ed.dirty) " *" else "") },
                navigationIcon = { IconButton({ if (ed.dirty) discard = true else editor = null }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } },
                actions = { TextButton({ confirmSave = true }, enabled = ed.dirty) { Text(stringResource(R.string.save)) } },
            )
        }) { pad ->
            OutlinedTextField(ed.text, { ed.text = it }, Modifier.padding(pad).fillMaxSize(), textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), keyboardOptions = KeyboardOptions.Default)
        }
        return
    }

    // ---- браузер
    Scaffold(snackbarHost = { SnackbarHost(snack) }, topBar = {
        TopAppBar(
            title = { Text(if (container.isEmpty()) label else if (isPod) "${pod.substringAfter('/')} · $container" else "$label · $container") },
            navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } },
            actions = {
                IconButton({ menu = true }) { Icon(Icons.Default.MoreVert, stringResource(R.string.menu)) }
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem({ Text(stringResource(R.string.files_new_folder)) }, { menu = false; mkdir = true }, enabled = listing != null)
                    DropdownMenuItem({ Text(stringResource(R.string.files_upload)) }, { menu = false; pickUpload.launch(arrayOf("*/*")) }, enabled = listing != null)
                    DropdownMenuItem({ Text(stringResource(R.string.files_refresh)) }, { menu = false; load(here) })
                    folders.forEach { f -> DropdownMenuItem({ Text("${f.inside}  →  ${f.host}") }, { menu = false; load(f.host) }) }
                }
            },
        )
    }) { pad ->
        Column(Modifier.padding(pad).fillMaxSize()) {
            listing?.let { PathBar(it.path) { p -> load(p) } }
            PullToRefreshBox(loading, { load(here) }, Modifier.fillMaxSize()) {
                LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
                    error?.let { item { Text(it, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(16.dp)) } }
                    val list = listing?.entries.orEmpty()
                    if (list.isEmpty() && error == null && !loading) item { Text(stringResource(R.string.files_empty), modifier = Modifier.padding(16.dp)) }
                    items(list, key = { it.name }) { e ->
                        LRow(
                            Modifier.fillMaxWidth().combinedClickable(onLongClick = { picked = e }, onClick = { if (e.kind == FileKind.DIR) load(join(here, e.name)) else picked = e }).padding(horizontal = 16.dp, vertical = 10.dp),
                        ) {
                            Text(if (e.kind == FileKind.DIR) "📁" else "📄", style = MaterialTheme.typography.titleMedium)
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(e.name, maxLines = 1)
                                val info = listOf(if (e.kind == FileKind.FILE) fmtSize(e.size) else "", fmtDate(e.mtime)).filter { it.isNotEmpty() }.joinToString(" · ")
                                if (info.isNotEmpty()) Text(info, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                        HorizontalDivider()
                    }
                }
            }
        }
    }
}

/** Путь сверху: нажатие на звено - переход в эту папку. */
@Composable
private fun PathBar(path: String, go: (String) -> Unit) {
    val parts = path.split('/').filter { it.isNotEmpty() }
    LRow(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 4.dp)) {
        TextButton({ go("/") }) { Text("/") }
        parts.forEachIndexed { i, p ->
            TextButton({ go("/" + parts.take(i + 1).joinToString("/")) }) { Text(p) }
            if (i < parts.size - 1) Text("/", Modifier.padding(vertical = 12.dp))
        }
    }
}

@Composable
private fun FileAction(text: Int, enabled: Boolean = true, onClick: () -> Unit) = TextButton(onClick, Modifier.fillMaxWidth(), enabled = enabled) { Text(stringResource(text), Modifier.fillMaxWidth()) }

/** Ввод имени для новой папки и переименования; пустое имя не принимается (остальные проверки - в ядре). */
@Composable
private fun NameDialog(title: Int, initial: String, onDismiss: () -> Unit, onOk: (String) -> Unit) {
    var name by remember { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(title)) },
        text = { OutlinedTextField(name, { name = it }, singleLine = true, label = { Text(stringResource(R.string.files_name)) }) },
        confirmButton = { TextButton({ onOk(name.trim()) }, enabled = name.isNotBlank() && name.trim() != initial) { Text(stringResource(R.string.ok)) } },
        dismissButton = { TextButton(onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
