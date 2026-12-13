package solutions.sultanov.trc

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row as LRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.trc_core.ClusterEdit
import uniffi.trc_core.ClusterInfo
import uniffi.trc_core.PodHealth
import uniffi.trc_core.PodInfo
import uniffi.trc_core.podNameMatches

// Цвета точек как в трее: хорошо, завершён, ждёт, плохо
private val Good = Color(0xFF2E9E4F)
private val Wait = Color(0xFFE0A100)

@Composable
private fun healthColor(h: PodHealth) = when (h) {
    PodHealth.GOOD -> Good
    PodHealth.DONE -> MaterialTheme.colorScheme.outline
    PodHealth.WAIT -> Wait
    PodHealth.BAD -> MaterialTheme.colorScheme.error
}

/** Худший цвет из подов, как `worst` в трее. */
@Composable
private fun worstColor(pods: List<PodInfo>): Color {
    val rank = { h: PodHealth -> when (h) { PodHealth.BAD -> 3; PodHealth.WAIT -> 2; PodHealth.GOOD -> 1; PodHealth.DONE -> 0 } }
    return pods.maxByOrNull { rank(it.health) }?.let { healthColor(it.health) } ?: MaterialTheme.colorScheme.outline
}

private fun bad(pods: List<PodInfo>) = pods.count { it.health == PodHealth.BAD }

/** Точка кластера как в трее: ошибка красная, есть плохие поды - жёлтая, всё хорошо - зелёная, ещё не знаем - серая. */
@Composable
private fun clusterDot(row: KubeRow?) = when (row) {
    is KubeRow.Error, is KubeRow.Untrusted -> MaterialTheme.colorScheme.error
    is KubeRow.Ready -> if (bad(row.a.pods) > 0) Wait else Good
    else -> MaterialTheme.colorScheme.outline
}

@Composable
private fun Dot(color: Color) = Box(Modifier.size(12.dp).background(color, CircleShape))

@Composable
private fun kubeError(row: KubeRow?): String? = when (row) {
    is KubeRow.Error -> row.text
    is KubeRow.Untrusted -> stringResource(if (row.changed) R.string.err_key_changed else R.string.err_not_trusted)
    else -> null
}

