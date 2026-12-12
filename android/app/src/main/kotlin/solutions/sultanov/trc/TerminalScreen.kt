package solutions.sultanov.trc

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.termux.terminal.KeyHandler
import com.termux.terminal.RemoteSession
import com.termux.terminal.TerminalSession
import com.termux.terminal.TerminalSessionClient
import com.termux.view.TerminalView
import com.termux.view.TerminalViewClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import uniffi.trc_core.SshException
import uniffi.trc_core.TermKind
import uniffi.trc_core.Terminal
import uniffi.trc_core.TerminalSink
import java.io.ByteArrayOutputStream

/** Состояние сеанса для строки над терминалом. */
sealed interface TermStatus {
    data object Connecting : TermStatus
    data object Live : TermStatus
    /** Связь оборвалась, идёт переподключение (в tmux / screen то же состояние, в простой оболочке новый сеанс). */
    data class Lost(val text: String) : TermStatus
    /** Подключиться не вышло (или перестали пытаться): кнопка «Подключить снова». */
    data class Failed(val text: String) : TermStatus
    /** Программа на машине завершилась сама. */
    data object Ended : TermStatus
}

/**
 * Один открытый терминал: эмулятор Termux, соединение с ядром и переподключение. Вывод ядра приходит из
 * его потока, копится в ограниченном буфере и попадает в эмулятор в главном потоке; если приложение не успевает,
 * поток ядра ждёт, а за ним и чтение с машины.
 */
class TermHost(private val vm: MainViewModel, private val machine: String, private val kind: () -> TermKind, private val ctx: Context, private val scope: CoroutineScope) {
    var status by mutableStateOf<TermStatus>(TermStatus.Connecting)
        private set
    var ctrl by mutableStateOf(false)
    var alt by mutableStateOf(false)

    private val main = Handler(Looper.getMainLooper())
    private val prefs = ctx.getSharedPreferences("trc_ui", Context.MODE_PRIVATE)
    private var fontSp = prefs.getInt("term_font_sp", 14)
    private lateinit var view: TerminalView

    @Volatile private var term: Terminal? = null
    private var current: Sink? = null
    private var stopped = false
    private var laidOut = false
    private var everLive = false
    private var attempts = 0
    private var lastSize = 0 to 0
    private val retry = Runnable { connect() }

    private val sessionClient = object : TerminalSessionClient {
        override fun onTextChanged(changedSession: TerminalSession) = view.onScreenUpdated()
        override fun onTitleChanged(changedSession: TerminalSession) {}
        override fun onSessionFinished(finishedSession: TerminalSession) {}
        override fun onCopyTextToClipboard(session: TerminalSession, text: String?) {
            (ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("", text.orEmpty()))
        }
        override fun onPasteTextFromClipboard(session: TerminalSession?) = paste()
        override fun onBell(session: TerminalSession) {}
        override fun onColorsChanged(session: TerminalSession) {}
        override fun onTerminalCursorStateChange(state: Boolean) {}
        override fun getTerminalCursorStyle(): Int? = null
        override fun logError(tag: String?, message: String?) {}
        override fun logWarn(tag: String?, message: String?) {}
        override fun logInfo(tag: String?, message: String?) {}
        override fun logDebug(tag: String?, message: String?) {}
        override fun logVerbose(tag: String?, message: String?) {}
        override fun logStackTraceWithMessage(tag: String?, message: String?, e: Exception?) {}
        override fun logStackTrace(tag: String?, e: Exception?) {}
    }

    private val bridge = RemoteSession(sessionClient, 80, 24) { term?.write(it) }

