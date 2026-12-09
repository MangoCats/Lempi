package io.github.mangocats.lempi

import android.content.Context
import android.os.StatFs
import io.github.mangocats.lempi.ffi.importBundle
import org.json.JSONObject
import java.io.File

/**
 * One waiting bundle fetched and imported with no one at the screen
 * [SPEC-WLM-050]: what lets a whole-library member be filled by the hub
 * building a series and walking away. [HubFetchJob] calls it, on Wi-Fi
 * while charging.
 *
 * The same steps the Mesh screen's **Fetch and import** takes through
 * ImportActivity -- the phone's own check of the room, the zip unpacked as
 * it arrives and hashed on the way, every file checked by the importer,
 * the hub told only of a clean import -- with two differences, both
 * because there is no one to ask:
 *
 * - **Only a bundle that fits without a yes.** One the phone's own check
 *   puts above [HubBundles.CONFIRM_AT] is left for a person on the Mesh
 *   screen, and said so.
 * - **Only for a whole-library member.** The hub says which on every answer
 *   about bundles; any other member fetches from the Mesh screen, as before.
 *
 * A file the import may replace only with the person's leave (one Lempi did
 * not write, [SPEC-PL-098]) is left as it is and counted: the leave is a
 * system dialog, and there is no one to see it. A bundle for a new member
 * brings files Lempi writes itself, so it has none.
 */
object HubFetch {
    enum class Outcome { NOT_MEMBER, NOT_WHOLE_LIBRARY, NONE, BUILDING, BUSY, NEEDS_A_PERSON, IMPORTED, FAILED }

    /** What one try came to, in words, and whether more of a series follows. */
    class Result(val outcome: Outcome, val line: String, val more: Boolean = false)

    /** Room kept free beyond what a step needs, as the Import screen keeps. */
    private const val MARGIN = 64L * 1_000_000

    /**
     * One fetch from the hub at a time on this device, tapped or not
     * [SPEC-WLM-055]. The job and the Mesh screen's Fetch both take it, and
     * neither waits for it: the one that finds it taken steps aside and says
     * what is under way. Until 2026-12-09 only the job took it, and a tap
     * while the job was fetching fetched the same bundle a second time, at
     * once, at half the rate each.
     *
     * In-process is enough: the import screen and the job run in the app's
     * one process. A ReentrantLock rather than `synchronized`, so it can be
     * tried, and held across a screen's worker thread from start to end.
     */
    private val lock = java.util.concurrent.locks.ReentrantLock()

    /** What holds it now, in words, for the screens; null when nothing does. */
    @Volatile var fetching: String? = null
        private set

    /** The bundle under way, as it downloads, and what step it is at -- read
     *  by the Mesh screen every five seconds [SPEC-WLM-075], so progress is seen
     *  whether or not Android shows Lempi's notifications. Null when none. */
    @Volatile var live: Progress? = null
        private set
    @Volatile var phase: String? = null
        private set

    /** Take it for `what`, or false if a fetch is under way. Release with
     *  [end], on the same thread. */
    fun begin(what: String): Boolean {
        if (!lock.tryLock()) return false
        fetching = what
        return true
    }

    fun end() {
        if (!lock.isHeldByCurrentThread) return
        fetching = null
        live = null
        phase = null
        lock.unlock()
    }

    private class NoRoom(message: String) : Exception(message)

    /** A bundle's download as it goes [SPEC-WLM-070]: bytes so far of the
     *  zip, the offer it is (for its place in the series), and the rate. */
    class Progress(val sent: Long, val total: Long, val offer: JSONObject, val bytesPerSecond: Double)

    fun once(ctx: Context, say: (String) -> Unit, progress: (Progress) -> Unit = {}): Result {
        if (!begin("the hub's next bundle, in the background")) {
            return Result(Outcome.BUSY, "a fetch is under way already (${fetching ?: "on this device"})", more = true)
        }
        try {
            return locked(ctx, say, progress)
        } finally {
            end()
        }
    }

    private fun locked(ctx: Context, say: (String) -> Unit, progress: (Progress) -> Unit): Result {
        MeshClient.forMember(ctx) ?: return Result(Outcome.NOT_MEMBER, "not a member of a mesh")
        // What is free now, so the hub's check of the next bundle is current.
        HubBundles.reportStorage(ctx)
        val o = try {
            HubBundles.offer(ctx) ?: return Result(Outcome.NOT_MEMBER, "not a member of a mesh")
        } catch (e: Exception) {
            return Result(Outcome.FAILED, "could not ask the hub: ${e.message ?: e}")
        }
        if (o.optString("holds") != "library") {
            return Result(Outcome.NOT_WHOLE_LIBRARY, "the hub sends this device the phone selection; fetch from the Mesh screen")
        }
        when (o.optString("state")) {
            "ready" -> {}
            "building" -> return Result(Outcome.BUILDING, "the hub is building the next bundle", more = true)
            "needs-confirmation" -> return Result(Outcome.NEEDS_A_PERSON, "a bundle waits for a yes on the hub's Export page")
            else -> return Result(Outcome.NONE, "nothing waiting")
        }
        val j = HubBundles.judge(ctx, o)
        if (j.verdict != "ok") {
            return Result(Outcome.NEEDS_A_PERSON, "left for a person on the Mesh screen: importing it needs ${j.words} " +
                "(${"%.0f".format(100 * j.ratio)}% on the fuller side)")
        }
        return fetch(ctx, o, say, progress)
    }

