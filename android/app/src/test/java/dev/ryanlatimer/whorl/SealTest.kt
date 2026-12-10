package dev.ryanlatimer.whorl

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.time.LocalDate

/**
 * The sealed fixtures in `resources/sealed/` were made by the desktop's seal.rs: a lock file
 * and two pages sealed with the passphrase "café au lait" (composed). The decomposed form
 * below is the same words from another keyboard, and must open the same vault.
 */
class SealTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private val passphrase = "cafe\u0301 au lait"

    private val dayText =
        "Walked to work the long way today.\n\n- I stopped in winter, which was fair enough.\n"
    private val noteText = "# Bread\n\nFresh today.\n\nSee [[2026-12-09]].\n"

    private fun fixture(name: String): ByteArray =
        javaClass.getResourceAsStream("/sealed/$name")!!.readBytes()

    private fun lock(): Seal.Lock = Seal.lockFromBytes(fixture(".whorl-lock"))!!

    @Test
    fun aRustSealedVaultOpensWithItsPassphrase() {
        val day = fixture("2026-12-09.whorl")
        assertTrue(Seal.isSealedPage(day))
        assertFalse(Seal.isSealedPage(dayText.toByteArray()))

        val key = lock().unlock(passphrase)
        assertNotNull(key)
        assertEquals(dayText, key!!.open(day))
        assertEquals(noteText, key.open(fixture("Bread.whorl")))

        // A page sealed here opens here, differs each time, and a changed page does not open.
        val sealed = key.seal("Sealed.\n")
        assertTrue(Seal.isSealedPage(sealed))
        assertEquals("Sealed.\n", key.open(sealed))
        val changed = sealed.copyOf().also { it[it.lastIndex] = (it[it.lastIndex] + 1).toByte() }
        assertNull(key.open(changed))
        // A lock file is not a sealed page.
        assertNull(key.open(fixture(".whorl-lock")))

        key.wipe()
        assertNull(key.open(day))
    }

    @Test
    fun sealingWhileTheKeyIsWipedNeverMakesUnreadableBytes() {
        val key = lock().unlock(passphrase)!!
        // A second key from the same passphrase: the same bytes, never wiped.
        val sameBytes = lock().unlock(passphrase)!!
        val text = "x".repeat(200_000)
        val sealed = java.util.concurrent.ConcurrentLinkedQueue<ByteArray>()
        val threads = (1..4).map {
            Thread {
                try {
                    while (true) sealed.add(key.seal(text))
                } catch (e: IllegalStateException) {
                    // Wiped under us: refusing is fine, half-sealing is not.
                }
            }
        }
        threads.forEach { it.start() }
        Thread.sleep(100)
        key.wipe()
        threads.forEach { it.join() }
        assertTrue(sealed.isNotEmpty())
        for (bytes in sealed) assertEquals(text, sameBytes.open(bytes))
    }

    @Test
    fun aWrongPassphraseDoesNotOpenTheVault() {
        assertNull(lock().unlock("cafe au lait"))
        assertNull(lock().unlock("wrong passphrase"))
    }

    @Test
    fun aDamagedLockFileIsNotALock() {
        assertNull(Seal.lockFromBytes(ByteArray(0)))
        assertNull(Seal.lockFromBytes("not a lock file".toByteArray()))
        val inflated = fixture(".whorl-lock").copyOf()
            .also { it[11] = 0xff.toByte() } // memory word, top byte: past anything honest
        assertNull(Seal.lockFromBytes(inflated))
        // Costs below anything usable (zero, or a word read as negative) are
        // damaged too, not a passphrase to try.
        for (at in listOf(8, 12, 16)) {
            val zeroed = fixture(".whorl-lock").copyOf()
            for (i in at until at + 4) zeroed[i] = 0
            assertNull(Seal.lockFromBytes(zeroed))
        }
        val negative = fixture(".whorl-lock").copyOf()
        for (i in 12 until 16) negative[i] = 0xff.toByte()
        assertNull(Seal.lockFromBytes(negative))
    }

    @Test
    fun aLockFileThatCannotBeReadKeepsTheVaultLocked() {
        val root = tmp.newFolder("vault")
        File(root, ".whorl-lock").mkdirs()
        val vault = Vault(root)
        assertTrue(vault.lockDamaged)
        assertTrue(vault.locked)
        assertTrue(vault.isSealedVault())
    }

    @Test
    fun aSealedVaultLocksReadsWritesAndRenames() {
        val root = tmp.newFolder("vault")
        File(root, ".whorl-lock").writeBytes(fixture(".whorl-lock"))
        File(root, "2026-12-09.whorl").writeBytes(fixture("2026-12-09.whorl"))
        File(root, "Notes").mkdirs()
        File(root, "Notes/Bread.whorl").writeBytes(fixture("Bread.whorl"))
        val date = LocalDate.of(2026, 12, 9)
        val dayFile = File(root, "2026-12-09.whorl")

        val vault = Vault(root)
        assertTrue(vault.isSealedVault())
        assertTrue(vault.locked)
        // Locked, nothing from the vault is read as text.
        assertEquals("", vault.readPageTextOrEmpty(dayFile))
        assertTrue(vault.index().isEmpty())
        assertTrue(vault.notes().isEmpty())
        assertTrue(vault.allTexts().isEmpty())
        assertEquals(0, vault.dayWords(date))
        assertFalse(vault.unlock("wrong passphrase"))
        assertTrue(vault.locked)
        // And nothing is written: the sealed bytes stay exactly as they were.
        assertFalse(vault.writePageText(dayFile, "plain text\n"))
        assertTrue(Seal.isSealedPage(dayFile.readBytes()))

        // A plain page copied in while sealed is sealed at unlock, as on desktop.
        val copied = File(root, "2026-12-10.whorl").apply { writeText("Copied in plain.\n") }
        assertTrue(vault.unlock(passphrase))
        assertFalse(vault.locked)
        assertTrue(Seal.isSealedPage(copied.readBytes()))
        assertEquals("Copied in plain.\n", vault.readPageText(copied))

        // Pages read decrypted, for the editor, search, statistics and the notes list.
        assertEquals(dayText, vault.readPageText(dayFile))
        assertEquals(noteText, vault.readPageText(File(root, "Notes/Bread.whorl")))
        assertEquals("Bread", vault.notes().single().title)
        assertTrue(vault.index().any { it.ref == PageRef.Day(date) && it.text.contains("winter") })
        assertTrue(vault.dayWords(date) > 0)
        assertEquals("Walked to work the long way today.", vault.readDay(date).first().text)

        // Writing seals: no plain text of the page is on disk.
        val blocks = WhorlFormat.parse(dayText)
        blocks.first().text = "Changed on Android."
        vault.save(date, blocks)
        val onDisk = dayFile.readBytes()
        assertTrue(Seal.isSealedPage(onDisk))
        assertFalse(String(onDisk, Charsets.ISO_8859_1).contains("Changed on Android"))

        // Renaming a note, as the editor does it (save with the new title, then rename),
        // moves its sealed file and rewrites links to it, sealed.
        vault.writePageText(dayFile, "Changed on Android.\n\nSee [[Bread]].\n")
        val (_, noteBlocks) = vault.readNote("Bread.whorl")
        vault.saveNote("Bread.whorl", "Loaf", noteBlocks)
        assertEquals("Loaf.whorl", vault.renameNote("Bread.whorl", "Bread", "Loaf"))
        assertTrue(Seal.isSealedPage(File(root, "Notes/Loaf.whorl").readBytes()))
        assertEquals("Changed on Android.\n\nSee [[Loaf]].\n", vault.readPageText(dayFile))
        assertEquals("Loaf", vault.notes().single().title)

        // Locking wipes the key: reads are empty and writes refused again.
        vault.lock()
        assertTrue(vault.locked)
        assertEquals("", vault.readPageTextOrEmpty(dayFile))
        val before = dayFile.readBytes()
        assertFalse(vault.writePageText(dayFile, "plain text\n"))
        assertTrue(before.contentEquals(dayFile.readBytes()))
    }

    @Test
    fun unlockingSealsNothingOutsideTheVault() {
        val root = tmp.newFolder("vault")
        File(root, ".whorl-lock").writeBytes(fixture(".whorl-lock"))
        val outside = tmp.newFolder("outside")
        val outsidePage = File(outside, "plain.whorl").apply { writeText("Not the vault's.\n") }
        java.nio.file.Files.createSymbolicLink(File(root, "Linked").toPath(), outside.toPath())
        val vault = Vault(root)
        assertTrue(vault.unlock(passphrase))
        assertEquals("Not the vault's.\n", outsidePage.readText())
    }

    @Test
    fun aPlainVaultStaysPlain() {
        val root = tmp.newFolder("plain")
        val vault = Vault(root)
        assertFalse(vault.isSealedVault())
        assertFalse(vault.locked)
        val file = File(root, "2026-12-09.whorl")
        assertTrue(vault.writePageText(file, "plain\n"))
        assertEquals("plain\n", file.readText())
        assertEquals("plain\n", vault.readPageText(file))
    }
}
