package solutions.sultanov.trc

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.background
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import uniffi.trc_core.PollResult

private val Green = Color(0xFF2E9E4F)

/** Кнопки импорта (системный выбор файла) и диалог фразы-пароля; общие для «Машин» и «Настроек». */
@Composable
private fun ImportHost(vm: MainViewModel, content: @Composable (importSettings: () -> Unit, importKey: () -> Unit) -> Unit) {
    var keyUri by remember { mutableStateOf<Uri?>(null) }
    val pickSettings = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { u -> u?.let { vm.importSettings(it) } }
    val pickKey = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { keyUri = it }
    content({ pickSettings.launch(arrayOf("*/*")) }, { pickKey.launch(arrayOf("*/*")) })
    keyUri?.let { uri ->
        var pass by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { keyUri = null },
            title = { Text(stringResource(R.string.pass_title)) },
            text = {
                OutlinedTextField(
                    pass, { pass = it }, singleLine = true, label = { Text(stringResource(R.string.pass_hint)) },
                    visualTransformation = PasswordVisualTransformation(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                )
            },
            confirmButton = { TextButton({ vm.importKey(uri, pass.ifEmpty { null }); keyUri = null }) { Text(stringResource(R.string.save)) } },
            dismissButton = { TextButton({ keyUri = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MachinesScreen(vm: MainViewModel, onOpen: (String) -> Unit, onSettings: () -> Unit) {
    val s by vm.state.collectAsState()
    var menu by remember { mutableStateOf(false) }
    ImportHost(vm) { importSettings, importKey ->
        Scaffold(topBar = {
            TopAppBar(title = { Text(stringResource(R.string.app_label)) }, actions = {
                IconButton({ menu = true }) { Icon(Icons.Default.MoreVert, stringResource(R.string.menu)) }
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem({ Text(stringResource(R.string.settings)) }, { menu = false; onSettings() })
                }
            })
        }) { pad ->
            PullToRefreshBox(s.rows.values.any { it is Row.Polling }, { vm.refreshAll() }, Modifier.padding(pad).fillMaxSize()) {
                LazyColumn(Modifier.fillMaxSize()) {
                    if (s.problems.isNotEmpty()) item { Problems(s.problems) }
                    when {
                        s.settings == null || s.machines.isEmpty() ->
                            item { Empty(stringResource(if (s.settings == null) R.string.empty_settings else R.string.empty_machines), R.string.import_settings, importSettings) }
                        !s.hasKey -> item { Empty(stringResource(R.string.empty_key), R.string.import_key, importKey) }
                        else -> items(s.machines, key = { it.id }) { m ->
                            MachineRow(m.label, s.rows[m.id] ?: Row.Polling) { onOpen(m.id) }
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
private fun Problems(problems: List<String>) {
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
private fun MachineRow(label: String, row: Row, onClick: () -> Unit) {
    val err = rowError(row)
    val dot = when {
        err != null -> MaterialTheme.colorScheme.error
        row is Row.Online -> Green
        else -> MaterialTheme.colorScheme.outline
    }
    LRow(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(12.dp).background(dot, CircleShape))
        Spacer(Modifier.width(16.dp))
        Column {
            Text(label, style = MaterialTheme.typography.titleMedium)
            when {
                err != null -> Text(err, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
                row is Row.Online -> Text(listOf(row.r.hostName, row.r.os).filter { it.isNotBlank() }.joinToString(" · "), style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MachineScreen(vm: MainViewModel, id: String, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    val label = s.machines.firstOrNull { it.id == id }?.label ?: id
    val row = s.rows[id] ?: Row.Polling
    Scaffold(topBar = {
        TopAppBar(title = { Text(label) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
    }) { pad ->
        val err = rowError(row)
        PullToRefreshBox(row is Row.Polling, { vm.poll(id) }, Modifier.padding(pad).fillMaxSize()) {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (err != null) item { Text(err, color = MaterialTheme.colorScheme.error) }
                if (row is Row.Online) details(row.r)
            }
        }
    }
}

private fun fmtUptime(sec: ULong): String {
    val d = sec / 86400UL; val h = sec % 86400UL / 3600UL; val m = sec % 3600UL / 60UL
    return if (d > 0UL) "${d}d ${h}h" else if (h > 0UL) "${h}h ${m}m" else "${m}m"
}

private fun androidx.compose.foundation.lazy.LazyListScope.details(r: PollResult) {
    item { Header(R.string.sec_system) }
    item { Fact(R.string.f_host, r.hostName) }
    item { Fact(R.string.f_os, r.os) }
    r.uptimeS?.let { item { Fact(R.string.f_uptime, fmtUptime(it)) } }
    if (r.cpus > 0u) item { Fact(R.string.f_cpus, r.cpus.toString()) }
    if (r.hasLoad) item { Fact(R.string.f_load, "%.2f".format(r.load1)) }
    if (r.memGb > 0) item { Fact(R.string.f_memory, "%.1f / %.1f GB".format(r.memGb - r.memFreeGb, r.memGb)) }
    if (r.diskGb > 0) item { Fact(R.string.f_disk, "%.1f / %.1f GB".format(r.diskGb - r.diskFreeGb, r.diskGb)) }
    if (r.services.isNotEmpty()) {
        item { Header(R.string.sec_services) }
        items(r.services) { Fact(it.name, svcState(it.state)) }
    }
    if (r.containers.isNotEmpty()) {
        item { Header(R.string.sec_containers) }
        items(r.containers) { Fact(it.name, it.state) }
    }
}

@Composable
private fun svcState(s: String) = when (s) {
    "on" -> stringResource(R.string.svc_on)
    "starting" -> stringResource(R.string.svc_starting)
    "off" -> stringResource(R.string.svc_off)
    else -> s
}

@Composable
private fun Header(res: Int) = Text(stringResource(res), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(top = 16.dp, bottom = 4.dp))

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
fun SettingsScreen(vm: MainViewModel, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    ImportHost(vm) { importSettings, importKey ->
        Scaffold(topBar = {
            TopAppBar(title = { Text(stringResource(R.string.settings)) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
        }) { pad ->
            LazyColumn(Modifier.padding(pad).fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                item { Button(importSettings) { Text(stringResource(R.string.import_settings_file)) } }
                item { Text(stringResource(if (s.settings == null) R.string.settings_none else R.string.settings_loaded, s.machines.size), style = MaterialTheme.typography.bodySmall) }
                item { Button(importKey) { Text(stringResource(R.string.import_key)) } }
                item { Text(stringResource(if (s.hasKey) R.string.key_saved else R.string.key_none), style = MaterialTheme.typography.bodySmall) }
                item { Text(stringResource(R.string.key_hint), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                item { Header(R.string.trusted_hosts) }
                if (s.fingerprints.isEmpty()) item { Text(stringResource(R.string.trusted_none), style = MaterialTheme.typography.bodySmall) }
                items(s.fingerprints.toList().sortedBy { it.first }) { (k, fp) ->
                    LRow(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(k)
                            Text(fp, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        IconButton({ vm.forget(k) }) { Icon(Icons.Default.Delete, stringResource(R.string.delete)) }
                    }
                }
                item { Header(R.string.language) }
                item { Text(stringResource(R.string.language_hint), style = MaterialTheme.typography.bodySmall) }
            }
        }
    }
}

/** Очередь вопросов о ключах хостов: по одному диалогу. Доверие только кнопкой, закрытие = отказ. */
@Composable
fun TrustDialogs(vm: MainViewModel) {
    val s by vm.state.collectAsState()
    val p = s.prompts.firstOrNull() ?: return
    var confirm by remember(p.key) { mutableStateOf(false) }
    val danger = MaterialTheme.colorScheme.error
    if (p.expected == null) {
        AlertDialog(
            onDismissRequest = vm::dismissPrompt,
            title = { Text(stringResource(R.string.trust_title)) },
            text = { Text(stringResource(R.string.trust_text, p.host, p.fingerprint)) },
            confirmButton = { TextButton({ vm.trust(p) }) { Text(stringResource(R.string.trust)) } },
            dismissButton = { TextButton(vm::dismissPrompt) { Text(stringResource(R.string.cancel)) } },
        )
    } else if (!confirm) {
        AlertDialog(
            onDismissRequest = vm::dismissPrompt,
            title = { Text(stringResource(R.string.changed_title), color = danger) },
            text = { Text(stringResource(R.string.changed_text, p.host, p.expected, p.fingerprint)) },
            confirmButton = { TextButton({ confirm = true }) { Text(stringResource(R.string.replace_key), color = danger) } },
            dismissButton = { TextButton(vm::dismissPrompt) { Text(stringResource(R.string.cancel)) } },
        )
    } else {
        AlertDialog(
            onDismissRequest = vm::dismissPrompt,
            title = { Text(stringResource(R.string.replace_confirm_title), color = danger) },
            text = { Text(stringResource(R.string.replace_confirm_text, p.host)) },
            confirmButton = { TextButton({ vm.trust(p) }) { Text(stringResource(R.string.replace_yes), color = danger) } },
            dismissButton = { TextButton(vm::dismissPrompt) { Text(stringResource(R.string.cancel)) } },
        )
    }
}
