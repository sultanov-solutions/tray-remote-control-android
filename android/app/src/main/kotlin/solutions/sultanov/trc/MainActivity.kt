package solutions.sultanov.trc

import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.viewModels
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import uniffi.trc_core.sessionsCloseAll
import uniffi.trc_core.setLanguage
import java.util.Locale

class MainActivity : ComponentActivity() {
    private val vm: MainViewModel by viewModels()
    private var wasInBackground = false

    /** Приложение ушло в фон: соединения с машинами закрываются (поворот экрана - не уход в фон). */
    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) {
            sessionsCloseAll()
            wasInBackground = true
        }
    }

    /** Вернулись из фона: соединения закрыты, состояние устарело - опрашиваем все машины заново. */
    override fun onStart() {
        super.onStart()
        if (wasInBackground) {
            wasInBackground = false
            vm.refreshAll()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // язык ядра (тексты ошибок) следует за языком системы
        setLanguage(if (Locale.getDefault().language == "ru") "ru" else "en")
        enableEdgeToEdge()
        setContent {
            TrcTheme {
                val nav = rememberNavController()
                NavHost(nav, startDestination = "machines") {
                    composable("machines") { MachinesScreen(vm, { nav.navigate("machine/${Uri.encode(it)}") }, { nav.navigate("edit?id=${it?.let(Uri::encode).orEmpty()}") }, { nav.navigate("settings") }, { nav.navigate("keys") }, { nav.navigate("import") }) }
                    composable("machine/{id}") {
                        val id = it.arguments?.getString("id").orEmpty()
                        MachineScreen(vm, id, { nav.navigate("edit?id=${Uri.encode(id)}") }, { kind, arg -> nav.navigate("term/${Uri.encode(id)}?kind=$kind&arg=${Uri.encode(arg)}") }, { ctr -> nav.navigate("files/${Uri.encode(id)}?ctr=${Uri.encode(ctr)}") }) { nav.popBackStack() }
                    }
                    composable("files/{id}?ctr={ctr}") {
                        val a = it.arguments
                        FilesScreen(vm, a?.getString("id").orEmpty(), a?.getString("ctr").orEmpty()) { nav.popBackStack() }
                    }
                    composable("term/{id}?kind={kind}&arg={arg}") {
                        val a = it.arguments
                        TerminalScreen(vm, a?.getString("id").orEmpty(), a?.getString("kind").orEmpty(), a?.getString("arg").orEmpty()) { nav.popBackStack() }
                    }
                    composable("edit?id={id}") { MachineSettingsScreen(vm, it.arguments?.getString("id")?.ifEmpty { null }, { nav.popBackStack("machines", false) }) { nav.popBackStack() } }
                    composable("settings") { SettingsScreen(vm, { nav.navigate("keys") }, { vm.pairReset(); nav.navigate("import") }, { nav.navigate("import") }) { nav.popBackStack() } }
                    composable("import") { ImportScreen(vm, { nav.popBackStack() }) { nav.popBackStack("machines", false) } }
                    composable("keys") { KeysScreen(vm) { nav.popBackStack() } }
                }
                TrustDialogs(vm)
            }
        }
    }
}

@Composable
private fun TrcTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val scheme = when {
        Build.VERSION.SDK_INT >= 31 -> if (dark) dynamicDarkColorScheme(LocalContext.current) else dynamicLightColorScheme(LocalContext.current)
        dark -> darkColorScheme()
        else -> lightColorScheme()
    }
    MaterialTheme(colorScheme = scheme, content = content)
}