    /** Ctrl и Alt из ряда клавиш - на одно нажатие: вид читает их при вводе символа или клавиши. */
    private val viewClient = object : TerminalViewClient {
        override fun onScale(scale: Float): Float {
            if (scale < 0.9f || scale > 1.1f) {
                zoom(if (scale > 1f) 1 else -1)
                return 1f
            }
            return scale
        }
        override fun onSingleTapUp(e: MotionEvent?) = showKeyboard()
        override fun shouldBackButtonBeMappedToEscape() = false
        override fun shouldEnforceCharBasedInput() = true
        override fun shouldUseCtrlSpaceWorkaround() = false
        override fun isTerminalViewSelected() = true
        override fun copyModeChanged(copyMode: Boolean) {}
        override fun onKeyDown(keyCode: Int, e: KeyEvent?, session: TerminalSession?) = false
        override fun onKeyUp(keyCode: Int, e: KeyEvent?) = false
        override fun onLongPress(event: MotionEvent?) = false
        override fun readControlKey() = ctrl.also { if (it) ctrl = false }
        override fun readAltKey() = alt.also { if (it) alt = false }
        override fun readShiftKey() = false
        override fun readFnKey() = false
        override fun onCodePoint(codePoint: Int, ctrlDown: Boolean, session: TerminalSession?) = false
        override fun onEmulatorSet() {}
        override fun logError(tag: String?, message: String?) {}
        override fun logWarn(tag: String?, message: String?) {}
        override fun logInfo(tag: String?, message: String?) {}
        override fun logDebug(tag: String?, message: String?) {}
        override fun logVerbose(tag: String?, message: String?) {}
        override fun logStackTraceWithMessage(tag: String?, message: String?, e: Exception?) {}
        override fun logStackTrace(tag: String?, e: Exception?) {}
    }

    fun createView(c: Context): TerminalView {
        view = TerminalView(c, null)
        view.setTerminalViewClient(viewClient)
        view.setTextSize(px(fontSp))
        view.attachSession(bridge.session)
        view.keepScreenOn = true
        view.isFocusable = true
        view.isFocusableInTouchMode = true
        // размер известен после раскладки: оттуда же первое подключение и изменения размера
        view.addOnLayoutChangeListener { v, _, _, _, _, _, _, _, _ ->
            laidOut = v.width > 0 && v.height > 0
            syncSize()
            maybeConnect()
        }
        view.requestFocus()
        return view
    }

    private fun px(sp: Int) = android.util.TypedValue.applyDimension(android.util.TypedValue.COMPLEX_UNIT_SP, sp.toFloat(), ctx.resources.displayMetrics).toInt()

    fun zoom(step: Int) {
        val v = (fontSp + step).coerceIn(MIN_SP, MAX_SP)
        if (v == fontSp) return
        fontSp = v
        prefs.edit().putInt("term_font_sp", v).apply()
        view.setTextSize(px(v))
        syncSize()
    }

