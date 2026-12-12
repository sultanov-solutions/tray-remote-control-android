package solutions.sultanov.trc

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp

/** Что сейчас открыто поверх списка ключей. */
private sealed interface Dlg {
    data object Create : Dlg
    data class Import(val uri: Uri) : Dlg
    data class Show(val key: KeyInfo) : Dlg
    data class Rename(val key: KeyInfo) : Dlg
    data class Delete(val key: KeyInfo) : Dlg
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun KeysScreen(vm: MainViewModel, onBack: () -> Unit) {
    val s by vm.state.collectAsState()
    var dlg by remember { mutableStateOf<Dlg?>(null) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { u -> u?.let { dlg = Dlg.Import(it) } }
    Scaffold(topBar = {
        TopAppBar(title = { Text(stringResource(R.string.keys)) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
    }) { pad ->
        LazyColumn(Modifier.padding(pad).fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            item {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button({ dlg = Dlg.Create }) { Text(stringResource(R.string.create_key)) }
                    Button({ pick.launch(arrayOf("*/*")) }) { Text(stringResource(R.string.import_key)) }
                }
            }
            item { Text(stringResource(R.string.keys_hint), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
            if (s.keys.isEmpty()) item { Text(stringResource(R.string.keys_none)) }
            items(s.keys, key = { it.id }) { k ->
                KeyRow(k, k.id == s.defaultKey, onShow = { dlg = Dlg.Show(k) }, onDefault = { vm.setDefaultKey(k) }, onRename = { dlg = Dlg.Rename(k) }, onDelete = { dlg = Dlg.Delete(k) })
                HorizontalDivider()
            }
        }
    }
    when (val d = dlg) {
        null -> {}
        Dlg.Create -> NameDialog(vm, R.string.create_key, null, null, { dlg = null }) { name, _ -> vm.createKey(name) }
        is Dlg.Import -> NameDialog(vm, R.string.import_key, null, null, { dlg = null }, passphrase = true) { name, pass -> vm.importKey(d.uri, pass, name) }
        is Dlg.Rename -> NameDialog(vm, R.string.rename, d.key, d.key.name, { dlg = null }) { name, _ -> vm.renameKey(d.key, name) }
        is Dlg.Show -> PublicKeyDialog(d.key) { dlg = null }
        is Dlg.Delete -> AlertDialog(
            onDismissRequest = { dlg = null },
            title = { Text(stringResource(R.string.delete_key_title, d.key.name)) },
            text = { Text(stringResource(R.string.delete_key_text)) },
            confirmButton = { TextButton({ vm.deleteKey(d.key); dlg = null }) { Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ dlg = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable
private fun KeyRow(k: KeyInfo, isDefault: Boolean, onShow: () -> Unit, onDefault: () -> Unit, onRename: () -> Unit, onDelete: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().clickable(onClick = onShow), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(k.name, style = MaterialTheme.typography.titleMedium)
                if (isDefault) Icon(Icons.Default.Star, stringResource(R.string.key_default), Modifier.padding(start = 6.dp), tint = MaterialTheme.colorScheme.primary)
                if (k.bound) Icon(Icons.Default.Lock, stringResource(R.string.key_bound), Modifier.padding(start = 6.dp).size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(k.algorithm + " · " + stringResource(if (k.hardware) R.string.key_hardware else R.string.key_imported), style = MaterialTheme.typography.bodyMedium)
            Text(k.fingerprint.take(23) + "…", style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        IconButton({ menu = true }) { Icon(Icons.Default.MoreVert, stringResource(R.string.menu)) }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text(stringResource(R.string.show_public_key)) }, { menu = false; onShow() })
            if (!isDefault) DropdownMenuItem({ Text(stringResource(R.string.set_default)) }, { menu = false; onDefault() })
            DropdownMenuItem({ Text(stringResource(R.string.rename)) }, { menu = false; onRename() })
            DropdownMenuItem({ Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.error) }, { menu = false; onDelete() })
        }
    }
}

/** Имя (и фраза-пароль при импорте); кнопка включается, когда имя проходит проверку, причина отказа видна сразу. */
@Composable
private fun NameDialog(vm: MainViewModel, title: Int, self: KeyInfo?, initial: String?, onClose: () -> Unit, passphrase: Boolean = false, onOk: (String, String?) -> Unit) {
    var name by remember { mutableStateOf(initial ?: "") }
    var pass by remember { mutableStateOf("") }
    val check = vm.check(name, self)
    val error = when (check) {
        NameCheck.Ok -> null
        NameCheck.Invalid -> if (name.isEmpty()) null else stringResource(R.string.name_invalid)
        NameCheck.Taken -> stringResource(R.string.name_taken)
        NameCheck.Limit -> stringResource(R.string.keys_limit, MAX_KEYS)
    }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(stringResource(title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(name, { name = it.trim() }, singleLine = true, label = { Text(stringResource(R.string.key_name)) }, isError = error != null, supportingText = { Text(error ?: stringResource(R.string.name_rules)) })
                if (passphrase) OutlinedTextField(
                    pass, { pass = it }, singleLine = true, label = { Text(stringResource(R.string.pass_hint)) },
                    visualTransformation = PasswordVisualTransformation(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                )
            }
        },
        confirmButton = { TextButton({ onOk(name, pass.ifEmpty { null }); onClose() }, enabled = check == NameCheck.Ok) { Text(stringResource(R.string.save)) } },
        dismissButton = { TextButton(onClose) { Text(stringResource(R.string.cancel)) } },
    )
}

/** Открытый ключ: показать, скопировать, отправить. Закрытого ключа здесь нет и быть не может. */
@Composable
private fun PublicKeyDialog(k: KeyInfo, onClose: () -> Unit) {
    val ctx = LocalContext.current
    val text = publicLine(k.line, k.name)
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(k.name) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                SelectionContainer { Text(text, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall) }
                Text(k.fingerprint, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(stringResource(R.string.keys_hint), style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {
            Row {
                TextButton({ ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("ssh public key", text)) }) { Text(stringResource(R.string.copy)) }
                TextButton({ ctx.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), null)) }) { Text(stringResource(R.string.share)) }
            }
        },
        dismissButton = { TextButton(onClose) { Text(stringResource(R.string.close)) } },
    )
}