/** Строка кластера на экране машин: точка, название, «N подов, M с ошибками» или причина. */
@Composable
fun ClusterRow(c: ClusterInfo, row: KubeRow?, saved: PodFilter?, onClick: () -> Unit) {
    val err = kubeError(row)
    LRow(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Dot(clusterDot(row))
        Spacer(Modifier.width(16.dp))
        Column {
            Text(c.label, style = MaterialTheme.typography.titleMedium)
            when {
                err != null -> Text(err, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
                row is KubeRow.NoConfig -> Text(stringResource(R.string.kube_no_file), style = MaterialTheme.typography.bodyMedium)
                row is KubeRow.Ready -> {
                    // считаются поды выбранных на телефоне пространств имён (поиск и «с ошибками» - временные, в счёт не входят)
                    val shown = filterPods(row.a.pods, effectiveFilter(saved, row.a.settingsNamespaces, row.a.namespaces).copy(query = "", onlyBad = false), ::podNameMatches)
                    val b = bad(shown)
                    Text(if (b > 0) stringResource(R.string.cluster_pods_bad, shown.size, b) else stringResource(R.string.cluster_pods_n, shown.size), style = MaterialTheme.typography.bodyMedium)
                }
            }
            if ((row as? KubeRow.Ready)?.a?.insecure == true || (row as? KubeRow.Error)?.insecure == true) Text("⚠ " + stringResource(R.string.kube_insecure), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
        }
    }
}

/** Выбор файла kubeconfig; файл читает и сохраняет `MainViewModel`. */
@Composable
private fun rememberKubeconfigPicker(vm: MainViewModel, id: String): () -> Unit {
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { u -> u?.let { vm.importKubeconfig(id, it) } }
    return { pick.launch(arrayOf("*/*")) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ClusterScreen(vm: MainViewModel, id: String, onPod: (ns: String, pod: String) -> Unit, onEdit: () -> Unit, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    val label = s.clusters.firstOrNull { it.id == id }?.label ?: id
    val row = s.kubeRows[id] ?: KubeRow.Polling
    val import = rememberKubeconfigPicker(vm, id)
    val err = kubeError(row)
    // выбор подов помнится для каждого кластера
    val ready = row as? KubeRow.Ready
    var f by remember(id, ready != null) { mutableStateOf(effectiveFilter(vm.podFilter(id), ready?.a?.settingsNamespaces.orEmpty(), ready?.a?.namespaces.orEmpty())) }
    fun change(n: PodFilter) { f = n; vm.setPodFilter(id, n) }
    Scaffold(topBar = {
        TopAppBar(title = { Text(label) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } }, actions = {
            IconButton(onEdit) { Icon(Icons.Default.Settings, stringResource(R.string.cluster_settings)) }
        })
    }) { pad ->
        PullToRefreshBox(row is KubeRow.Polling, { vm.pollCluster(id) }, Modifier.padding(pad).fillMaxSize()) {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                s.clusters.firstOrNull { it.id == id }?.via?.takeIf { it.isNotEmpty() }?.let { item { Text(stringResource(R.string.kube_via, it), style = MaterialTheme.typography.bodySmall) } }
                if (err != null) item { Text(err, color = MaterialTheme.colorScheme.error) }
                if (row is KubeRow.NoConfig) item { Button(import) { Text(stringResource(R.string.kube_import)) } }
                // кнопки друг под другом во всю ширину: в строку длинные подписи не помещаются
                if (row is KubeRow.Error) item { Column(verticalArrangement = Arrangement.spacedBy(8.dp)) { OutlinedButton(onEdit, Modifier.fillMaxWidth()) { Text(stringResource(R.string.kube_change_via)) }; OutlinedButton(import, Modifier.fillMaxWidth()) { Text(stringResource(R.string.kube_replace)) } } }
                if ((row as? KubeRow.Ready)?.a?.insecure == true || (row as? KubeRow.Error)?.insecure == true) item { Text("⚠ " + stringResource(R.string.kube_insecure), color = MaterialTheme.colorScheme.error) }
                if (row is KubeRow.Ready) {
                    items(row.a.warnings) { Text("⚠ $it", style = MaterialTheme.typography.bodySmall) }
                    val all = row.a.namespaces
                    if (row.a.pods.isEmpty() && all.isEmpty()) item { Text(stringResource(R.string.kube_no_pods)) } else item(key = "filter") {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            NamespacePicker(all, f.namespaces, { change(f.copy(namespaces = null)) }) { change(toggleNamespace(f, all, it)) }
                            OutlinedTextField(f.query, { change(f.copy(query = it)) }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.pods_search)) }, singleLine = true)
                            FilterChip(f.onlyBad, { change(f.copy(onlyBad = !f.onlyBad)) }, { Text(stringResource(R.string.only_failing)) })
                        }
                    }
                    val shown = filterPods(row.a.pods, f, ::podNameMatches)
                    if (row.a.pods.isNotEmpty() && shown.isEmpty()) item { Text(stringResource(R.string.kube_no_pods)) }
                    shown.groupBy { it.ns }.forEach { (ns, pods) ->
                        item(key = "ns:$ns") {
                            LRow(Modifier.padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                                Dot(worstColor(pods))
                                Spacer(Modifier.width(8.dp))
                                val b = bad(pods)
                                Text(if (b > 0) "$ns — " + stringResource(R.string.cluster_pods_bad, pods.size, b) else "$ns — " + stringResource(R.string.cluster_pods_n, pods.size), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
                            }
                        }
                        items(pods, key = { "${it.ns}/${it.name}" }) { p ->
                            LRow(Modifier.fillMaxWidth().clickable { onPod(p.ns, p.name) }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                                Dot(healthColor(p.health))
                                Spacer(Modifier.width(12.dp))
                                Column(Modifier.weight(1f)) {
                                    Text(p.name, style = MaterialTheme.typography.bodyLarge)
                                    Text(p.status + (if (p.restarts > 0u) "  ↻${p.restarts}" else "") + " · ${p.age}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                            }
                            HorizontalDivider()
                        }
                    }
                }
            }
        }
    }
}

/** Выпадающий список пространств имён: поиск по мере ввода, галочки, «все». `selected == null` - все. */
@Composable
private fun NamespacePicker(all: List<String>, selected: Set<String>?, onAll: () -> Unit, onToggle: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    var find by remember { mutableStateOf("") }
    Box {
        OutlinedButton({ open = true }, Modifier.fillMaxWidth()) {
            Text(if (selected == null) stringResource(R.string.ns_all) else stringResource(R.string.ns_some, selected.count { it in all }, all.size))
        }
        DropdownMenu(open, { open = false; find = "" }) {
            OutlinedTextField(find, { find = it }, Modifier.padding(horizontal = 8.dp), label = { Text(stringResource(R.string.ns_search)) }, singleLine = true)
            DropdownMenuItem({ LRow(verticalAlignment = Alignment.CenterVertically) { Checkbox(selected == null, null); Text(stringResource(R.string.ns_all)) } }, onAll)
            all.filter { it.contains(find.trim(), ignoreCase = true) }.forEach { ns ->
                DropdownMenuItem({ LRow(verticalAlignment = Alignment.CenterVertically) { Checkbox(selected == null || ns in selected, null); Text(ns) } }, { onToggle(ns) })
            }
        }
    }
}

/** Под: состояние, консоль и файлы контейнера, журнал (последние 200 строк) и «перезапуск» (удаление пода) с подтверждением. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PodScreen(vm: MainViewModel, cluster: String, ns: String, name: String, onConsole: (container: String) -> Unit, onFiles: (container: String) -> Unit, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    val pod = (s.kubeRows[cluster] as? KubeRow.Ready)?.a?.pods?.firstOrNull { it.ns == ns && it.name == name }
    val scope = rememberCoroutineScope()
    val snack = remember { SnackbarHostState() }
    var container by remember(pod?.name) { mutableStateOf(pod?.containers?.firstOrNull().orEmpty()) }
    var menu by remember { mutableStateOf(false) }
    var log by remember { mutableStateOf<String?>(null) }
    var logError by remember { mutableStateOf<String?>(null) }
    var loading by remember { mutableStateOf(false) }
    var confirm by remember { mutableStateOf(false) }
    val restarted = stringResource(R.string.pod_restarted, name)
    fun loadLog() {
        if (loading || container.isEmpty()) return
        loading = true
        scope.launch {
            try {
                log = withContext(Dispatchers.IO) { vm.podLog(cluster, ns, name, container) }
                logError = null
            } catch (e: Exception) {
                logError = e.message ?: e.toString()
            }
            loading = false
        }
    }
    if (confirm) {
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text(stringResource(R.string.pod_restart_title, name)) },
            text = { Text(stringResource(R.string.pod_restart_text)) },
            confirmButton = {
                TextButton({
                    confirm = false
                    scope.launch {
                        try {
                            withContext(Dispatchers.IO) { vm.podDelete(cluster, ns, name, pod?.uid.orEmpty()) }
                            snack.showSnackbar(restarted)
                            onBack()
                        } catch (e: Exception) {
                            snack.showSnackbar(e.message ?: e.toString())
                        }
                    }
                }) { Text(stringResource(R.string.pod_restart_button), color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton({ confirm = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    Scaffold(snackbarHost = { SnackbarHost(snack) }, topBar = {
        TopAppBar(title = { Text(name) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
    }) { pad ->
        if (pod == null) {
            Text(stringResource(R.string.kube_no_pods), Modifier.padding(pad).padding(16.dp))
            return@Scaffold
        }
        Column(Modifier.padding(pad).padding(16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            LRow(verticalAlignment = Alignment.CenterVertically) {
                Dot(healthColor(pod.health))
                Spacer(Modifier.width(8.dp))
                Text(stringResource(R.string.pod_state, pod.status, pod.ready.toInt(), pod.total.toInt()), style = MaterialTheme.typography.titleMedium)
            }
            Text(stringResource(R.string.pod_restarts_age, pod.restarts.toInt(), pod.age))
            Text(stringResource(R.string.pod_node, pod.node.ifEmpty { "—" }))
            Text(stringResource(R.string.pod_containers, pod.containers.joinToString(", ").ifEmpty { "—" }))
            if (pod.containers.size > 1) {
                Box {
                    OutlinedButton({ menu = true }) { Text(container) }
                    DropdownMenu(menu, { menu = false }) {
                        pod.containers.forEach { c -> DropdownMenuItem({ Text(c) }, { menu = false; container = c; log = null; logError = null }) }
                    }
                }
            }
            LRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button({ onConsole(container) }, enabled = container.isNotEmpty()) { Text(stringResource(R.string.pod_console)) }
                OutlinedButton({ onFiles(container) }, enabled = container.isNotEmpty()) { Text(stringResource(R.string.pod_files)) }
            }
            Header(R.string.pod_logs)
            if (log == null && logError == null) {
                Button(::loadLog, enabled = !loading && container.isNotEmpty()) { Text(stringResource(R.string.pod_logs_show)) }
            } else {
                logError?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                log?.let { text ->
                    val scroll = rememberScrollState()
                    LaunchedEffect(text) { scroll.scrollTo(scroll.maxValue) }
                    Box(Modifier.fillMaxWidth().height(360.dp).border(1.dp, MaterialTheme.colorScheme.outline).verticalScroll(scroll).padding(8.dp)) {
                        Text(text, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                    }
                }
                OutlinedButton(::loadLog, enabled = !loading) { Text(stringResource(R.string.pod_refresh)) }
            }
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            Button({ confirm = true }) { Text(stringResource(R.string.pod_restart)) }
        }
    }
}

/** Настройки кластера: название, контекст (текстом или из контекстов kubeconfig), машина входа. Сохранение опрашивает кластер заново. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ClusterEditScreen(vm: MainViewModel, id: String, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    val start = remember(id) { vm.clusterEdit(id) }
    var label by remember(id) { mutableStateOf(start.label) }
    var context by remember(id) { mutableStateOf(start.context) }
    var via by remember(id) { mutableStateOf(start.via) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var contexts by remember(id) { mutableStateOf(emptyList<String>()) }
    LaunchedEffect(id) { contexts = withContext(Dispatchers.IO) { vm.kubeContexts(id) } }
    val direct = stringResource(R.string.jump_direct)
    Scaffold(topBar = {
        TopAppBar(title = { Text(stringResource(R.string.cluster_settings)) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
    }) { pad ->
        Column(Modifier.padding(pad).fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(label, { label = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_label)) }, singleLine = true)
            OutlinedTextField(context, { context = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_context)) }, singleLine = true)
            if (contexts.isNotEmpty()) Pick(stringResource(R.string.kube_choose_context), context.ifEmpty { "—" }, listOf("" to "—") + contexts.map { it to it }) { context = it }
            Pick(stringResource(R.string.f_jump), via.ifEmpty { direct }, listOf("" to direct) + s.machines.map { it.id to it.id }) { via = it }
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            Button({
                error = vm.saveCluster(id, ClusterEdit(id, label, context, via))
                if (error == null) onBack()
            }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.save)) }
        }
    }
}

/** Кластер в «Настройках»: состояние файла, замена, удаление, смена контекста. */
@Composable
fun ClusterSettingsRow(vm: MainViewModel, c: ClusterInfo, row: KubeRow?, onEdit: () -> Unit) {
    val import = rememberKubeconfigPicker(vm, c.id)
    var remove by remember { mutableStateOf(false) }
    val has = row != null && row !is KubeRow.NoConfig || vm.hasKubeconfig(c.id)
    if (remove) {
        AlertDialog(
            onDismissRequest = { remove = false },
            title = { Text(stringResource(R.string.kube_remove_title, c.label)) },
            text = { Text(stringResource(R.string.kube_remove_text)) },
            confirmButton = { TextButton({ remove = false; vm.removeKubeconfig(c.id) }) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ remove = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    Column {
        Text(c.label, style = MaterialTheme.typography.titleSmall)
        if (c.via.isNotEmpty()) Text(stringResource(R.string.kube_via, c.via), style = MaterialTheme.typography.bodySmall)
        if ((row as? KubeRow.Ready)?.a?.insecure == true || (row as? KubeRow.Error)?.insecure == true) Text("⚠ " + stringResource(R.string.kube_insecure), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
        Text(stringResource(if (has) R.string.kube_imported else R.string.kube_no_file), style = MaterialTheme.typography.bodySmall)
        // кнопки переносятся на следующую строку, если не помещаются
        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            TextButton(onEdit) { Text(stringResource(R.string.cluster_settings)) }
            TextButton(import) { Text(stringResource(if (has) R.string.kube_replace else R.string.kube_import)) }
            if (has) TextButton({ remove = true }) { Text(stringResource(R.string.kube_remove), color = MaterialTheme.colorScheme.error) }
        }
        if (has && c.context.isEmpty()) TextButton({ vm.pickContext(c.id) }) { Text(stringResource(R.string.kube_change_context)) }
    }
}

/** Вопрос «какой контекст»: kubeconfig с несколькими контекстами, а в настройках контекст не назван. */
@Composable
fun KubeContextDialog(vm: MainViewModel) {
    val s by vm.state.collectAsState()
    val p = s.kubePick ?: return
    AlertDialog(
        onDismissRequest = { vm.chooseContext(null) },
        title = { Text(stringResource(R.string.kube_choose_context)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                if (p.via.isNotEmpty()) Text(stringResource(R.string.kube_via, p.via), style = MaterialTheme.typography.bodySmall)
                p.contexts.forEach { TextButton({ vm.chooseContext(it) }) { Text(if (it in p.insecure) "⚠ $it" else it) } }
                if (p.insecure.isNotEmpty()) Text("⚠ " + stringResource(R.string.kube_insecure), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {},
        dismissButton = { TextButton({ vm.chooseContext(null) }) { Text(stringResource(R.string.cancel)) } },
    )
}
