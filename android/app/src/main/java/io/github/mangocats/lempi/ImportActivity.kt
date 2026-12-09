package io.github.mangocats.lempi

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.StatFs
import android.provider.OpenableColumns
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import io.github.mangocats.lempi.ffi.ImportSummary
import io.github.mangocats.lempi.ffi.LempiException
import io.github.mangocats.lempi.ffi.RefusedReplacement
import io.github.mangocats.lempi.ffi.importBundle
import java.io.File

/**
 * Import a bundle from Vipunen [REQ-AND-230], by either route it can take:
 *
 * - a `.zip` from the share sheet (SEND), "Open with" (VIEW), or the file
 *   picker ([PICK_ZIP]);
 * - an unpacked bundle folder, from the folder picker ([PICK_FOLDER]).
 *
 * Either way the bundle is copied into private staging first -- only
 * `payload.json` (or its parts), `audio/...` and `covers/...`, and nothing whose name climbs
 * out of the folder -- and handed to the player library, which verifies every
 * file against Vipunen's byte hash before placing it in `Music/Lempi/`
 * [REQ-AND-210]. Each step first checks there is room for it, and refuses
 * rather than failing part-way. Staging is removed afterwards, and the running
 * player is asked to rebuild its choices so the new music can be picked.
 */
class ImportActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var log: TextView
    /** Shown once the screen has nothing more to do: it reads as finished,
     *  not as stuck -- which it did, with its last line a report (2026-10-17). */
    private lateinit var close: Button

    /**
     * A bundle kept staged while the user is asked for leave to replace files
     * the app did not create [SPEC-PL-098]: the staging folder, and each
     * refused replacement with the media-store item it is to be written to.
     */
    private var pendingStaging: File? = null
    private var pending: List<Pair<RefusedReplacement, Uri>> = emptyList()

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        title = "Import a bundle"
        log = TextView(this).apply { setPadding(32, 32, 32, 32); textSize = 15f }
        close = Button(this).apply { text = "Close"; visibility = View.GONE; setOnClickListener { finish() } }
        setContentView(fitBars(ScrollView(this).apply {
            addView(LinearLayout(this@ImportActivity).apply {
                orientation = LinearLayout.VERTICAL
                addView(log)
                addView(close)
            })
        }))
        if (saved != null) return
        val i = intent
        when (i.action) {
            // The untyped form: the typed one is Android 13, and the floor is 11.
            @Suppress("DEPRECATION")
            Intent.ACTION_SEND -> (i.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))?.let { importWith(fromZip(it)) }
                ?: say("Nothing was shared.")
            Intent.ACTION_VIEW -> i.data?.let { importWith(fromZip(it)) } ?: say("Nothing to open.")
            // Both names a zip goes by, as the manifest's share and open
            // filters already take: Windows calls it x-zip-compressed, and a
            // zip downloaded from the hub keeps that name. Asking for
            // application/zip alone greyed such a file out in the picker
            // (Galaxy Tab A11+, 2026-12-09).
            PICK_ZIP -> startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/zip", "application/x-zip-compressed")), REQ_ZIP)
            PICK_FOLDER -> startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), REQ_FOLDER)
            SCAN -> { title = "Music on the phone"; scan() }
            FROM_HUB -> {
                title = "Music from the hub"
                val stamp = i.getStringExtra(EXTRA_STAMP) ?: run { say("Which bundle? None was named."); return }
                importWith(fromHub(stamp, i.getLongExtra(EXTRA_UNPACKED, 0L), i.getStringExtra(EXTRA_SHA256) ?: ""),
                    hub = "a bundle tapped on the Mesh screen") { r ->
                    // [REQ-AND-235]: only a clean import is the hub's to forget.
                    if (r.refused.isEmpty()) acknowledge(stamp, r)
                }
            }
            else -> say("Share a bundle's .zip with Lempi, or choose one from Lempi's menu.")
        }
    }

    @Deprecated("Activity's own result handling; this app has no AndroidX")
    override fun onActivityResult(code: Int, result: Int, data: Intent?) {
        if (code == REQ_WRITE) {
            writeGranted(result == RESULT_OK)
            return
        }
        val uri = data?.data
        if (result != RESULT_OK || uri == null) {
            finish()
            return
        }
        importWith(if (code == REQ_ZIP) fromZip(uri) else fromFolder(uri))
    }

    private fun say(line: String) = main.post { log.append(line + "\n") }

    /**
     * Stage on a worker thread, import, report. Staging is removed afterwards,
     * unless the user is being asked for leave to replace files with it.
     */
    private fun importWith(stageInto: (File) -> Unit, hub: String? = null, after: ((ImportSummary) -> Unit)? = null) {
        Thread({
            // A bundle from the hub takes the device's one fetch [SPEC-WLM-055]:
            // if the background job holds it, this tap is not a second download
            // of the same bundle -- it says what is under way and leaves it.
            if (hub != null && !HubFetch.begin(hub)) {
                say("Already being fetched: ${HubFetch.fetching ?: "a bundle from the hub"}.")
                say("Nothing is fetched twice; the series continues by itself, on Wi-Fi while charging.")
                finished("Nothing more to do here.")
                return@Thread
            }
            val staging = File(cacheDir, "import-${System.currentTimeMillis()}")
            var keep = false
            try {
                say("Unpacking…")
                staging.mkdirs()
                stageInto(staging)
                // The card while one is mounted, unless the person chose this
                // device [REQ-AND-212] -- and the screen says which.
                val music = MusicHome.folder(this)
                val where = MusicHome.describe(this)
                // Before anything is placed: the audio staged is at most what
                // placing it can need. Files the phone holds already take no
                // room, so this can refuse a bundle that would have fitted --
                // never the other way round.
                need("placing its audio in $where", bytesUnder(File(staging, "audio")), music)
                say("Checking every file against Vipunen's record, then placing it in $where…")
                val r = importBundle(File(filesDir, "library.db").path, staging.path, music.path)
                report(r)
                after?.invoke(r)
                val changed = r.imported > 0u || r.reused > 0u || r.replaced > 0u || r.upgraded > 0u || r.rekeyed > 0u ||
                    r.covers > 0u || r.passageCreditsSet > 0u
                val reloaded = changed && reload()
                keep = askToReplace(staging, r.refusedReplacements)
                // Asking leave goes on in the system's dialog; [writeGranted] ends it.
                if (!keep) finished(when {
                    r.refused.isNotEmpty() -> "Done. Nothing was changed."
                    reloaded -> "Done — the music is in Lempi, and the player can choose it within a few seconds."
                    changed -> "Done — the music is in Lempi."
                    else -> "Done. Nothing here needed changing."
                })
            } catch (e: NoRoom) {
                say("\nNot imported, and nothing changed: ${e.message}")
                finished("Stopped. Nothing was changed.")
            } catch (e: LempiException) {
                say("\nImport failed: ${e.message}")
                finished("Stopped.")
            } catch (e: Exception) {
                say("\nImport failed: $e")
                finished("Stopped.")
            } finally {
                if (!keep) staging.deleteRecursively()
                if (hub != null) HubFetch.end()
            }
        }, "lempi-import").start()
    }

    /**
     * [SPEC-PL-098]: Android will not let the app replace a file it did not
     * create -- every song it found on the phone -- but the user can allow it,
     * item by item, in the system's own dialog. Each refused file is found in
     * the media store; if all are, the dialog is shown and staging kept for
     * [writeGranted]. Returns whether it was.
     */
    private fun askToReplace(staging: File, refused: List<RefusedReplacement>): Boolean {
        if (refused.isEmpty()) return false
        val found = refused.mapNotNull { r -> mediaUri(r.held)?.let { r to it } }
        if (found.size < refused.size) {
            say("\n${refused.size - found.size} file(s) could not be found in the phone's media store, so leave to replace them cannot be asked.")
        }
        if (found.isEmpty()) return false
        pendingStaging = staging
        pending = found
        val request = MediaStore.createWriteRequest(contentResolver, found.map { it.second })
        main.post {
            say("\nAsking leave to replace ${found.size} file(s) Lempi did not create…")
            @Suppress("DEPRECATION")
            startIntentSenderForResult(request.intentSender, REQ_WRITE, null, 0, 0, 0)
        }
        return true
    }

    /** The media-store item for a file path: [mediaUri] in MediaItems.kt. */
    private fun mediaUri(path: String): Uri? = mediaUri(this, path)

    /**
     * The user's answer. Allowed: each replacement is written through the
     * media store, which honours the leave just given, and the same bundle is
     * imported again, which checks the bytes and brings the catalogue up to
     * date. Refused: nothing changes. Staging is removed either way.
     */
    private fun writeGranted(allowed: Boolean) {
        val staging = pendingStaging ?: return
        val items = pending
        pendingStaging = null
        pending = emptyList()
        if (!allowed) {
            say("Not allowed, so those files are left as they were.")
            staging.deleteRecursively()
            finished("Done.")
            return
        }
        Thread({
            try {
                var written = 0
                for ((r, uri) in items) {
                    contentResolver.openOutputStream(uri, "wt")?.use { out ->
                        File(r.staged).inputStream().use { it.copyTo(out) }
                        written++
                    } ?: say("  • could not open ${r.held} for writing")
                }
                say("Replaced with your leave: $written. Checking them…")
                val music = MusicHome.folder(this)
                val again = importBundle(File(filesDir, "library.db").path, staging.path, music.path)
                val still = again.refusedReplacements.size
                say(if (still == 0) "Every replaced file is Vipunen's, and Lempi's record of it agrees."
                    else "$still file(s) are still not Vipunen's bytes.")
                finished(if (reload()) "Done — the player can choose them within a few seconds." else "Done.")
            } catch (e: Exception) {
                say("\nReplacing failed: $e")
                finished("Stopped.")
            } finally {
                staging.deleteRecursively()
            }
        }, "lempi-replace").start()
    }

    private fun report(r: ImportSummary) {
        if (r.refused.isNotEmpty()) {
            say("\nRefused, and nothing changed:")
            r.refused.forEach { say("  • $it") }
            return
        }
        say("\nImported ${r.imported}.")
        if (r.already > 0u) say("Already here: ${r.already}.")
        if (r.replaced > 0u) say("Rewritten by Vipunen since, and replaced where they lie: ${r.replaced}.")
        if (r.upgraded > 0u) say("Found on the phone already, and now given Vipunen's data where they lie: ${r.upgraded}.")
        if (r.rekeyed > 0u) say("Renamed to Vipunen's new signature for the same audio: ${r.rekeyed}.")
        if (r.reused > 0u) say("Already on the phone, and bound rather than copied again: ${r.reused}.")
        // [SPEC-PL-108]: a track Vipunen has re-identified since, corrected here.
        if (r.passageCreditsSet > 0u) say("Tracks re-identified on Vipunen, and corrected here: ${r.passageCreditsSet}.")
        if (r.passageCreditsUnmatched.isNotEmpty()) say("Files whose tracks were re-cut on Vipunen, so their " +
            "re-identified tracks could not be matched here: ${r.passageCreditsUnmatched.size}.")
        if (r.releases > 0u) say("Albums described: ${r.releases}, with ${r.covers} cover picture(s).")
        listOf(
            "Damaged in transit, not placed" to r.corrupt,
            "Rewritten by Vipunen, but the phone would not let it be replaced" to r.notReplaced,
            "Changed on the phone since it was found, left as it is" to r.changedSinceScan,
            "Not in the bundle" to r.missing,
            "No byte hash to check against, not placed" to r.unverifiable,
            "A different file already has this name, left alone" to r.conflicts,
            "A path outside the music folder, refused" to r.unsafePaths,
            "Cover pictures damaged in transit, not stored" to r.badCovers,
        ).forEach { (what, list) ->
            if (list.isNotEmpty()) {
                say("\n$what (${list.size}):")
                list.forEach { say("  • $it") }
            }
        }
    }

    /** Ask the player to rebuild its choices; whether it took the request. */
    private fun reload(): Boolean {
        val code = Lempi.reload()
        say(when (code) {
            null -> "\nThe player is not running; the new music is picked up when it starts."
            in 200..299 -> "\nThe player is rebuilding its choices to include it."
            else -> "\nThe player did not accept the reload ($code); it will include it at its next start."
        })
        return code in 200..299
    }

    /** The last line, and the way out. */
    private fun finished(line: String) {
        main.post {
            log.append("\n$line\n")
            close.visibility = View.VISIBLE
        }
    }

    /** Look for music already on the phone [REQ-AND-260]. */
    private fun scan() {
        Thread({
            try {
                say("Looking through the phone's music…")
                val r = Found.scan(this)
                say("\nLooked at ${r.lookedAt} file(s) not yet in Lempi.")
                if (r.rebound > 0u) say("Found where they had moved to: ${r.rebound}.")
                say("Added as tags-only (playable; named by their tags, no MusicBrainz data yet): ${r.tagsOnly}.")
                if (r.duplicates > 0u) say("Second copies of music Lempi already has, left alone: ${r.duplicates}.")
                if (r.retired > 0u) say("Removed, as not in a Music folder or a second copy: ${r.retired}.")
                if (r.hashed > 0u) say("Files Lempi had, fingerprinted now: ${r.hashed}.")
                if (r.identified > 0u) say("Found music identified by its audio: ${r.identified}.")
                if (r.unreadable.isNotEmpty()) {
                    say("\nCould not be read as audio (${r.unreadable.size}):")
                    r.unreadable.forEach { say("  • $it") }
                }
                val reloaded = (r.rebound > 0u || r.tagsOnly > 0u || r.retired > 0u || r.identified > 0u) && reload()
                finished(if (reloaded) "Done — the player can choose what was found within a few seconds." else "Done.")
            } catch (e: LempiException) {
                say("\nScan failed: ${e.message}")
                finished("Stopped.")
            }
        }, "lempi-scan").start()
    }

    /** Too little free space for a step of the import; nothing was changed. */
    private class NoRoom(message: String) : Exception(message)

    /**
     * Refuse, before starting, a step that would run out of space part-way:
     * `bytes` plus a margin must be free on the volume holding `where` (or its
     * nearest existing ancestor, since `Music/Lempi` may not exist yet).
     */
    private fun need(what: String, bytes: Long, where: File) {
        var dir: File? = where
        while (dir != null && !dir.exists()) dir = dir.parentFile
        val free = StatFs((dir ?: where).path).availableBytes
        if (bytes + MARGIN > free) {
            throw NoRoom("$what needs ${mb(bytes)} MB and ${mb(MARGIN)} MB to spare, and ${mb(free)} MB is free.")
        }
    }

    private fun mb(b: Long) = (b + 999_999) / 1_000_000

    private fun bytesUnder(dir: File): Long = dir.walkTopDown().filter { it.isFile }.sumOf { it.length() }

    /** A bundle's `.zip`: `payload.json`, `audio/...` and `covers/...` only. */
    private fun fromZip(uri: Uri): (File) -> Unit = { staging ->
        val size = contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst() && !c.isNull(0)) c.getLong(0) else null
        }
        // At least its own size unpacked: an audio bundle is stored, and a
        // data-only one is deflated and unpacks to about ten times it
        // [SPEC-PL-095]. So this is a first check, and each entry below keeps
        // the margin free as well.
        if (size != null) need("unpacking the bundle", size, staging)
        val input = contentResolver.openInputStream(uri) ?: throw IllegalStateException("cannot open $uri")
        val files = unzipBundle(input, staging) { name, bytes -> need("unpacking $name", bytes, staging) }
        say("Unpacked $files file(s).")
    }

    /**
     * A bundle the hub's Export page left for this phone [REQ-AND-235],
     * unpacked as it downloads, so the zip itself never takes room here. It
     * is hashed on the way through, and nothing is imported unless that is
     * the hash the hub offered: the unpacking may already have started, but
     * staging is all it has touched.
     */
    private fun fromHub(stamp: String, unpacked: Long, sha256: String): (File) -> Unit = { staging ->
        if (unpacked > 0) need("unpacking the bundle", unpacked, staging)
        val client = MeshClient.forMember(this) ?: throw IllegalStateException("this phone is not a member of a mesh")
        val md = java.security.MessageDigest.getInstance("SHA-256")
        say("Fetching from the hub and unpacking as it arrives…")
        val files = client.stream("/member/bundle/$stamp.zip") { input ->
            val hashed = java.security.DigestInputStream(input, md)
            // The unzip closes what it reads; the rest of the zip -- its
            // directory -- must still be read to be hashed.
            val kept = object : java.io.FilterInputStream(hashed) { override fun close() {} }
            val n = unzipBundle(kept, staging) { name, bytes -> need("unpacking $name", bytes, staging) }
            val rest = ByteArray(1 shl 16)
            while (hashed.read(rest) >= 0) { /* to the end, for the hash */ }
            n
        }
        val got = md.digest().joinToString("") { "%02x".format(it) }
        if (sha256.isNotEmpty() && got != sha256) {
            throw IllegalStateException("what arrived is not the bundle the hub built; nothing imported")
        }
        say("Unpacked $files file(s).")
    }

    /** Tell the hub the bundle is in, so it lets the zip go [REQ-AND-235]. */
    private fun acknowledge(stamp: String, r: ImportSummary) {
        try {
            val client = MeshClient.forMember(this) ?: return
            val counts = org.json.JSONObject().put("imported", r.imported.toLong()).put("already", r.already.toLong())
                .put("replaced", r.replaced.toLong()).put("upgraded", r.upgraded.toLong()).put("reused", r.reused.toLong())
                .put("covers", r.covers.toLong())
            val (s, o) = client.call("POST", "/member/bundle/$stamp/imported", counts)
            say(if (s == 200) "The hub has been told; it lets the bundle go." else "The hub did not take the word: $s ${o.optString("error")}")
            // [SPEC-WLM-050]: the hub builds the next of the series on that
            // word; the follow-up job fetches it, so one tap starts the rest.
            // Until 2026-12-09 only a bundle the job fetched did, and after a
            // tapped first bundle the second waited for the hourly look.
            if (s == 200 && intent.getBooleanExtra(EXTRA_SERIES_FOLLOWS, false)) {
                // A transfer on Android 14 and later [SPEC-WLM-070], if this
                // screen is still in view for Android to allow it; the short
                // jobs otherwise.
                val refused = HubFetchJob.transfer(applicationContext)
                if (refused == null) {
                    say("The rest of the series follows by itself, as a transfer; its progress is on the Mesh screen " +
                        "and in the notification.")
                } else {
                    HubFetchJob.soon(applicationContext)
                    say("The rest of the series follows by itself, on Wi-Fi while charging " +
                        "(not as a transfer: $refused).")
                }
            }
        } catch (e: Exception) {
            say("Imported, but the hub could not be told (${e.message ?: e}); it offers the bundle again until it is.")
        }
    }

    /** An unpacked bundle folder, chosen in the folder picker. */
    private fun fromFolder(tree: Uri): (File) -> Unit = { staging ->
        need("copying the bundle", sizeOfTree(tree, DocumentsContract.getTreeDocumentId(tree), ""), staging)
        val files = copyTree(tree, DocumentsContract.getTreeDocumentId(tree), staging, "")
        say("Copied $files file(s).")
    }

    /** What [copyTree] would copy, in bytes. */
    private fun sizeOfTree(tree: Uri, docId: String, prefix: String): Long {
        var n = 0L
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, docId)
        val cols = arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE, DocumentsContract.Document.COLUMN_SIZE)
        contentResolver.query(children, cols, null, null, null)?.use { c ->
            while (c.moveToNext()) {
                val rel = prefix + c.getString(1)
                if (c.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                    if (bundleDir(rel)) n += sizeOfTree(tree, c.getString(0), "$rel/")
                } else if (bundleEntryWanted(rel) && !c.isNull(3)) {
                    n += c.getLong(3)
                }
            }
        }
        return n
    }

    /** A folder of a bundle that is copied: its audio, and its covers. */
    private fun bundleDir(rel: String) =
        rel == "audio" || rel.startsWith("audio/") || rel == "covers" || rel.startsWith("covers/")

    private fun copyTree(tree: Uri, docId: String, staging: File, prefix: String): Int {
        var n = 0
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, docId)
        val cols = arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME, DocumentsContract.Document.COLUMN_MIME_TYPE)
        contentResolver.query(children, cols, null, null, null)?.use { c ->
            while (c.moveToNext()) {
                val id = c.getString(0)
                val name = c.getString(1)
                val rel = prefix + name
                if (c.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                    if (bundleDir(rel)) n += copyTree(tree, id, staging, "$rel/")
                } else if (bundleEntryWanted(rel)) {
                    val out = File(staging, rel)
                    out.parentFile?.mkdirs()
                    contentResolver.openInputStream(DocumentsContract.buildDocumentUriUsingTree(tree, id))
                        ?.use { i -> out.outputStream().use { i.copyTo(it) } }
                    n++
                }
            }
        }
        return n
    }

    companion object {
        const val PICK_ZIP = "io.github.mangocats.lempi.PICK_ZIP"
        const val PICK_FOLDER = "io.github.mangocats.lempi.PICK_FOLDER"
        const val SCAN = "io.github.mangocats.lempi.SCAN"
        /** A bundle the hub left for this phone [REQ-AND-235]. */
        const val FROM_HUB = "io.github.mangocats.lempi.FROM_HUB"
        const val EXTRA_STAMP = "stamp"
        const val EXTRA_UNPACKED = "unpacked"
        const val EXTRA_SHA256 = "sha256"
        /** More of a whole-library series follows this bundle [SPEC-WLM-050]. */
        const val EXTRA_SERIES_FOLLOWS = "series_follows"
        private const val REQ_ZIP = 1
        private const val REQ_FOLDER = 2
        private const val REQ_WRITE = 3
        /** Room kept free beyond what a step needs, for the database and the system. */
        private const val MARGIN = 64L * 1_000_000
    }
}
