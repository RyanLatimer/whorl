package dev.ryanlatimer.whorl

import org.bouncycastle.crypto.generators.Argon2BytesGenerator
import org.bouncycastle.crypto.modes.ChaCha20Poly1305
import org.bouncycastle.crypto.params.AEADParameters
import org.bouncycastle.crypto.params.Argon2Parameters
import org.bouncycastle.crypto.params.KeyParameter
import java.nio.charset.CodingErrorAction
import java.security.SecureRandom
import java.text.Normalizer

/**
 * Sealing a vault's pages with a passphrase, so they aren't plain text on disk. The format is in
 * FORMAT.md, and byte for byte the desktop's (src/seal.rs): the same headers, the Argon2id
 * parameters from the lock file, and ChaCha20-Poly1305 with the header as associated data.
 * Bouncy Castle does the cryptography in pure Java, which minSdk 26 needs: the platform's
 * ChaCha20-Poly1305 is API 28 and up.
 */
object Seal {
    /** The file at the top of an encrypted vault, which says how to open it. */
    const val LOCK_FILE = ".whorl-lock"

    private val PAGE_HEADER = byteArrayOf('W'.code.toByte(), 'H'.code.toByte(), 'O'.code.toByte(), 'R'.code.toByte(), 'L'.code.toByte(), 0, 1, 1)
    private val LOCK_HEADER = byteArrayOf('W'.code.toByte(), 'H'.code.toByte(), 'O'.code.toByte(), 'R'.code.toByte(), 'L'.code.toByte(), 0, 2, 1)
    private val CHECK = "whorl".toByteArray(Charsets.UTF_8)
    private const val SALT = 16
    private const val NONCE = 12
    private const val TAG = 16
    private const val KEY_BYTES = 32
    private val random = SecureRandom()

    /** Whether `bytes` is a sealed page, rather than plain Markdown. */
    fun isSealedPage(bytes: ByteArray): Boolean = bytes.startsWith(PAGE_HEADER)

    /** The key a vault's pages are sealed with. It's wiped when the vault locks. */
    class Key internal constructor(internal val bytes: ByteArray) {
        private var wiped = false

        /** `text` as a sealed page. */
        fun seal(text: String): ByteArray = synchronized(this) {
            check(!wiped) { "The vault is locked" }
            sealBytes(bytes, PAGE_HEADER, text.toByteArray(Charsets.UTF_8))
        }

        /** The text of a sealed page, or null if it isn't one this key opens. */
        fun open(bytes: ByteArray): String? = synchronized(this) {
            if (wiped) return@synchronized null
            val plain = openBytes(this.bytes, PAGE_HEADER, bytes) ?: return@synchronized null
            decodeUtf8(plain)
        }

        fun wipe() = synchronized(this) {
            wiped = true
            bytes.fill(0)
        }
    }

    /** What opens a vault: how its key is made from the passphrase, and a check that it was. */
    class Lock internal constructor(
        private val memoryKiB: Int,
        private val passes: Int,
        private val lanes: Int,
        private val salt: ByteArray,
        private val check: ByteArray,
    ) {
        /** The key for `passphrase`, if it's the one this vault was made with. */
        fun unlock(passphrase: String): Key? {
            val key = derive(passphrase, salt, memoryKiB, passes, lanes) ?: return null
            val opened = openBytes(key.bytes, LOCK_HEADER, check)
            return if (opened != null && opened.contentEquals(CHECK)) key else null.also { key.wipe() }
        }

        internal fun sameAs(other: Lock?): Boolean =
            other != null && memoryKiB == other.memoryKiB && passes == other.passes &&
                lanes == other.lanes && salt.contentEquals(other.salt) && check.contentEquals(other.check)
    }

