package dev.ryanlatimer.whorl

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.time.LocalDate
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
    fun latestListReadsBackTheNamedSystemOnly() {
        val list = """
            version 0.10.0
            linux abc whorl-linux-x86_64.tar.xz
            android DEF whorl-android.apk
            server 012 whorl-server-linux-x86_64.tar.gz
        """.trimIndent()
        assertEquals(Release("0.10.0", "whorl-android.apk", "def"), SyncLogic.parseLatest(list, "android"))
        assertEquals("0.10.0", SyncLogic.parseLatest(list, "server")?.version)
        assertEquals(null, SyncLogic.parseLatest(list, "windows"))
        // A path is not a file name, a malformed version is not a release.
        assertEquals(null, SyncLogic.parseLatest("version 0.10.0\nandroid abc ../evil.apk", "android"))
        assertEquals(null, SyncLogic.parseLatest("version x\nandroid abc whorl-android.apk", "android"))
        assertEquals(null, SyncLogic.parseLatest("android abc whorl-android.apk", "android"))
    }

    @Test
    fun newerVersionsAreNewerByNumber() {
        assertTrue(SyncLogic.isNewerVersion("0.10.0", "0.9.9"))
        assertTrue(SyncLogic.isNewerVersion("1.0.0", "0.99.99"))
        assertFalse(SyncLogic.isNewerVersion("0.9.9", "0.9.9"))
        assertFalse(SyncLogic.isNewerVersion("0.9.9", "0.10.0"))
        assertFalse(SyncLogic.isNewerVersion("soon", "0.9.9"))
        assertFalse(SyncLogic.isNewerVersion("0.10", "0.9.9"))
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
    fun aPushAnswerNeverSkipsAnUnseenChange() {
        // Our pull saw rev 100. Another device writes B (rev 101) before our
        // push of A answers 102. If the saved rev took the push answer's 102,
        // the next pull (since=102) would never see B, and every later push
        // of B would 409 for good. So a push leaves the saved rev at the
        // pull's rev, and one more round confirms it.
        var rev = SyncLogic.revAfterPull(savedRev = 100, changesRev = 100, deferred = false)
        assertEquals(100, rev)
        assertTrue(SyncLogic.anotherRound(pushed = true, stoppedByConflict = false))

        // The confirming pull since 100 sees B (101) and our own A (102), and
        // only a changes answer moves the saved rev, up to 102.
        rev = SyncLogic.revAfterPull(savedRev = rev, changesRev = 102, deferred = false)
        assertEquals(102, rev)
        assertFalse(SyncLogic.anotherRound(pushed = false, stoppedByConflict = false))

        // A push stopped by a 409 also goes another round, whose pull sorts
        // the conflict out.
        assertTrue(SyncLogic.anotherRound(pushed = false, stoppedByConflict = true))

        // While a pull entry is deferred (its page is being edited), the
        // saved rev must not move past it, changes answer or not.
        assertEquals(100, SyncLogic.revAfterPull(savedRev = 100, changesRev = 105, deferred = true))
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
        // No dot parts anywhere, case-sensitive throughout, as on desktop and the server.
        assertFalse(SyncLogic.isSyncPath(".hidden/x.whorl"))
        assertFalse(SyncLogic.isSyncPath("Notes/.draft.whorl"))
        assertFalse(SyncLogic.isSyncPath("Attachments/.cat.png"))
        assertFalse(SyncLogic.isSyncPath("X.WHORL"))
        assertFalse(SyncLogic.isSyncPath("Notes/Bread.Whorl"))
        assertFalse(SyncLogic.isSyncPath("Attachments/cat.png.part"))
        assertFalse(SyncLogic.isSyncPath("Attachments/cat.png.tmp"))
        assertTrue(SyncLogic.isSyncPath("Attachments/cat.PNG.PART"))
        assertFalse(SyncLogic.isSyncPath("Notes/" + "a".repeat(252) + ".whorl"))
        // A backslash in a name would be a path separator to the server (400):
        // one such file must not poison every sync.
        assertFalse(SyncLogic.isSyncPath("Notes/a\\b.whorl"))
        assertFalse(SyncLogic.isSyncPath("Attachments/a\\b.png"))
    }

    @Test
    fun collectsNothingThroughALinkedFolder() {
        val root = tmp.newFolder("vault")
        File(root, "2026-12-09.whorl").writeText("day")
        File(root, "Notes").mkdirs()
        File(root, "Notes/Bread.whorl").writeText("note")
        // A link back to the vault itself must not be walked round and round.
        java.nio.file.Files.createSymbolicLink(File(root, "loop").toPath(), root.toPath())
        assertEquals(
            setOf("2026-12-09.whorl", "Notes/Bread.whorl"),
            SyncLogic.collectLocalFiles(root).keys,
        )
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
        assertEquals("a%2Bb%26c%3Fd%23e%25f", SyncLogic.encodeSegment("a+b&c?d#e%f"))
        assertEquals("%F0%9F%93%93.whorl", SyncLogic.encodeSegment("\uD83D\uDCD3.whorl"))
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
        assertTrue(SyncLogic.cleartextAllowed("http://[::1]:8080"))
        // The host is the part after @: localhost there is not this machine.
        assertFalse(SyncLogic.cleartextAllowed("http://127.0.0.1@sync.example.com"))
    }

    @Test
    fun vaultNamesAreChecked() {
        assertTrue(SyncLogic.isValidVaultName("Journal"))
        assertTrue(SyncLogic.isValidVaultName("My Journal 2"))
        assertTrue(SyncLogic.isValidVaultName("a-b_c"))
        // Letters are letters in any script, as the server and desktop allow.
        assertTrue(SyncLogic.isValidVaultName("Café au lait"))
        assertTrue(SyncLogic.isValidVaultName("日本語"))
        assertFalse(SyncLogic.isValidVaultName(""))
        assertFalse(SyncLogic.isValidVaultName("a/b"))
        assertFalse(SyncLogic.isValidVaultName("a.b"))
        assertFalse(SyncLogic.isValidVaultName("---"))
        assertFalse(SyncLogic.isValidVaultName("   "))
    }

    @Test
    fun serverPathsStayInsideTheVault() {
        assertTrue(SyncLogic.isSafeRelativePath("Notes/Bread.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("../evil.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("Notes/../../evil.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("/etc/passwd"))
        assertFalse(SyncLogic.isSafeRelativePath(""))
        assertFalse(SyncLogic.isSafeRelativePath("Notes//Bread.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("Notes/a\u0000b.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("Notes\\Bread.whorl"))
        assertFalse(SyncLogic.isSafeRelativePath("./Notes/Bread.whorl"))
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
        // A saved base from before the escaping still reads the same way.
        assertEquals(
            mapOf("Notes/Bread and butter.whorl" to "bbb"),
            SyncLogic.decodeBase("bbb Notes/Bread and butter.whorl"),
        )
    }

    @Test
    fun baseMapSurvivesAwkwardPaths() {
        // File names may hold a newline or a literal backslash-n; the stored
        // base must not lose the entry or invent one (a bogus entry would be
        // pushed as a delete of a file that never changed).
        val base = mapOf(
            "Notes/a\nb c.whorl" to "aaa",
            "Notes/a\\nb.whorl" to "bbb",
            "Notes/tab\there.whorl" to "ccc",
            "Notes/trail\\.whorl" to "ddd",
        )
        assertEquals(base, SyncLogic.decodeBase(SyncLogic.encodeBase(base)))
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
        // A day is its ISO date even sealed (no text), and a heading only counts at the start.
        assertEquals("2026-12-09", SyncLogic.pageTitle("2026-12-09.whorl", null))
        assertEquals("Bread", SyncLogic.pageTitle("Bread.whorl", "# Bread\n\nbody"))
        assertEquals("Bread", SyncLogic.pageTitle("Notes/Bread.whorl", "a paragraph\n# Not a title"))
    }

    @Test
    fun pagePathOfARef() {
        assertEquals("2026-12-09.whorl", vaultPathOf(PageRef.Day(java.time.LocalDate.of(2026, 12, 9))))
        assertEquals("Notes/Bread.whorl", vaultPathOf(PageRef.Note("Bread.whorl")))
        assertEquals("Notes/Kitchen/Tins/Cake.whorl", vaultPathOf(PageRef.Note("Kitchen/Tins/Cake.whorl")))
    }

    @Test
    fun folderMarkersSync() {
        assertTrue(SyncLogic.isSyncPath("Notes/Kitchen/.folder"))
        assertTrue(SyncLogic.isSyncPath("Notes/Kitchen/Tins/.folder"))
        assertTrue(SyncLogic.isSyncPath("Deleted/Kitchen/.folder"))
        assertTrue(SyncLogic.isSyncPath("Notes/.folder"))
        assertFalse(SyncLogic.isSyncPath(".folder"))
        assertFalse(SyncLogic.isSyncPath(".history/x/.folder"))
        assertFalse(SyncLogic.isSyncPath("Notes/.sync/.folder"))
        assertFalse(SyncLogic.isSyncPath("Notes/Kitchen/.folders"))
        assertFalse(SyncLogic.isSyncPath("Notes//.folder"))
        assertFalse(SyncLogic.isSyncPath("Notes/Kitchen/.folder/x.whorl"))
    }

    @Test
    fun everyFolderInNotesGetsAMarker() {
        val root = tmp.newFolder("vault")
        File(root, "Notes/Kitchen/Tins").mkdirs()
        File(root, "Notes/Kitchen/Tins/Cake.whorl").writeText("cake")
        File(root, "Notes/Empty").mkdirs()
        File(root, "Notes/.hidden/inner").mkdirs()
        File(root, "Notes/Kept").mkdirs()
        File(root, "Notes/Kept/.folder").createNewFile()
        File(root, "Attachments/sub").mkdirs()
        assertEquals(
            setOf("Notes/Kitchen/.folder", "Notes/Kitchen/Tins/.folder", "Notes/Empty/.folder"),
            SyncLogic.writeFolderMarkers(root).toSet(),
        )
        assertFalse(File(root, "Notes/.folder").exists())
        assertFalse(File(root, "Notes/.hidden/inner/.folder").exists())
        // Written once: they are there now, and they sync, hashed as empty files.
        assertEquals(emptyList<String>(), SyncLogic.writeFolderMarkers(root))
        val hashes = SyncLogic.localHashes(root)
        assertEquals(SyncLogic.sha256Hex(ByteArray(0)), hashes["Notes/Empty/.folder"])
        assertTrue("Notes/Kept/.folder" in hashes)
        assertTrue("Notes/Kitchen/Tins/Cake.whorl" in hashes)
    }

    @Test
    fun aPulledDeleteTakesTheFoldersItEmpties() {
        val root = tmp.newFolder("vault")
        File(root, "Notes/A/B/C").mkdirs()
        File(root, "Notes/A/B/C/x.whorl").writeText("x")
        File(root, "Notes/A/keep.whorl").writeText("k")
        assertTrue(SyncLogic.deleteLocal(root, "Notes/A/B/C/x.whorl"))
        assertFalse(File(root, "Notes/A/B").exists())
        assertTrue(File(root, "Notes/A/keep.whorl").exists())
        // Notes itself and the vault stay, even emptied.
        assertTrue(SyncLogic.deleteLocal(root, "Notes/A/keep.whorl"))
        assertFalse(File(root, "Notes/A").exists())
        assertTrue(File(root, "Notes").isDirectory)
        File(root, "only.whorl").writeText("o")
        File(root, "Notes").delete()
        assertTrue(SyncLogic.deleteLocal(root, "only.whorl"))
        assertTrue(root.isDirectory)
        // Already gone is fine, and a folder holding its marker isn't empty.
        assertTrue(SyncLogic.deleteLocal(root, "Notes/Gone/x.whorl"))
        File(root, "Deleted/Kitchen").mkdirs()
        File(root, "Deleted/Kitchen/.folder").createNewFile()
        File(root, "Deleted/Kitchen/x.whorl").writeText("x")
        assertTrue(SyncLogic.deleteLocal(root, "Deleted/Kitchen/x.whorl"))
        assertTrue(File(root, "Deleted/Kitchen").isDirectory)
        assertTrue(SyncLogic.deleteLocal(root, "Deleted/Kitchen/.folder"))
        assertFalse(File(root, "Deleted/Kitchen").exists())
        assertTrue(File(root, "Deleted").isDirectory)
    }

    @Test
    fun notesInFolders() {
        val root = tmp.newFolder("vault")
        val vault = Vault(root)
        File(root, "Notes/Kitchen/Tins").mkdirs()
        File(root, "Notes/Kitchen/Tins/Cake.whorl").writeText("# Cake\n\nSponge with [[Bread]].\n")
        File(root, "Notes/Bread.whorl").writeText("# Bread\n\nFlour.\n")
        File(root, "Notes/.hidden").mkdirs()
        File(root, "Notes/.hidden/Secret.whorl").writeText("no")
        assertEquals(setOf("Bread.whorl", "Kitchen/Tins/Cake.whorl"), vault.notes().map { it.path }.toSet())
        assertEquals(listOf("Kitchen", "Kitchen/Tins"), vault.folders())
        assertEquals(PageRef.Note("Kitchen/Tins/Cake.whorl"), resolveLink(vault, "cake"))
        assertTrue(vault.index().any { it.ref == PageRef.Note("Kitchen/Tins/Cake.whorl") && "Sponge" in it.text })
        assertEquals("Cake", vault.readNote("Kitchen/Tins/Cake.whorl").first)

        // A rename keeps the folder, and links to it follow.
        assertEquals("Bread.whorl", vault.renameNote("Bread.whorl", "Bread", "Bread"))
        assertEquals("Bread loaf.whorl", vault.renameNote("Bread.whorl", "Bread", "Bread loaf"))
        assertEquals("Kitchen/Tins/Sponge.whorl", vault.renameNote("Kitchen/Tins/Cake.whorl", "Cake", "Sponge"))
        assertTrue("[[Bread loaf]]" in File(root, "Notes/Kitchen/Tins/Sponge.whorl").readText())

        // Moved, in and out, under a free name.
        File(root, "Notes/Kitchen/Bread loaf.whorl").writeText("other")
        assertEquals("Kitchen/Bread loaf 2.whorl", vault.moveNote("Bread loaf.whorl", "Kitchen"))
        assertEquals("Sponge.whorl", vault.moveNote("Kitchen/Tins/Sponge.whorl", ""))
        assertEquals("Sponge.whorl", vault.moveNote("Sponge.whorl", ""))
        assertTrue(vault.newNoteFile("Kitchen/Tins").path.endsWith("Notes/Kitchen/Tins/Untitled.whorl"))
    }

    @Test
    fun foldersAreMadeRenamedAndDeleted() {
        val root = tmp.newFolder("vault")
        val vault = Vault(root)
        assertEquals("Kitchen", vault.createFolder("", "  Kitchen "))
        assertTrue(File(root, "Notes/Kitchen/.folder").exists())
        assertEquals("Kitchen/Tins", vault.createFolder("Kitchen", "Tins"))
        assertTrue(File(root, "Notes/Kitchen/Tins/.folder").exists())
        // Names as desktop makes them: no separators, no leading dot.
        assertEquals("Kitchen/a b", vault.createFolder("Kitchen", "a/b"))
        assertEquals("Kitchen/hidden", vault.createFolder("Kitchen", ".hidden"))
        assertEquals(null, vault.folderName("   "))

        File(root, "Notes/Kitchen/Tins/Cake.whorl").writeText("cake")
        assertEquals("Pantry", vault.renameFolder("Kitchen", "Pantry"))
        assertTrue(File(root, "Notes/Pantry/Tins/Cake.whorl").exists())
        assertTrue(File(root, "Notes/Pantry/.folder").exists())
        vault.createFolder("", "Cellar")
        assertTrue(runCatching { vault.renameFolder("Cellar", "Pantry") }.exceptionOrNull() is VaultProblem)

        // Deleted with everything in it, under a free name.
        File(root, "Deleted/Tins").mkdirs()
        vault.deleteFolder("Pantry/Tins")
        assertTrue(File(root, "Deleted/Tins 2/Cake.whorl").exists())
        assertTrue(File(root, "Deleted/Tins 2/.folder").exists())
        assertFalse(File(root, "Notes/Pantry/Tins").exists())
        File(root, "Notes/Bread.whorl").writeText("b")
        vault.deleteNote("Bread.whorl")
        assertTrue(File(root, "Deleted/Bread.whorl").exists())
        assertFalse("Deleted" in vault.folders())
    }

    @Test
    fun aDayGoesToDeletedUnderAFreeName() {
        val root = tmp.newFolder("vault")
        val vault = Vault(root)
        val day = LocalDate.of(2026, 12, 7)
        File(root, "2026-12-07.whorl").writeText("rained")
        vault.deleteDay(day)
        assertTrue(File(root, "Deleted/2026-12-07.whorl").exists())
        assertFalse(File(root, "2026-12-07.whorl").exists())
        assertFalse(day in vault.days())
        // A second day under that name takes the next free one, as on desktop…
        File(root, "2026-12-07.whorl").writeText("sun later")
        vault.deleteDay(day)
        assertTrue(File(root, "Deleted/2026-12-07 2.whorl").exists())
        // …and deleting a day that isn't there is no error.
        vault.deleteDay(day)
    }

    @Test
    fun theDrawerListsTodayAndTheOpenDayEvenWhenEmpty() {
        val today = LocalDate.of(2026, 12, 11)
        val yesterday = today.minusDays(1)
        val written = listOf(LocalDate.of(2026, 12, 1) to "first", LocalDate.of(2026, 12, 9) to "ninth")
        // Nothing written today or yesterday: both are listed (newest first), the open one too.
        assertEquals(
            listOf(today, yesterday, LocalDate.of(2026, 12, 9), LocalDate.of(2026, 12, 1)),
            drawerDays(written, today, yesterday).map { it.first },
        )
        assertEquals("", drawerDays(written, today, yesterday).first().second)
        // Written today stays once, with its snippet; no day open adds nothing.
        assertEquals(
            listOf(today to "now", LocalDate.of(2026, 12, 9) to "ninth", LocalDate.of(2026, 12, 1) to "first"),
            drawerDays(listOf(today to "now", LocalDate.of(2026, 12, 9) to "ninth", LocalDate.of(2026, 12, 1) to "first"), today, null),
        )
        // Today open and empty, as at launch: listed once (the drawer keys rows by date, so a
        // second one crashed the app).
        assertEquals(listOf(today, LocalDate.of(2026, 12, 9), LocalDate.of(2026, 12, 1)), drawerDays(written, today, today).map { it.first })
    }

    @Test
    fun theDrawerListsFoldersFirstAsATree() {
        fun note(path: String) = NoteInfo(File(path), path, path, null, 0, 0)
        val notes = listOf(note("Loose.whorl"), note("b/In b.whorl"), note("a/x/Deep.whorl"))
        val folders = listOf("a", "a/x", "b", "B2")
        assertEquals(
            listOf("folder:a", "folder:a/x", "note:a/x/Deep.whorl", "folder:b", "note:b/In b.whorl", "folder:B2", "note:Loose.whorl"),
            noteTree(folders, notes, emptySet()).map { it.key },
        )
        assertEquals(listOf(0, 1, 2, 0, 1, 0, 0), noteTree(folders, notes, emptySet()).map { it.depth })
        assertEquals(
            listOf("folder:a", "folder:b", "note:b/In b.whorl", "folder:B2", "note:Loose.whorl"),
            noteTree(folders, notes, setOf("a")).map { it.key },
        )
    }
    @Test
    fun writeBatchesChunkByBytes() {
        // Greedy to the limit; a delete (0) rides along; one huge op goes alone.
        assertEquals(
            listOf(listOf(0, 1), listOf(2, 3), listOf(4), listOf(5)),
            SyncLogic.writeChunks(listOf(6, 6, 6, 0, 100, 1), limit = 12),
        )
        assertEquals(emptyList<List<Int>>(), SyncLogic.writeChunks(emptyList()))
        assertEquals(listOf(listOf(0)), SyncLogic.writeChunks(listOf(5)))
    }

    @Test
    fun etagsNameTheRev() {
        assertEquals("\"rev-42\"", SyncLogic.etagOf(42))
        assertEquals(42L, SyncLogic.revOfEtag("\"rev-42\""))
        assertEquals(0L, SyncLogic.revOfEtag("\"rev-0\""))
        assertEquals(null, SyncLogic.revOfEtag("rev-\""))
        assertEquals(null, SyncLogic.revOfEtag(null))
        assertEquals(null, SyncLogic.revOfEtag(""))
        // The 304 case: polling at the rev the ETag names (SYNC.md).
        assertTrue(SyncLogic.pollNotModified(42, SyncLogic.etagOf(42)))
        assertFalse(SyncLogic.pollNotModified(41, SyncLogic.etagOf(42)))
        assertFalse(SyncLogic.pollNotModified(42, null))
    }

    @Test
    fun batchBodiesAreBase64() {
        val bytes = byteArrayOf(0, 1, 2, 127, -128, -1, 65, 66)
        assertEquals(bytes.toList(), SyncLogic.decodeBase64(SyncLogic.encodeBase64(bytes)).toList())
        assertEquals("", SyncLogic.encodeBase64(ByteArray(0)))
        assertEquals(ByteArray(0).toList(), SyncLogic.decodeBase64("").toList())
    }

    @Test
    fun gzipAnswersComeBackPlain() {
        val plain = "# Bread\n\nFlour and water.\n".repeat(40).toByteArray()
        val compressed = java.io.ByteArrayOutputStream().also { out ->
            java.util.zip.GZIPOutputStream(out).use { it.write(plain) }
        }.toByteArray()
        assertTrue(compressed.size < plain.size)
        assertEquals(plain.toList(), SyncLogic.gunzipIfGzip(compressed, "gzip").toList())
        assertEquals(plain.toList(), SyncLogic.gunzipIfGzip(compressed, "br, gzip").toList())
        assertEquals(compressed.toList(), SyncLogic.gunzipIfGzip(compressed, "identity").toList())
        assertEquals(compressed.toList(), SyncLogic.gunzipIfGzip(compressed, null).toList())
    }
}
