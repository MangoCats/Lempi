package io.github.mangocats.lempi

import android.content.Context
import android.net.Uri
import io.github.mangocats.lempi.ffi.Forgotten
import io.github.mangocats.lempi.ffi.WithheldFile
import io.github.mangocats.lempi.ffi.forgetRemoved
import io.github.mangocats.lempi.ffi.withheldFiles
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Music the hub no longer sends to phones, taken off this one [SPEC-PHF-060].
 *
 * The hub's Phone page marks, file by file, what goes to phones. The hub hands
 * this phone the list of files it does not send; the phone finds which of them
 * it holds, and a person decides on the Mesh screen whether to remove them.
 * Nothing is removed without that yes.
 *
 * Removing is three steps: delete each file -- those Lempi put here directly,
 * any other only with the person's leave in Android's own dialog
 * [SPEC-PL-098]; forget the rows of every file now gone, and only those; and
 * tell the hub, so a file ticked again there is sent again. A file the phone
 * would not let go stays catalogued and playable. Plays stay in the history.
 */
object PhoneFiles {
    private fun library(ctx: Context) = File(ctx.filesDir, "library.db").path

    /** Which of the hub's withheld files this phone holds; `null` when not a
     *  member. Network: never on the main thread. */
    fun held(ctx: Context): List<WithheldFile>? {
        val client = MeshClient.forMember(ctx) ?: return null
        val (s, o) = client.call("GET", "/member/phone-files")
        if (s != 200) throw IllegalStateException("the hub answered $s: ${o.optString("error")}")
        val list = o.getJSONArray("not_for_phone")
        val md5s = (0 until list.length()).map { list.getString(it) }
        return if (md5s.isEmpty()) emptyList() else withheldFiles(library(ctx), md5s)
    }

    /**
     * Delete what may be deleted without asking: through the media store,
     * which lets Lempi remove what it placed, or directly where the media
     * store does not list the file. What needs the person's leave is
     * returned with its media-store item, for one system dialog.
     */
    fun deleteOwn(ctx: Context, files: List<WithheldFile>): Pair<Int, List<Uri>> {
        var deleted = 0
        val needLeave = mutableListOf<Uri>()
        for (f in files) {
            val file = File(f.path)
            if (!file.exists()) { deleted++; continue }
            val uri = mediaUri(ctx, f.path)
            try {
                if (uri != null) ctx.contentResolver.delete(uri, null, null) else file.delete()
            } catch (e: SecurityException) {
                // RecoverableSecurityException among them: not Lempi's to delete.
            }
            when {
                !file.exists() -> deleted++
                uri != null -> needLeave.add(uri)
            }
        }
        return deleted to needLeave
    }

    /** Forget the rows of every file that is gone, ask the player to rebuild,
     *  and tell the hub what went. Network: never on the main thread. */
    fun finish(ctx: Context, md5s: List<String>): Pair<Forgotten, String> {
        val f = forgetRemoved(library(ctx), md5s)
        val player = if (f.forgotten.isEmpty()) "" else when (Lempi.reload()) {
            null -> " The player takes this up when it starts."
            in 200..299 -> " The player is rebuilding its choices without them."
            else -> " The player takes this up at its next start."
        }
        val hub = try {
            val client = MeshClient.forMember(ctx)
            if (client == null || f.forgotten.isEmpty()) "" else {
                val (s, o) = client.call("POST", "/member/phone-files/removed",
                    JSONObject().put("removed", JSONArray(f.forgotten)))
                if (s == 200) " The hub knows they are gone." else " The hub could not be told (${s}: ${o.optString("error")})."
            }
        } catch (e: Exception) {
            " The hub could not be told: ${e.message ?: e}."
        }
        return f to (player + hub)
    }

    fun mb(files: List<WithheldFile>) = HubBundles.mb(files.sumOf { it.size.toLong() })
}