    private fun fetch(ctx: Context, o: JSONObject, say: (String) -> Unit, progress: (Progress) -> Unit): Result {
        val stamp = o.getString("stamp")
        val series = o.optJSONObject("series")
        val which = if (series != null && series.optInt("of") > 1) "bundle ${series.optInt("batch")} of ${series.optInt("of")}" else "the bundle"
        val more = (series?.optInt("remaining_files") ?: 0) > 0
        fetching = "$which, in the background"
        // A run Android stopped part-way leaves its staging; under the lock,
        // none of these is in use, so every one goes before this begins.
        ctx.cacheDir.listFiles { f -> f.isDirectory && f.name.startsWith("hub-") }?.forEach { it.deleteRecursively() }
        val staging = File(ctx.cacheDir, "hub-$stamp")
        staging.mkdirs()
        try {
            val unpacked = o.optLong("unpacked_bytes")
            if (unpacked > 0) need("unpacking $which", unpacked, staging)
            val client = MeshClient.forMember(ctx) ?: return Result(Outcome.NOT_MEMBER, "not a member of a mesh")
            say("Fetching $which: ${o.optInt("files")} file(s), ${HubBundles.mb(o.optLong("bytes"))} MB…")
            val md = java.security.MessageDigest.getInstance("SHA-256")
            val total = o.optLong("bytes")
            val began = android.os.SystemClock.elapsedRealtime()
            phase = "downloading"
            live = Progress(0, total, o, 0.0)
            val files = client.stream("/member/bundle/$stamp.zip") { raw ->
                // Counted as it arrives, told at most twice a second [SPEC-WLM-070].
                val input = object : java.io.FilterInputStream(raw) {
                    var sent = 0L
                    var told = 0L
                    private fun count(n: Int): Int {
                        if (n > 0) {
                            sent += n
                            val now = android.os.SystemClock.elapsedRealtime()
                            if (now - told >= 500) {
                                told = now
                                val p = Progress(sent, total, o, sent * 1000.0 / maxOf(now - began, 1L))
                                live = p
                                progress(p)
                            }
                        }
                        return n
                    }
                    override fun read(): Int = super.read().also { if (it >= 0) count(1) }
                    override fun read(b: ByteArray, off: Int, len: Int): Int = count(super.read(b, off, len))
                }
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
            if (got != o.optString("sha256")) {
                return Result(Outcome.FAILED, "what arrived is not the bundle the hub built; nothing imported")
            }
            val music = MusicHome.folder(ctx)
            val where = MusicHome.describe(ctx)
            need("placing its audio in $where", File(staging, "audio").walkTopDown().filter { it.isFile }.sumOf { it.length() }, music)
            phase = "checking $files file(s) and placing them in $where"
            say("Checking $files file(s) and placing them in $where…")
            val r = importBundle(File(ctx.filesDir, "library.db").path, staging.path, music.path)
            if (r.refused.isNotEmpty()) {
                return Result(Outcome.FAILED, "the import refused $which, and nothing changed: ${r.refused.joinToString("; ")}")
            }
            // Only a clean import is the hub's to forget [REQ-AND-235]; that
            // word is also what has it build the next of a series.
            val counts = JSONObject().put("imported", r.imported.toLong()).put("already", r.already.toLong())
                .put("replaced", r.replaced.toLong()).put("upgraded", r.upgraded.toLong()).put("reused", r.reused.toLong())
                .put("covers", r.covers.toLong()).put("unattended", true)
            val (s, ack) = client.call("POST", "/member/bundle/$stamp/imported", counts)
            val changed = r.imported > 0u || r.reused > 0u || r.replaced > 0u || r.upgraded > 0u || r.rekeyed > 0u ||
                r.covers > 0u || r.passageCreditsSet > 0u
            if (changed) Lempi.reload()
            val left = if (r.refusedReplacements.isNotEmpty())
                "; ${r.refusedReplacements.size} file(s) Lempi may replace only with your leave were left as they are" else ""
            val damaged = if (r.corrupt.isNotEmpty()) "; ${r.corrupt.size} damaged in transit, not placed" else ""
            if (s != 200) {
                return Result(Outcome.FAILED, "imported ${r.imported} file(s) from $which$left$damaged, but the hub did not " +
                    "take the word ($s ${ack.optString("error")}); it offers the bundle again until it does")
            }
            return Result(Outcome.IMPORTED, "imported ${r.imported} file(s) from $which into $where$left$damaged", more)
        } catch (e: NoRoom) {
            return Result(Outcome.NEEDS_A_PERSON, "not imported, and nothing changed: ${e.message}")
        } catch (e: Exception) {
            return Result(Outcome.FAILED, "fetching $which failed: ${e.message ?: e}", more)
        } finally {
            staging.deleteRecursively()
        }
    }

    /** As the Import screen's: `bytes` and the margin free where `where` is,
     *  or would be. */
    private fun need(what: String, bytes: Long, where: File) {
        var dir: File? = where
        while (dir != null && !dir.exists()) dir = dir.parentFile
        val free = StatFs((dir ?: where).path).availableBytes
        if (bytes + MARGIN > free) {
            throw NoRoom("$what needs ${HubBundles.mb(bytes)} MB and ${HubBundles.mb(MARGIN)} MB to spare, " +
                "and ${HubBundles.mb(free)} MB is free")
        }
    }
}