    /** The lock in a lock file, or null if the file isn't one. */
    fun lockFromBytes(bytes: ByteArray): Lock? {
        if (!bytes.startsWith(LOCK_HEADER)) return null
        val rest = bytes.copyOfRange(LOCK_HEADER.size, bytes.size)
        if (rest.size < 12 + SALT) return null
        fun u32(at: Int): Int =
            (rest[at].toInt() and 0xff) or ((rest[at + 1].toInt() and 0xff) shl 8) or
                ((rest[at + 2].toInt() and 0xff) shl 16) or ((rest[at + 3].toInt() and 0xff) shl 24)
        val cost = intArrayOf(u32(0), u32(4), u32(8))
        val salt = rest.copyOfRange(12, 12 + SALT)
        val check = rest.copyOfRange(12 + SALT, rest.size)
        // A file that says a cost that can't be used, or one nobody would honestly use — trying
        // an unreasonable one would take the memory or the time it asks for — is damaged, not a
        // wrong passphrase. And a check too short to be a seal isn't one.
        if (cost[0] <= 0 || cost[0] > 256 * 1024 || cost[1] <= 0 || cost[1] > 16 ||
            cost[2] <= 0 || cost[2] > 8 || cost[0] < 8 * cost[2] || check.size < NONCE + TAG) return null
        // The same limits the desktop's Argon2 parameters refuse, so the two agree on a damaged lock.
        runCatching { argon2Parameters(cost, salt) }.getOrNull() ?: return null
        return Lock(cost[0], cost[1], cost[2], salt, check)
    }

    /** The key for `passphrase` and `salt`. Passphrases are normalised, so the same words typed on
     * another keyboard still open the vault. */
    private fun derive(passphrase: String, salt: ByteArray, memoryKiB: Int, passes: Int, lanes: Int): Key? {
        val password = Normalizer.normalize(passphrase, Normalizer.Form.NFC).toByteArray(Charsets.UTF_8)
        val out = ByteArray(KEY_BYTES)
        return try {
            Argon2BytesGenerator().apply { init(argon2Parameters(intArrayOf(memoryKiB, passes, lanes), salt)) }
                .generateBytes(password, out)
            Key(out)
        } catch (e: Exception) {
            out.fill(0)
            null
        } finally {
            password.fill(0)
        }
    }

    private fun argon2Parameters(cost: IntArray, salt: ByteArray): Argon2Parameters =
        Argon2Parameters.Builder(Argon2Parameters.ARGON2_id)
            .withVersion(Argon2Parameters.ARGON2_VERSION_13)
            .withSalt(salt)
            .withParallelism(cost[2])
            .withMemoryAsKB(cost[0])
            .withIterations(cost[1])
            .build()

    /** `plain` sealed under `key`, after `header`, which it's also checked against. */
    private fun sealBytes(key: ByteArray, header: ByteArray, plain: ByteArray): ByteArray {
        val nonce = ByteArray(NONCE).also { random.nextBytes(it) }
        val cipher = ChaCha20Poly1305()
        cipher.init(true, AEADParameters(KeyParameter(key), TAG * 8, nonce, header))
        val body = ByteArray(cipher.getOutputSize(plain.size))
        var len = cipher.processBytes(plain, 0, plain.size, body, 0)
        len += cipher.doFinal(body, len)
        return header + nonce + body.copyOf(len)
    }

    /** What `sealBytes` made, or null if `key` doesn't open it or it isn't after `header`. */
    private fun openBytes(key: ByteArray, header: ByteArray, sealed: ByteArray): ByteArray? {
        if (!sealed.startsWith(header)) return null
        val rest = sealed.copyOfRange(header.size, sealed.size)
        if (rest.size < NONCE + TAG) return null
        val cipher = ChaCha20Poly1305()
        cipher.init(false, AEADParameters(KeyParameter(key), TAG * 8, rest.copyOfRange(0, NONCE), header))
        val out = ByteArray(cipher.getOutputSize(rest.size - NONCE))
        return try {
            var len = cipher.processBytes(rest, NONCE, rest.size - NONCE, out, 0)
            len += cipher.doFinal(out, len)
            out.copyOf(len)
        } catch (e: Exception) {
            null
        }
    }

    /** The text in `bytes`, or null when they aren't UTF-8. */
    fun decodeUtf8(bytes: ByteArray): String? = runCatching {
        Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(java.nio.ByteBuffer.wrap(bytes)).toString()
    }.getOrNull()

    private fun ByteArray.startsWith(prefix: ByteArray): Boolean {
        if (size < prefix.size) return false
        for (i in prefix.indices) if (this[i] != prefix[i]) return false
        return true
    }
}
