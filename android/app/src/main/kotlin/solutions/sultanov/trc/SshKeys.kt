package solutions.sultanov.trc

import java.math.BigInteger
import java.security.MessageDigest
import java.util.Base64

// Чистые функции для ключей телефона (без Android и Keystore): проверка имён и строки OpenSSH.

const val MAX_KEYS = 10
private const val MAX_NAME = 40
private val NAME = Regex("[A-Za-z0-9][A-Za-z0-9._-]*")

enum class NameCheck { Ok, Invalid, Taken, Limit }

/** Имя: латиница, цифры, `-` `_` `.`, 1..40 знаков, начинается с буквы или цифры (как имена ключей в трее). */
fun validKeyName(name: String) = name.length in 1..MAX_NAME && NAME.matches(name)

/**
 * Можно ли дать имя `name` ключу. `existing` - имена уже имеющихся ключей; при переименовании `self` - старое имя
 * этого же ключа (с ним не сравниваем; сменить только регистр можно). Имена уникальны без учёта регистра.
 * `Limit` проверяется только для нового ключа (`self == null`).
 */
fun checkKeyName(name: String, existing: List<String>, self: String? = null): NameCheck = when {
    !validKeyName(name) -> NameCheck.Invalid
    existing.any { it != self && it.equals(name, ignoreCase = true) } -> NameCheck.Taken
    self == null && existing.size >= MAX_KEYS -> NameCheck.Limit
    else -> NameCheck.Ok
}

private const val ALG = "ecdsa-sha2-nistp256"

/** Координата точки кривой ровно в 32 байта (BigInteger.toByteArray даёт и лишний нулевой знак, и короче). */
fun fixed32(v: BigInteger): ByteArray {
    val b = v.toByteArray().dropWhile { it == 0.toByte() }.toByteArray()
    require(b.size <= 32) { "coordinate too long" }
    return ByteArray(32 - b.size) + b
}

private fun string(b: ByteArray) = byteArrayOf((b.size ushr 24).toByte(), (b.size ushr 16).toByte(), (b.size ushr 8).toByte(), b.size.toByte()) + b

/** Открытый ключ ECDSA P-256 в бинарном виде SSH: string alg, string "nistp256", string 0x04||X||Y. */
fun ecdsaP256Blob(x: BigInteger, y: BigInteger): ByteArray =
    string(ALG.toByteArray()) + string("nistp256".toByteArray()) + string(byteArrayOf(4) + fixed32(x) + fixed32(y))

/** Строка `authorized_keys` без комментария: `ssh-алгоритм base64`. */
fun openSshKey(blob: ByteArray): String {
    val n = ((blob[0].toInt() and 255) shl 24) or ((blob[1].toInt() and 255) shl 16) or ((blob[2].toInt() and 255) shl 8) or (blob[3].toInt() and 255)
    return String(blob, 4, n) + " " + Base64.getEncoder().encodeToString(blob)
}

/** Отпечаток `SHA256:...` (base64 без `=`), как у ssh-keygen и у отпечатков хостов. */
fun fingerprintOf(blob: ByteArray) = "SHA256:" + Base64.getEncoder().withoutPadding().encodeToString(MessageDigest.getInstance("SHA-256").digest(blob))

/** Строка для вставки в `authorized_keys`: ключ и комментарий `trc-phone-<имя>`. */
fun publicLine(line: String, name: String) = "$line trc-phone-$name"
