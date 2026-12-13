package solutions.sultanov.trc

import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.viewModels
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import android.os.SystemClock
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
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

class MainActivity : FragmentActivity() {
    private val vm: MainViewModel by viewModels()
    private val waiters = mutableListOf<(Boolean) -> Unit>()

    /** Системный запрос отпечатка / PIN; одновременные просьбы делят один диалог. */
    private fun authenticate(done: (Boolean) -> Unit) {
        waiters += done
        if (waiters.size > 1) return
        fun finish(ok: Boolean) { val w = waiters.toList(); waiters.clear(); w.forEach { it(ok) } }
        val callback = object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = finish(true)
            override fun onAuthenticationError(errorCode: Int, errString: CharSequence) = finish(false)
        }
        // BIOMETRIC_STRONG | DEVICE_CREDENTIAL библиотека поддерживает с API 30; на 26-29 берём WEAK | DEVICE_CREDENTIAL
        val allowed = (if (Build.VERSION.SDK_INT >= 30) BIOMETRIC_STRONG else BIOMETRIC_WEAK) or DEVICE_CREDENTIAL
        if (BiometricManager.from(this).canAuthenticate(allowed) != BiometricManager.BIOMETRIC_SUCCESS) return finish(false)
        val info = BiometricPrompt.PromptInfo.Builder().setTitle(getString(R.string.auth_title)).setSubtitle(getString(R.string.auth_subtitle)).setAllowedAuthenticators(allowed).build()
        BiometricPrompt(this, ContextCompat.getMainExecutor(this), callback).authenticate(info)
    }

    private fun tryUnlock() = authenticate { if (it) vm.unlock() }

    /** Приложение ушло в фон: соединения с машинами закрываются (поворот экрана - не уход в фон). */
    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) {
            sessionsCloseAll()
            vm.leftAt = SystemClock.elapsedRealtime()
        }
    }

    /** Вернулись из фона: либо блокировка (больше минуты), либо опрос всех машин заново (соединения закрыты). Заблокировано - запрос отпечатка. */
    override fun onStart() {
        super.onStart()
        vm.returned(SystemClock.elapsedRealtime())
        if (vm.locked.value) tryUnlock()
    }

    override fun onResume() {
        super.onResume()
        vm.updateResume()
    }

    override fun onDestroy() {
        vm.askAuth = null
        super.onDestroy()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // язык ядра (тексты ошибок) следует за языком системы
        setLanguage(if (Locale.getDefault().language == "ru") "ru" else "en")
        enableEdgeToEdge()
        vm.askAuth = ::authenticate
        setContent {
            TrcTheme {
                val nav = rememberNavController()
                val locked by vm.locked.collectAsState()
                if (locked) {
                    LockScreen(::tryUnlock)
                    return@TrcTheme
                }
                NavHost(nav, startDestination = "machines") {
                    composable("machines") { MachinesScreen(vm, { nav.navigate("machine/${Uri.encode(it)}") }, { nav.navigate("cluster/${Uri.encode(it)}") }, { nav.navigate("edit?id=${it?.let(Uri::encode).orEmpty()}") }, { nav.navigate("settings") }, { nav.navigate("keys") }, { nav.navigate("import") }) }
                    composable("machine/{id}") {
                        val id = it.arguments?.getString("id").orEmpty()
                        MachineScreen(vm, id, { nav.navigate("edit?id=${Uri.encode(id)}") }, { kind, arg -> nav.navigate("term/${Uri.encode(id)}?kind=$kind&arg=${Uri.encode(arg)}") }, { ctr -> nav.navigate("files/${Uri.encode(id)}?ctr=${Uri.encode(ctr)}") }) { nav.popBackStack() }
                    }
                    composable("cluster/{id}") {
                        val id = it.arguments?.getString("id").orEmpty()
                        ClusterScreen(vm, id, { ns, pod -> nav.navigate("pod/${Uri.encode(id)}/${Uri.encode(ns)}/${Uri.encode(pod)}") }, { nav.navigate("clusteredit/${Uri.encode(id)}") }) { nav.popBackStack() }
                    }
                    composable("clusteredit/{id}") {
                        ClusterEditScreen(vm, it.arguments?.getString("id").orEmpty()) { nav.popBackStack() }
                    }
                    composable("pod/{id}/{ns}/{pod}") {
                        val a = it.arguments
                        val id = a?.getString("id").orEmpty()
                        val ns = a?.getString("ns").orEmpty()
                        val pod = a?.getString("pod").orEmpty()
                        PodScreen(vm, id, ns, pod,
                            { c -> nav.navigate("term/${Uri.encode(id)}?kind=pod&arg=${Uri.encode("$ns/$pod/$c")}") },
                            { c -> nav.navigate("files/${Uri.encode(id)}?ctr=${Uri.encode(c)}&pod=${Uri.encode("$ns/$pod")}") }) { nav.popBackStack() }
                    }
                    composable("files/{id}?ctr={ctr}&pod={pod}") {
                        val a = it.arguments
                        FilesScreen(vm, a?.getString("id").orEmpty(), a?.getString("ctr").orEmpty(), a?.getString("pod").orEmpty()) { nav.popBackStack() }
                    }
                    composable("term/{id}?kind={kind}&arg={arg}") {
                        val a = it.arguments
                        TerminalScreen(vm, a?.getString("id").orEmpty(), a?.getString("kind").orEmpty(), a?.getString("arg").orEmpty()) { nav.popBackStack() }
                    }
                    composable("edit?id={id}") { MachineSettingsScreen(vm, it.arguments?.getString("id")?.ifEmpty { null }, { nav.popBackStack("machines", false) }) { nav.popBackStack() } }
                    composable("settings") { SettingsScreen(vm, { nav.navigate("clusteredit/${Uri.encode(it)}") }, { nav.navigate("keys") }, { nav.navigate("licenses") }, { vm.pairReset(); nav.navigate("import") }, { nav.navigate("import") }) { nav.popBackStack() } }
                    composable("import") { ImportScreen(vm, { nav.popBackStack() }) { nav.popBackStack("machines", false) } }
                    composable("licenses") { LicensesScreen { nav.popBackStack() } }
                    composable("keys") { KeysScreen(vm) { nav.popBackStack() } }
                }
                TrustDialogs(vm)
                KubeContextDialog(vm)
            }
        }
    }
}

/** Пока заблокировано, на экране только это: никакого содержимого. */
@Composable
private fun LockScreen(onUnlock: () -> Unit) {
    Surface(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().padding(24.dp), Arrangement.spacedBy(16.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
            Icon(Icons.Default.Lock, null)
            Text(stringResource(R.string.lock_title))
            Button(onUnlock) { Text(stringResource(R.string.lock_unlock)) }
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
