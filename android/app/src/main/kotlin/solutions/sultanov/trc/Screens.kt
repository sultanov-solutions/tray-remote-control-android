package solutions.sultanov.trc

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row as LRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.OutlinedTextField
import androidx.compose.foundation.background
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Switch
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.text.font.FontFamily
import kotlinx.coroutines.launch
import uniffi.trc_core.ContainerOp
import uniffi.trc_core.MachineActions
import uniffi.trc_core.PollResult

private val Green = Color(0xFF2E9E4F)

/** Кнопка импорта настроек (системный выбор файла); общая для «Машин» и «Настроек». */
@Composable
private fun ImportHost(vm: MainViewModel, onPreview: () -> Unit, content: @Composable (importSettings: () -> Unit) -> Unit) {
    val pickSettings = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { u -> u?.let { vm.importSettings(it, onPreview) } }
    content { pickSettings.launch(arrayOf("*/*")) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MachinesScreen(vm: MainViewModel, onOpen: (String) -> Unit, onCluster: (String) -> Unit, onEdit: (String?) -> Unit, onSettings: () -> Unit, onKeys: () -> Unit, onPreview: () -> Unit) {
    val s by vm.state.collectAsState()
    var menu by remember { mutableStateOf(false) }
    ImportHost(vm, onPreview) { importSettings ->
        Scaffold(floatingActionButton = {
            FloatingActionButton({ onEdit(null) }) { Icon(Icons.Default.Add, stringResource(R.string.add_machine)) }
        }, topBar = {
            TopAppBar(title = { Text(stringResource(R.string.app_label)) }, actions = {
                IconButton({ menu = true }) { Icon(Icons.Default.MoreVert, stringResource(R.string.menu)) }
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem({ Text(stringResource(R.string.settings)) }, { menu = false; onSettings() })
                }
            })
        }) { pad ->
            PullToRefreshBox(s.rows.values.any { it is Row.Polling } || s.kubeRows.values.any { it is KubeRow.Polling }, { vm.refreshAll() }, Modifier.padding(pad).fillMaxSize()) {
                LazyColumn(Modifier.fillMaxSize()) {
                    item { UpdateBanner(vm) }
                    if (s.problems.isNotEmpty()) item { Problems(s.problems) }
                    when {
                        s.settings == null || s.machines.isEmpty() ->
                            item { Empty(stringResource(if (s.settings == null) R.string.empty_settings else R.string.empty_machines), R.string.import_settings, importSettings) }
                        s.keys.isEmpty() -> item { Empty(stringResource(R.string.empty_key), R.string.open_keys, onKeys) }
                        else -> {
                            // без группы - сверху без заголовка, затем группы в порядке первого появления в файле
                            val byGroup = s.machines.groupBy { it.group }
                            (listOf("") + byGroup.keys.filter { it.isNotEmpty() }).forEach { g ->
                                val ms = byGroup[g] ?: return@forEach
                                if (g.isNotEmpty()) item(key = "g:$g") { Text(g, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp)) }
                                items(ms, key = { it.id }) { m ->
                                    MachineRow(m.label, m.prod, s.rows[m.id] ?: Row.Polling, { onEdit(m.id) }) { onOpen(m.id) }
                                    HorizontalDivider()
                                }
                            }
                        }
                    }
                    if (s.clusters.isNotEmpty()) {
                        item { Header(R.string.clusters, Modifier.padding(horizontal = 16.dp)) }
                        items(s.clusters, key = { "k:" + it.id }) { c ->
                            ClusterRow(c, s.kubeRows[c.id], vm.podFilter(c.id)) { onCluster(c.id) }
                            HorizontalDivider()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Empty(text: String, button: Int, onClick: () -> Unit) = Column(Modifier.fillMaxWidth().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
    Text(text)
    Button(onClick) { Text(stringResource(button)) }
}

/** Замечания из parse_settings: свёрнутая карточка (как строки ⚠ в трее). */
@Composable
internal fun Problems(problems: List<String>) {
    var open by remember { mutableStateOf(false) }
    Card(Modifier.fillMaxWidth().padding(12.dp).clickable { open = !open }) {
        Column(Modifier.padding(12.dp)) {
            Text("⚠ " + stringResource(R.string.problems, problems.size), style = MaterialTheme.typography.titleSmall)
            if (open) problems.forEach { Text(it, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(top = 4.dp)) }
        }
    }
}

@Composable
private fun rowError(row: Row): String? = when (row) {
    is Row.Error -> row.text
    is Row.Untrusted -> stringResource(if (row.changed) R.string.err_key_changed else R.string.err_not_trusted)
    else -> null
}

@Composable
@OptIn(ExperimentalFoundationApi::class)
private fun MachineRow(label: String, prod: Boolean, row: Row, onLong: () -> Unit, onClick: () -> Unit) {
    val err = rowError(row)
    val dot = when {
        err != null -> MaterialTheme.colorScheme.error
        row is Row.Online -> Green
        else -> MaterialTheme.colorScheme.outline
    }
    LRow(Modifier.fillMaxWidth().combinedClickable(onLongClick = onLong, onClick = onClick).padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(12.dp).background(dot, CircleShape))
        Spacer(Modifier.width(16.dp))
        Column {
            LRow(verticalAlignment = Alignment.CenterVertically) {
                Text(label, style = MaterialTheme.typography.titleMedium)
                if (prod) ProdBadge()
            }
            when {
                err != null -> Text(err, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
                row is Row.Online -> Text(listOf(row.r.hostName, row.r.os).filter { it.isNotBlank() }.joinToString(" · "), style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
}

/** Красная метка боевой машины. */
@Composable
internal fun ProdBadge() = Text(stringResource(R.string.prod_badge), color = Color.White, style = MaterialTheme.typography.labelSmall, modifier = Modifier.padding(start = 8.dp).background(MaterialTheme.colorScheme.error, RoundedCornerShape(4.dp)).padding(horizontal = 6.dp, vertical = 2.dp))

/** Подтверждение. `prod` - подпись боевой машины (null - обычная): тогда сверху красное «PRODUCTION» и кнопка работает, только когда набрано имя машины или её первое слово. */
@Composable
internal fun ConfirmDialog(title: String, text: String, button: String, danger: Boolean, prod: String?, onOk: () -> Unit, onCancel: () -> Unit) {
    var typed by remember { mutableStateOf("") }
    val t = typed.trim()
    val match = prod == null || t.isNotEmpty() && (t.equals(prod.trim(), true) || t.equals(prod.trim().substringBefore(' '), true))
    AlertDialog(
        onDismissRequest = onCancel,
        title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (prod != null) Text(stringResource(R.string.prod_warning, prod), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.titleSmall)
                Text(text)
                if (prod != null) OutlinedTextField(typed, { typed = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.prod_type, prod.trim().substringBefore(' '))) }, singleLine = true)
            }
        },
        confirmButton = { TextButton(onOk, enabled = match) { Text(button, color = if (danger || prod != null) MaterialTheme.colorScheme.error else Color.Unspecified) } },
        dismissButton = { TextButton(onCancel) { Text(stringResource(R.string.cancel)) } },
    )
}

/** Вопрос перед действием: заголовок, текст, подпись кнопки; `danger` красит кнопку. */
private class Ask(val title: String, val text: String, val button: String, val danger: Boolean = false, val onOk: () -> Unit)

/** Что экран умеет делать на машине; всё идёт через `MainViewModel`, пока на машине занято другое - кнопки отключены. */
private class Acts(val busy: String?, val prod: Boolean, val ask: (Ask) -> Unit, val service: (String, Boolean) -> Unit, val terminal: (kind: String, arg: String) -> Unit, val container: (String, ContainerOp) -> Unit, val files: (container: String) -> Unit)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MachineScreen(vm: MainViewModel, id: String, onEdit: () -> Unit, onTerminal: (kind: String, arg: String) -> Unit, onFiles: (container: String) -> Unit, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    val info = s.machines.firstOrNull { it.id == id }
    val label = info?.label ?: id
    val prod = info?.prod == true
    val row = s.rows[id] ?: Row.Polling
    val snack = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    var ask by remember { mutableStateOf<Ask?>(null) }
    var output by remember { mutableStateOf<Notice?>(null) }
    val outputLabel = stringResource(R.string.output)
    // снэкбар живёт в своей корутине: сброс `notice` не должен его гасить
    LaunchedEffect(s.notice) {
        val n = s.notice?.takeIf { it.machine == id } ?: return@LaunchedEffect
        vm.clearNotice()
        scope.launch { if (snack.showSnackbar(n.text, outputLabel.takeIf { n.output.isNotBlank() }, duration = SnackbarDuration.Long) == SnackbarResult.ActionPerformed) output = n }
    }
    ask?.let { a ->
        ConfirmDialog(a.title, a.text, a.button, a.danger, label.takeIf { prod }, { ask = null; a.onOk() }) { ask = null }
    }
    output?.let { n ->
        AlertDialog(
            onDismissRequest = { output = null },
            title = { Text(outputLabel) },
            text = { Text(n.output, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, modifier = Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { TextButton({ output = null }) { Text(stringResource(R.string.close)) } },
        )
    }
    Scaffold(snackbarHost = { SnackbarHost(snack) }, topBar = {
        TopAppBar(title = { LRow(verticalAlignment = Alignment.CenterVertically) { Text(label); if (prod) ProdBadge() } }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } }, actions = {
            IconButton(onEdit) { Icon(Icons.Default.Settings, stringResource(R.string.machine_settings)) }
        })
    }) { pad ->
        val err = rowError(row)
        val machineActions = remember(s.settings, id) { vm.actionsOf(id) }
        val acts = Acts(s.busy[id], prod, { ask = it }, { svc, on -> vm.setService(id, svc, on) }, onTerminal, { name, op -> vm.containerOp(id, name, op) }, onFiles)
        PullToRefreshBox(row is Row.Polling, { vm.poll(id) }, Modifier.padding(pad).fillMaxSize()) {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (err != null) item { Text(err, color = MaterialTheme.colorScheme.error) }
                if (row is Row.Online) details(row.r, machineActions, label, acts)
            }
        }
    }
}

private fun fmtUptime(sec: ULong): String {
    val d = sec / 86400UL; val h = sec % 86400UL / 3600UL; val m = sec % 3600UL / 60UL
    return if (d > 0UL) "${d}d ${h}h" else if (h > 0UL) "${h}h ${m}m" else "${m}m"
}

private fun androidx.compose.foundation.lazy.LazyListScope.details(r: PollResult, a: MachineActions, machine: String, acts: Acts) {
    item { Button({ acts.terminal("shell", "") }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.terminal)) } }
    item { Button({ acts.files("") }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.files)) } }
    item { Header(R.string.sec_system) }
    item { Fact(R.string.f_host, r.hostName) }
    if (r.connIp.isNotBlank()) item { Fact(R.string.f_conn_ip, r.connIp) }
    item { Fact(R.string.f_os, r.os) }
    r.uptimeS?.let { item { Fact(R.string.f_uptime, fmtUptime(it)) } }
    if (r.cpus > 0u) item { Fact(R.string.f_cpus, r.cpus.toString()) }
    if (r.hasLoad) item { Fact(R.string.f_load, "%.2f".format(r.load1)) }
    if (r.memGb > 0) item { Fact(R.string.f_memory, "%.1f / %.1f GB".format(r.memGb - r.memFreeGb, r.memGb)) }
    if (r.diskGb > 0) item { Fact(R.string.f_disk, "%.1f / %.1f GB".format(r.diskGb - r.diskFreeGb, r.diskGb)) }
    if (r.services.isNotEmpty()) {
        item { Header(R.string.sec_services) }
        items(r.services) { svc ->
            val on = svc.state != "off"
            val iface = a.services.firstOrNull { it.id == svc.id }?.iface.orEmpty()
            val lockout = iface.isNotEmpty() && iface == r.viaIface
            val title = stringResource(R.string.svc_off_title, svc.name)
            val text = if (lockout) stringResource(R.string.svc_off_lockout_text, machine, iface) else stringResource(R.string.svc_off_text)
            val off = stringResource(R.string.turn_off)
            val onTitle = stringResource(R.string.svc_on_title, svc.name)
            val onText = stringResource(R.string.svc_on_text)
            val turnOn = stringResource(R.string.turn_on)
            ActionRow(svc.name, svcState(svc.state), acts.busy == "svc:${svc.id}") {
                Switch(on, { want ->
                    // подтверждение при выключении, как в трее; включение - только на боевой машине
                    if (want) { if (acts.prod) acts.ask(Ask(onTitle, onText, turnOn) { acts.service(svc.id, true) }) else acts.service(svc.id, true) } else acts.ask(Ask(title, text, off, lockout) { acts.service(svc.id, false) })
                }, enabled = acts.busy == null)
            }
        }
    }
    if (a.commands.isNotEmpty()) {
        item { Header(R.string.sec_commands) }
        items(a.commands) { c ->
            val title = stringResource(R.string.run_title, c.label)
            val text = stringResource(R.string.run_text, machine, c.run)
            val run = stringResource(R.string.run)
            ActionRow(c.label, c.run, false) {
                Button({ acts.ask(Ask(title, text, run) { acts.terminal("cmd", c.id) }) }) { Text(run) }
            }
        }
    }
    if (r.containers.isNotEmpty()) {
        item { Header(R.string.sec_containers) }
        items(r.containers) { c ->
            var menu by remember { mutableStateOf(false) }
            val stopText = stringResource(R.string.ctr_stop_text, c.name, machine)
            val restartText = stringResource(R.string.ctr_restart_text, c.name, machine)
            val (start, stop, restart) = Triple(stringResource(R.string.ctr_start), stringResource(R.string.ctr_stop), stringResource(R.string.ctr_restart))
            val console = stringResource(R.string.ctr_console)
            val files = stringResource(R.string.files)
            val startText = stringResource(R.string.ctr_start_text, c.name, machine)
            val free = acts.busy == null
            ActionRow(c.name, c.state, acts.busy == "ctr:${c.id}") {
                IconButton({ menu = true }, enabled = free) { Icon(Icons.Default.MoreVert, stringResource(R.string.ctr_actions)) }
                DropdownMenu(menu, { menu = false }) {
                    // доступность пунктов как в трее
                    DropdownMenuItem({ Text(console) }, { menu = false; acts.terminal("console", c.id) }, enabled = c.state == "running")
                    DropdownMenuItem({ Text(files) }, { menu = false; acts.files(c.id) })
                    DropdownMenuItem({ Text(start) }, { menu = false; if (acts.prod) acts.ask(Ask(start, startText, start) { acts.container(c.id, ContainerOp.START) }) else acts.container(c.id, ContainerOp.START) }, enabled = c.state != "running")
                    DropdownMenuItem({ Text(stop) }, { menu = false; acts.ask(Ask(stop, stopText, stop) { acts.container(c.id, ContainerOp.STOP) }) }, enabled = c.state != "exited" && c.state != "created")
                    DropdownMenuItem({ Text(restart) }, { menu = false; acts.ask(Ask(restart, restartText, restart) { acts.container(c.id, ContainerOp.RESTART) }) }, enabled = c.state == "running")
                }
            }
        }
    }
}

/** Строка действия: название и пояснение слева, справа элемент управления или кружок, пока действие идёт. */
@Composable
private fun ActionRow(name: String, note: String, working: Boolean, control: @Composable () -> Unit) = LRow(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
    Column(Modifier.weight(1f)) {
        Text(name)
        Text(note, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    if (working) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp) else control()
}

@Composable
private fun svcState(s: String) = when (s) {
    "on" -> stringResource(R.string.svc_on)
    "starting" -> stringResource(R.string.svc_starting)
    "off" -> stringResource(R.string.svc_off)
    else -> s
}

@Composable
internal fun Header(res: Int, modifier: Modifier = Modifier) = Text(stringResource(res), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary, modifier = modifier.padding(top = 16.dp, bottom = 4.dp))

@Composable
private fun Fact(res: Int, value: String) = Fact(stringResource(res), value)

@Composable
private fun Fact(name: String, value: String) = LRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
    Text(name, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Spacer(Modifier.width(16.dp))
    Text(value)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(vm: MainViewModel, onCluster: (String) -> Unit, onKeys: () -> Unit, onLicenses: () -> Unit, onPair: () -> Unit, onPreview: () -> Unit, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    val lockOn by vm.lockOn.collectAsState()
    var forgetKey by remember { mutableStateOf<String?>(null) }
    forgetKey?.let { k ->
        AlertDialog(
            onDismissRequest = { forgetKey = null },
            title = { Text(stringResource(R.string.forget_title)) },
            text = { Text(stringResource(R.string.forget_text, routeOf(k).let { (t, v) -> if (v == null) t else stringResource(R.string.trusted_via, t, v) })) },
            confirmButton = { TextButton({ vm.forget(k); forgetKey = null }) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ forgetKey = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    ImportHost(vm, onPreview) { importSettings ->
        Scaffold(topBar = {
            TopAppBar(title = { Text(stringResource(R.string.settings)) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
        }) { pad ->
            LazyColumn(Modifier.padding(pad).fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                item { Button(importSettings) { Text(stringResource(R.string.import_settings_file)) } }
                item { Button(onPair) { Text(stringResource(R.string.import_computer)) } }
                item { Text(stringResource(if (s.settings == null) R.string.settings_none else R.string.settings_loaded, s.machines.size), style = MaterialTheme.typography.bodySmall) }
                item { Button(onKeys) { Text(stringResource(R.string.keys)) } }
                item { Text(stringResource(R.string.keys_count, s.keys.size), style = MaterialTheme.typography.bodySmall) }
                if (s.clusters.isNotEmpty()) {
                    item { Header(R.string.clusters) }
                    items(s.clusters, key = { "k:" + it.id }) { c -> ClusterSettingsRow(vm, c, s.kubeRows[c.id]) { onCluster(c.id) } }
                }
                item { Header(R.string.lock_setting) }
                item {
                    if (!vm.deviceSecure) Text(stringResource(R.string.lock_no_screen_lock), style = MaterialTheme.typography.bodySmall)
                    else LRow(verticalAlignment = Alignment.CenterVertically) {
                        Text(stringResource(R.string.lock_setting_hint), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
                        // выключить можно только после успешного запроса
                        Switch(lockOn, { on -> if (on) vm.setLock(true) else vm.confirm { ok -> if (ok) vm.setLock(false) } })
                    }
                }
                item { Header(R.string.trusted_hosts) }
                if (s.fingerprints.isEmpty()) item { Text(stringResource(R.string.trusted_none), style = MaterialTheme.typography.bodySmall) }
                items(s.fingerprints.toList().sortedBy { it.first }) { (k, fp) ->
                    LRow(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            val (target, via) = routeOf(k)
                            Text(if (via == null) target else stringResource(R.string.trusted_via, target, via))
                            Text(fp, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        IconButton({ forgetKey = k }) { Icon(Icons.Default.Delete, stringResource(R.string.delete)) }
                    }
                }
                item { Header(R.string.language) }
                item { Text(stringResource(R.string.language_hint), style = MaterialTheme.typography.bodySmall) }
                item { Header(R.string.update_title) }
                item { Text(stringResource(R.string.update_current, BuildConfig.VERSION_NAME), style = MaterialTheme.typography.bodySmall) }
                item { UpdateBanner(vm) }
                item {
                    val u by vm.update.collectAsState()
                    Button({ vm.checkUpdate(true) }, enabled = !u.busy) { Text(stringResource(R.string.update_check)) }
                    u.message?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
                }
                item { TextButton(onLicenses) { Text(stringResource(R.string.licenses)) } }
            }
        }
    }
}

/** Плашка «Доступна версия X» и окно с описанием перед установкой. */
@Composable
internal fun UpdateBanner(vm: MainViewModel) {
    val u by vm.update.collectAsState()
    val f = u.found ?: return
    LRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(stringResource(R.string.update_available, f.version), Modifier.weight(1f))
        TextButton({ vm.showUpdate(true) }, enabled = !u.busy) { Text(stringResource(R.string.update_action)) }
    }
    if (u.dialog) AlertDialog(
        onDismissRequest = { vm.showUpdate(false) },
        title = { Text(stringResource(R.string.update_available, f.version)) },
        text = { Text(f.notes.ifEmpty { "-" }, Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = { TextButton({ vm.installUpdate() }) { Text(stringResource(R.string.update_install)) } },
        dismissButton = { TextButton({ vm.showUpdate(false) }) { Text(stringResource(R.string.cancel)) } },
    )
}

/** Лицензии сторонних компонентов: текст THIRD_PARTY.md из assets. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LicensesScreen(onBack: () -> Unit) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val text = remember { ctx.assets.open("THIRD_PARTY.md").bufferedReader().use { it.readText() } }
    Scaffold(topBar = {
        TopAppBar(title = { Text(stringResource(R.string.licenses)) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
    }) { pad ->
        Text(text, Modifier.padding(pad).padding(16.dp).verticalScroll(androidx.compose.foundation.rememberScrollState()), style = MaterialTheme.typography.bodySmall)
    }
}

/** Очередь вопросов о ключах хостов: по одному диалогу. Доверие только кнопкой, закрытие = отказ; изменённый ключ принять нельзя. */
@Composable
fun TrustDialogs(vm: MainViewModel) {
    val s by vm.state.collectAsState()
    val p = s.prompts.firstOrNull() ?: return
    val danger = MaterialTheme.colorScheme.error
    val (target, via) = routeOf(p.key)
    val route = if (via == null) target else stringResource(R.string.trusted_via, target, via)
    val role = stringResource(if (p.jump) R.string.role_jump else R.string.role_target)
    if (p.expected == null) {
        AlertDialog(
            onDismissRequest = vm::dismissPrompt,
            title = { Text(stringResource(R.string.trust_title)) },
            text = { Text(stringResource(R.string.trust_text, p.label, role, route, p.fingerprint)) },
            confirmButton = { TextButton({ vm.trust(p) }) { Text(stringResource(R.string.trust)) } },
            dismissButton = { TextButton(vm::dismissPrompt) { Text(stringResource(R.string.cancel)) } },
        )
    } else {
        AlertDialog(
            onDismissRequest = vm::dismissPrompt,
            title = { Text(stringResource(R.string.changed_title), color = danger) },
            text = { Text(stringResource(R.string.changed_text, p.label, role, route, p.expected, p.fingerprint)) },
            confirmButton = { TextButton(vm::dismissPrompt) { Text(stringResource(R.string.ok)) } },
        )
    }
}
