package solutions.sultanov.trc

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row as LRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.Switch
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import org.json.JSONObject
import uniffi.trc_core.MachineEdit

/** Что у машины в настройках и редактируется только на компьютере: службы, команды, Docker. */
private fun readOnlyParts(settings: String?, id: String): Triple<List<String>, List<String>, Boolean> = runCatching {
    val m = JSONObject(settings ?: "").getJSONObject("machines").getJSONObject(id)
    fun names(k: String) = m.optJSONObject(k)?.let { o -> o.keys().asSequence().map { n -> o.optJSONObject(n)?.optString("label")?.ifEmpty { null } ?: n }.toList() } ?: emptyList()
    Triple(names("services"), names("commands"), m.optBoolean("docker"))
}.getOrDefault(Triple(emptyList(), emptyList(), false))

/** Выпадающий список: `options` - пары (значение, подпись). */
@Composable
internal fun Pick(label: String, shown: String, options: List<Pair<String, String>>, onPick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Column {
        Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        OutlinedButton({ open = true }, Modifier.fillMaxWidth()) { Text(shown) }
        DropdownMenu(open, { open = false }) {
            options.forEach { (v, t) -> DropdownMenuItem({ Text(t) }, { open = false; onPick(v) }) }
        }
    }
}

/** Настройки машины телефона: `id` = null - новая машина. Сохранение переписывает настройки телефона, удаление спрашивает подтверждение. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MachineSettingsScreen(vm: MainViewModel, id: String?, onDeleted: () -> Unit, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    val start = remember(id) { if (id == null) MachineEdit("", "", "", "", 22u, "", "", "", false) else vm.machineEdit(id) }
    var name by remember(id) { mutableStateOf(start.id) }
    var label by remember(id) { mutableStateOf(start.label) }
    var group by remember(id) { mutableStateOf(start.group) }
    var host by remember(id) { mutableStateOf(start.host) }
    var port by remember(id) { mutableStateOf(start.port.toString()) }
    var user by remember(id) { mutableStateOf(start.user) }
    var jump by remember(id) { mutableStateOf(start.jump) }
    var key by remember(id) { mutableStateOf(start.key) }
    var prod by remember(id) { mutableStateOf(start.prod) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var confirm by remember { mutableStateOf(false) }
    val auto = stringResource(R.string.key_auto)
    val direct = stringResource(R.string.jump_direct)
    val (services, commands, docker) = readOnlyParts(s.settings, id ?: "")
    if (confirm && id != null) AlertDialog(
        onDismissRequest = { confirm = false },
        title = { Text(stringResource(R.string.delete_machine_title, id)) },
        text = { Text(stringResource(R.string.delete_machine_text)) },
        confirmButton = { TextButton({ confirm = false; vm.deleteMachine(id); onDeleted() }) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) } },
        dismissButton = { TextButton({ confirm = false }) { Text(stringResource(R.string.cancel)) } },
    )
    Scaffold(topBar = {
        TopAppBar(title = { Text(stringResource(if (id == null) R.string.add_machine else R.string.machine_settings)) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
    }) { pad ->
        Column(Modifier.padding(pad).fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(name, { name = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_name)) }, singleLine = true)
            OutlinedTextField(label, { label = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_label)) }, singleLine = true)
            OutlinedTextField(group, { group = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_group)) }, singleLine = true)
            val groups = s.machines.map { it.group }.filter { it.isNotEmpty() }.distinct()
            if (groups.isNotEmpty()) Pick(stringResource(R.string.f_group_existing), group.ifEmpty { stringResource(R.string.group_none) }, listOf("" to stringResource(R.string.group_none)) + groups.map { it to it }) { group = it }
            OutlinedTextField(host, { host = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_address)) }, singleLine = true)
            OutlinedTextField(port, { port = it.filter(Char::isDigit).take(5) }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_port)) }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
            OutlinedTextField(user, { user = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.f_user)) }, singleLine = true)
            Pick(stringResource(R.string.f_jump), jump.ifEmpty { direct }, listOf("" to direct) + s.machines.filter { it.id != id }.map { it.id to it.id }) { jump = it }
            Pick(stringResource(R.string.f_key), key.ifEmpty { auto }, listOf("" to auto) + vm.keyNames().map { it to it }) { key = it }
            LRow(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.f_prod))
                    Text(stringResource(R.string.f_prod_hint), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Switch(prod, { prod = it })
            }
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            Button({
                error = vm.saveMachine(id, MachineEdit(name, label, group, host, (port.toIntOrNull() ?: 0).coerceAtMost(65535).toUShort(), user, jump, key, prod))
                if (error == null) onBack()
            }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.save)) }
            if (id != null) {
                OutlinedButton({ confirm = true }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) }
                Header(R.string.ro_title)
                Text(stringResource(R.string.ro_hint), style = MaterialTheme.typography.bodySmall)
                Text(stringResource(R.string.ro_services, services.size, services.joinToString(", ")))
                Text(stringResource(R.string.ro_commands, commands.size, commands.joinToString(", ")))
                Text(stringResource(if (docker) R.string.ro_docker_on else R.string.ro_docker_off))
            }
        }
    }
}
