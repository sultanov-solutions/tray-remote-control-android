package com.termux.terminal

import kotlin.concurrent.thread

/**
 * Удалённый сеанс для `TerminalView`. Вид умеет показывать только `TerminalSession`, а он (final) сам запускает
 * локальный процесс на pty. Нам процесс не нужен: вывод машины приходит из ядра, ввод уходит в ядро. Поэтому
 * сеанс создаётся без запуска, эмулятор подставляется вручную, а очередь ввода читает наша нитка.
 * Файл лежит в пакете библиотеки ради её полей с пакетным доступом.
 */
class RemoteSession(client: TerminalSessionClient, cols: Int, rows: Int, onInput: (ByteArray) -> Unit) {
    val session = TerminalSession("", "", emptyArray(), emptyArray(), TRANSCRIPT_ROWS, client)

    init {
        session.mEmulator = TerminalEmulator(session, cols, rows, 0, 0, TRANSCRIPT_ROWS, client)
        // `write` отбрасывает ввод, пока pid не положительный; процесса нет, pid только отметка «сеанс жив»
        session.mShellPid = 1
        thread(name = "trc-term-input", isDaemon = true) {
            val buf = ByteArray(4096)
            while (true) {
                val n = session.mTerminalToProcessIOQueue.read(buf, true)
                if (n < 0) break
                if (n > 0) onInput(buf.copyOf(n))
            }
        }
    }

    /** Вывод машины в эмулятор; только из главного потока. */
    fun feed(bytes: ByteArray) {
        session.mEmulator.append(bytes, bytes.size)
    }

    fun close() = session.mTerminalToProcessIOQueue.close()

    private companion object {
        const val TRANSCRIPT_ROWS = 2000
    }
}