    private fun showKeyboard() {
        view.requestFocus()
        (ctx.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showSoftInput(view, 0)
    }

    /** Размер в знаках изменился (поворот, шрифт, клавиатура): сообщаем машине. */
    private fun syncSize() {
        val e = bridge.session.emulator ?: return
        val size = e.mColumns to e.mRows
        if (size == lastSize) return
        lastSize = size
        term?.resize(size.first.toUInt(), size.second.toUInt())
    }

    fun paste() {
        val clip = (ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).primaryClip
        val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(ctx)?.toString()
        if (!text.isNullOrEmpty()) bridge.session.emulator.paste(text)
    }

    /** Клавиша с кодом Android (Esc, Tab, стрелки) с учётом залипших Ctrl и Alt. */
    fun key(code: Int) {
        var mod = 0
        if (ctrl) mod = mod or KeyHandler.KEYMOD_CTRL
        if (alt) mod = mod or KeyHandler.KEYMOD_ALT
        ctrl = false
        alt = false
        view.handleKeyCode(code, mod)
    }

    /** Символ из ряда клавиш: Ctrl и Alt применяет сам вид через `readControlKey` / `readAltKey`. */
    fun char(c: Char) = view.inputCodePoint(c.code, false, false)

    fun onStart() {
        stopped = false
        maybeConnect()
    }

    /** Приложение свернули: сеанс закрывается (tmux / screen хранят состояние на машине), по возвращении - заново. */
    fun onStop() {
        stopped = true
        drop()
    }

    fun destroy() {
        drop()
        bridge.close()
    }

    private fun drop() {
        main.removeCallbacks(retry)
        current?.dead = true
        current = null
        term?.disconnect()
        term = null
    }

    private fun maybeConnect() {
        if (!stopped && laidOut && current == null && status != TermStatus.Ended && status !is TermStatus.Failed) connect()
    }

    /** «Подключить снова» после ошибки или завершения. */
    fun reconnect() {
        attempts = 0
        status = TermStatus.Connecting
        drop()
        connect()
    }

    private fun connect() {
        drop()
        val sink = Sink().also { current = it }
        if (!everLive) status = TermStatus.Connecting
        val (cols, rows) = bridge.session.emulator.let { it.mColumns to it.mRows }
        lastSize = cols to rows
        scope.launch(Dispatchers.IO) {
            try {
                val t = vm.openTerminal(machine, kind(), cols, rows, sink)
                main.post {
                    if (current === sink) {
                        term = t
                        everLive = true
                        attempts = 0
                        status = TermStatus.Live
                        syncSize()
                        showKeyboard()
                    } else {
                        t.disconnect()
                    }
                }
            } catch (e: Exception) {
                main.post { if (current === sink) failed(e) }
            }
        }
    }

    private fun failed(e: Exception) {
        current = null
        val text = when (e) {
            is SshException.HostKeyUnknown -> ctx.getString(R.string.err_not_trusted)
            is SshException.HostKeyChanged -> ctx.getString(R.string.err_key_changed)
            else -> e.message ?: e.toString()
        }
        // после обрыва пробуем снова, но не вечно; ошибку первого входа (ключ, отпечаток) повторять бесполезно
        if (everLive && e !is SshException.HostKeyUnknown && e !is SshException.HostKeyChanged && attempts < MAX_ATTEMPTS) {
            status = TermStatus.Lost(text)
            main.postDelayed(retry, RETRY_MS[attempts++.coerceAtMost(RETRY_MS.lastIndex)])
        } else {
            status = TermStatus.Failed(text)
        }
    }

    private fun closed(sink: Sink, reason: String) {
        if (current !== sink) return
        current = null
        term = null
        if (reason.isEmpty()) {
            status = TermStatus.Ended
            bridge.feed("\r\n${ctx.getString(R.string.term_ended)}\r\n".toByteArray())
            view.onScreenUpdated()
        } else {
            status = TermStatus.Lost(reason)
            attempts = 0
            main.postDelayed(retry, RETRY_MS[0])
        }
    }

    /** Приёмник вывода ядра одного подключения. */
    private inner class Sink : TerminalSink {
        private val lock = Object()
        private val buf = ByteArrayOutputStream()
        private var posted = false
        @Volatile var dead = false

        override fun onData(data: ByteArray) {
            synchronized(lock) {
                // приложение не успевает: ждём, ядро не читает дальше, окно SSH не пополняется
                while (buf.size() > BUFFER_CAP && !dead) lock.wait(50)
                if (dead) return
                buf.write(data)
                if (!posted) {
                    posted = true
                    main.post(::drain)
                }
            }
        }

        override fun onClosed(reason: String) {
            main.post { if (!dead) closed(this, reason) }
        }

        private fun drain() {
            val bytes = synchronized(lock) {
                posted = false
                buf.toByteArray().also { buf.reset(); lock.notifyAll() }
            }
            if (!dead && bytes.isNotEmpty()) {
                bridge.feed(bytes)
                view.onScreenUpdated()
            }
        }
    }

    private companion object {
        const val MIN_SP = 8
        const val MAX_SP = 32
        const val BUFFER_CAP = 256 * 1024
        const val MAX_ATTEMPTS = 8
        val RETRY_MS = longArrayOf(1500, 3000, 5000, 8000, 10000)
    }
}

/** Экран терминала. `kind`: "shell", "cmd" (`arg` - id команды) или "console" (`arg` - имя контейнера) или "pod" (`machine` - кластер, `arg` - `ns/под/контейнер`). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TerminalScreen(vm: MainViewModel, machine: String, kind: String, arg: String, onBack: () -> Unit) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val s = vm.state.value
    val label = s.machines.firstOrNull { it.id == machine }?.label ?: machine
    val title = when (kind) {
        "cmd" -> vm.actionsOf(machine).commands.firstOrNull { it.id == arg }?.label ?: arg
        "console" -> "$label · $arg"
        "pod" -> arg.substringAfter('/')
        else -> label
    }
    val host = remember { TermHost(vm, machine, {
        when (kind) {
            "cmd" -> TermKind.Command(arg)
            "console" -> TermKind.Console(arg)
            "pod" -> arg.split('/').let { vm.podConsoleKind(machine, it[0], it[1], it[2]) }
            else -> TermKind.Shell
        }
    }, ctx, scope) }
    val lifecycle = (ctx as ComponentActivity).lifecycle
    DisposableEffect(host) {
        val obs = LifecycleEventObserver { _, e ->
            if (e == Lifecycle.Event.ON_START) host.onStart() else if (e == Lifecycle.Event.ON_STOP) host.onStop()
        }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs); host.destroy() }
    }
    Scaffold(topBar = {
        TopAppBar(title = { Text(title, maxLines = 1) }, navigationIcon = { IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } }, actions = {
            TextButton({ host.zoom(-1) }) { Text("A-") }
            TextButton({ host.zoom(1) }) { Text("A+") }
            TextButton({ host.paste() }) { Text(stringResource(R.string.term_paste)) }
        })
    }) { pad ->
        Column(Modifier.padding(pad).consumeWindowInsets(pad).imePadding().fillMaxSize()) {
            when (val st = host.status) {
                TermStatus.Live -> {}
                TermStatus.Connecting -> Banner(stringResource(R.string.term_connecting), busy = true)
                is TermStatus.Lost -> Banner(stringResource(R.string.term_lost, st.text), busy = true)
                is TermStatus.Failed -> Banner(st.text, retry = host::reconnect)
                TermStatus.Ended -> Banner(stringResource(R.string.term_ended), retry = host::reconnect)
            }
            AndroidView({ host.createView(it) }, Modifier.weight(1f).fillMaxWidth())
            ExtraKeys(host)
        }
    }
}

@Composable
private fun Banner(text: String, busy: Boolean = false, retry: (() -> Unit)? = null) = Row(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant).padding(horizontal = 12.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
    if (busy) CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
    Text(text, Modifier.weight(1f).padding(horizontal = if (busy) 8.dp else 0.dp), style = MaterialTheme.typography.bodySmall)
    retry?.let { TextButton(it) { Text(stringResource(R.string.term_reconnect)) } }
}

/** Esc, Tab, залипающие Ctrl и Alt, стрелки и знаки, которых нет на экранной клавиатуре. */
@Composable
private fun ExtraKeys(h: TermHost) = Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(2.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
    Key("Esc") { h.key(KeyEvent.KEYCODE_ESCAPE) }
    Key("Tab") { h.key(KeyEvent.KEYCODE_TAB) }
    Key("Ctrl", h.ctrl) { h.ctrl = !h.ctrl }
    Key("Alt", h.alt) { h.alt = !h.alt }
    Key("←") { h.key(KeyEvent.KEYCODE_DPAD_LEFT) }
    Key("↑") { h.key(KeyEvent.KEYCODE_DPAD_UP) }
    Key("↓") { h.key(KeyEvent.KEYCODE_DPAD_DOWN) }
    Key("→") { h.key(KeyEvent.KEYCODE_DPAD_RIGHT) }
    "|/-~".forEach { c -> Key(c.toString()) { h.char(c) } }
}

/** Нажимается жестом, а не `clickable`: так фокус остаётся у терминала и клавиатура не закрывается. */
@Composable
private fun Key(label: String, active: Boolean = false, onTap: () -> Unit) = Box(
    Modifier.defaultMinSize(44.dp, 40.dp)
        .background(if (active) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(6.dp))
        .pointerInput(onTap) { detectTapGestures { onTap() } }
        .padding(horizontal = 10.dp),
    contentAlignment = Alignment.Center,
) {
    Text(label, color = if (active) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant)
}
