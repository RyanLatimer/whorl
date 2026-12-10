package dev.ryanlatimer.whorl

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.time.LocalDateTime

class SyncTest {
    @get:Rule
    val tmp = TemporaryFolder()

    @Test
    fun hashesAreLowercaseSha256() {
        assertEquals(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            SyncLogic.sha256Hex(ByteArray(0)),
        )
        assertEquals(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            SyncLogic.sha256Hex("abc".toByteArray()),
        )
        val file = tmp.newFile("a.whorl").apply { writeText("abc") }
        assertEquals(SyncLogic.sha256Hex("abc".toByteArray()), SyncLogic.sha256Hex(file))
    }

    @Test
    fun pullAppliesServerWhenLocalUnchanged() {
        assertEquals(PullAction.ApplyServer, SyncLogic.pullDecision("b", "b", "s", edited = false))
        // Locally deleted, base and local agree it was absent: take the server's.
        assertEquals(PullAction.ApplyServer, SyncLogic.pullDecision(null, null, "s", edited = false))
        // Server deleted it and local is unchanged: apply the deletion.
        assertEquals(PullAction.ApplyServer, SyncLogic.pullDecision("b", "b", null, edited = false))
    }

    @Test
    fun pullRecordsWhenLocalAlreadyEqualsServer() {
        assertEquals(PullAction.AlreadyEqual, SyncLogic.pullDecision("b", "s", "s", edited = false))
        assertEquals(PullAction.AlreadyEqual, SyncLogic.pullDecision("b", "s", "s", edited = true))
        assertEquals(PullAction.AlreadyEqual, SyncLogic.pullDecision(null, null, null, edited = false))
    }

    @Test
    fun pullConflictsWhenBothChanged() {
        assertEquals(PullAction.Conflict, SyncLogic.pullDecision("b", "l", "s", edited = false))
        // First sync: no base, both sides have their own version.
        assertEquals(PullAction.Conflict, SyncLogic.pullDecision(null, "l", "s", edited = false))
        // Locally deleted while the server changed it.
        assertEquals(PullAction.Conflict, SyncLogic.pullDecision("b", null, "s", edited = false))
        // Server deleted it while we wrote in it.
        assertEquals(PullAction.Conflict, SyncLogic.pullDecision("b", "l", null, edited = false))
    }

    @Test
    fun pullForThePageBeingEdited() {
        // Writing in it and both changed: our text goes up, theirs is the copy.
        assertEquals(
            PullAction.ProtectedConflict,
            SyncLogic.pullDecision("b", "l", "s", edited = true),
        )
        assertEquals(
            PullAction.ProtectedConflict,
            SyncLogic.pullDecision(null, "l", "s", edited = true),
        )
        // Not written in it, only open: wait rather than overwrite under the caret.
        assertEquals(PullAction.Defer, SyncLogic.pullDecision("b", "b", "s", edited = true))
        assertEquals(PullAction.Defer, SyncLogic.pullDecision(null, null, "s", edited = true))
    }

    @Test
    fun pushDecisions() {
        assertEquals(PushAction.None, SyncLogic.pushDecision("a", "a"))
        assertEquals(PushAction.None, SyncLogic.pushDecision(null, null))
        assertEquals(PushAction.Put, SyncLogic.pushDecision("a", "b"))
        assertEquals(PushAction.Put, SyncLogic.pushDecision(null, "b"))
        assertEquals(PushAction.Delete, SyncLogic.pushDecision("a", null))
    }

    @Test
    fun whichPathsSync() {
        assertTrue(SyncLogic.isSyncPath("2026-12-09.whorl"))
        assertTrue(SyncLogic.isSyncPath("Notes/Bread.whorl"))
        assertTrue(SyncLogic.isSyncPath("Attachments/2026-12-09-143210.png"))
        assertTrue(SyncLogic.isSyncPath("Attachments/sub/nested.jpg"))
        assertTrue(SyncLogic.isSyncPath(".whorl-lock"))
        assertFalse(SyncLogic.isSyncPath(".history/2026-12-09.whorl/2026-12-09 14.00.00.whorl"))
        assertFalse(SyncLogic.isSyncPath(".sync/log"))
        assertFalse(SyncLogic.isSyncPath(".whorl-lock.part"))
        assertFalse(SyncLogic.isSyncPath("Notes/draft.whorl.tmp"))
        assertFalse(SyncLogic.isSyncPath("scratch.txt"))
        assertFalse(SyncLogic.isSyncPath(".hidden"))
        assertFalse(SyncLogic.isSyncPath("Attachments"))
    }

    @Test
    fun collectsOnlySyncPaths() {
        val root = tmp.newFolder("vault")
        File(root, "2026-12-09.whorl").writeText("day")
        File(root, "Notes").mkdirs()
        File(root, "Notes/Bread.whorl").writeText("note")
        File(root, "Notes/skip.txt").writeText("no")
        File(root, "Attachments").mkdirs()
        File(root, "Attachments/pic.png").writeBytes(byteArrayOf(1, 2, 3))
        File(root, ".history").mkdirs()
        File(root, ".history/old.whorl").writeText("old")
        File(root, ".whorl-lock").writeBytes(byteArrayOf(4))
        assertEquals(
            setOf("2026-12-09.whorl", "Notes/Bread.whorl", "Attachments/pic.png", ".whorl-lock"),
            SyncLogic.collectLocalFiles(root).keys,
        )
    }

    @Test
    fun encodesUrlParts() {
        assertEquals("Notes/Bread%20and%20butter.whorl", SyncLogic.encodePath("Notes/Bread and butter.whorl"))
        assertEquals("My%20Journal", SyncLogic.encodeSegment("My Journal"))
        assertEquals("caf%C3%A9.whorl", SyncLogic.encodeSegment("café.whorl"))
        assertEquals("a-b_c.d~e", SyncLogic.encodeSegment("a-b_c.d~e"))
    }

    @Test
    fun cleartextOnlyForLocalServers() {
        assertTrue(SyncLogic.cleartextAllowed("https://sync.example.com"))
        assertTrue(SyncLogic.cleartextAllowed("http://localhost:8080"))
        assertTrue(SyncLogic.cleartextAllowed("http://127.0.0.1:8080"))
        assertTrue(SyncLogic.cleartextAllowed("http://10.0.2.2:8080"))
        assertFalse(SyncLogic.cleartextAllowed("http://192.168.1.5:8080"))
        assertFalse(SyncLogic.cleartextAllowed("http://sync.example.com"))
        assertFalse(SyncLogic.cleartextAllowed("not a url"))
        assertTrue(SyncLogic.isLocalHost("http://LOCALHOST:8080"))
    }

    @Test
    fun vaultNamesAreChecked() {
        assertTrue(SyncLogic.isValidVaultName("Journal"))
        assertTrue(SyncLogic.isValidVaultName("My Journal 2"))
        assertTrue(SyncLogic.isValidVaultName("a-b_c"))
        assertFalse(SyncLogic.isValidVaultName(""))
        assertFalse(SyncLogic.isValidVaultName("a/b"))
        assertFalse(SyncLogic.isValidVaultName("a.b"))
    }

    @Test
    fun serverPathsStayInsideTheVault() {
        assertTrue(SyncLogic.isSafeRelativePath("Notes/Bread.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("../evil.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("Notes/../../evil.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("/etc/passwd"))
        assertFalse(SyncLogic.isSafeRelativePath(""))
        assertFalse(SyncLogic.isSafeRelativePath("Notes//Bread.whorl"))
    }

    @Test
    fun baseMapRoundTrips() {
        val base = mapOf(
            "2026-12-09.whorl" to "aaa",
            "Notes/Bread and butter.whorl" to "bbb",
        )
        assertEquals(base, SyncLogic.decodeBase(SyncLogic.encodeBase(base)))
        assertEquals(emptyMap<String, String>(), SyncLogic.decodeBase(null))
        assertEquals(emptyMap<String, String>(), SyncLogic.decodeBase("  \nbrokenline"))
    }

    @Test
    fun conflictTitlesFollowSyncMd() {
        val when_ = LocalDateTime.of(2026, 12, 9, 14, 32)
        assertEquals(
            "Bread (conflict Pixel 8 2026-12-09 14.32)",
            SyncLogic.conflictTitle("Bread", "Pixel 8", when_),
        )
        assertEquals(
            "2026-12-09 (conflict Android 2026-12-09 14.32)",
            SyncLogic.conflictTitle("2026-12-09", "  ", when_),
        )
        assertEquals("Bread", SyncLogic.pageTitle("Notes/Bread.whorl", "# Bread\n\nbody"))
        assertEquals("Bread", SyncLogic.pageTitle("Notes/Bread.whorl", "no heading"))
        assertEquals("2026-12-09", SyncLogic.pageTitle("2026-12-09.whorl", "# A heading\n\nbody"))
        assertTrue(SyncLogic.isDayPath("2026-12-09.whorl"))
        assertFalse(SyncLogic.isDayPath("Notes/2026-12-09.whorl"))
    }

    @Test
    fun pagePathOfARef() {
        assertEquals("2026-12-09.whorl", vaultPathOf(PageRef.Day(java.time.LocalDate.of(2026, 12, 9))))
        assertEquals("Notes/Bread.whorl", vaultPathOf(PageRef.Note("Bread.whorl")))
    }
}
