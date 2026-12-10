package io.github.mangocats.lempi

import android.content.Context
import android.os.StatFs
import org.json.JSONObject

/**
 * Music the hub's Export page left for this phone [REQ-AND-235], and what the
 * phone has free to take it.
 *
 * The hub judges a bundle by what its import needs at its peak -- the staged
 * bundle and the copy being placed, about twice the unpacked size -- against
 * what this phone last said it has free. The phone judges again before it
 * fetches, against what is free then, with the same two numbers as
 * `tools/member_bundles.py`: above [CONFIRM_AT] a person must say yes, above
 * [REFUSE_AT] it is not fetched.
 */
object HubBundles {
    const val CONFIRM_AT = 0.80
    const val REFUSE_AT = 0.99

    /** Free space for an import: the smaller of where it is staged and where
     *  its audio is placed [REQ-AND-212]. On a phone without a card they are
     *  one partition; with one, staging stays inside and the audio goes out. */
    fun free(ctx: Context): Long = minOf(StatFs(ctx.cacheDir.path).availableBytes, MusicHome.free(ctx))

    /** `ok`, `confirm` or `refuse`, as the hub reckons it. */
    fun verdict(peak: Long, free: Long): String {
        if (free <= 0) return "refuse"
        val r = peak.toDouble() / free
        return if (r > REFUSE_AT) "refuse" else if (r > CONFIRM_AT) "confirm" else "ok"
    }

    /** A verdict on one offered bundle, the fuller side's ratio, and what it
     *  was judged against, in words. */
    class Judgement(val verdict: String, val ratio: Double, val words: String)

    /**
     * The phone's own check of an offered bundle, against what is free now
     * [REQ-AND-235]. With music on the card and an offer that says what each
     * side needs, each side is judged against its own room [SPEC-WLM-030]:
     * staging inside, placing on the card. Otherwise one volume, the bundle's
     * `peak_bytes` against the smaller free space, as it always was.
     */
    fun judge(ctx: Context, offer: JSONObject): Judgement {
        val staging = offer.optLong("staging_bytes_needed", -1)
        val music = offer.optLong("music_bytes_needed", -1)
        if (MusicHome.onCard(ctx) && staging >= 0 && music >= 0) {
            val inside = StatFs(ctx.cacheDir.path).availableBytes
            val card = MusicHome.free(ctx)
            val r = maxOf(staging.toDouble() / maxOf(inside, 1L), music.toDouble() / maxOf(card, 1L))
            return Judgement(verdict(ratio = r), r, "${mb(staging)} MB staged inside, where ${mb(inside)} MB is free, " +
                "and ${mb(music)} MB placed on the SD card, where ${mb(card)} MB is free")
        }
        val peak = offer.getLong("peak_bytes")
        val free = free(ctx)
        val r = peak.toDouble() / maxOf(free, 1L)
        return Judgement(verdict(peak, free), r, "about ${mb(peak)} MB at its peak, of the ${mb(free)} MB free here")
    }

    private fun verdict(ratio: Double): String =
        if (ratio > REFUSE_AT) "refuse" else if (ratio > CONFIRM_AT) "confirm" else "ok"

    /** Tell the hub what is free, for the Export page's check. Quietly
     *  nothing when not a member or the hub is out of reach: the Export page
     *  shows when it last heard, and treats never as needing a yes.
     *  `available_bytes` is the smaller side, for a hub that knows only it;
     *  with music on the card each side is said as well [SPEC-WLM-030]. */
    fun reportStorage(ctx: Context) {
        val client = MeshClient.forMember(ctx) ?: return
        try {
            val body = JSONObject().put("available_bytes", free(ctx))
                // Which build this is [SPEC-WLM-080]: the hub shows it, and
                // logs a change, so an update is seen from the hub.
                .put("app_version", BuildConfig.VERSION_NAME)
                .put("app_version_code", BuildConfig.VERSION_CODE)
            // Why Android last stopped a fetch, and the last fetch that failed
            // [SPEC-WLM-085]: the hub logs each once, so a stall explains itself.
            HubFetchJob.lastStop(ctx)?.let { body.put("last_stop", it) }
            HubFetchJob.lastFailure(ctx)?.let { body.put("last_failure", it) }
            if (MusicHome.onCard(ctx)) {
                body.put("music_on_card", true)
                    .put("staging_bytes", StatFs(ctx.cacheDir.path).availableBytes)
                    .put("music_bytes", MusicHome.free(ctx))
            }
            client.call("POST", "/member/storage", body)
        } catch (e: Exception) {
            android.util.Log.i("lempi", "could not tell the hub what is free: ${e.message ?: e}")
        }
    }

    /** What the hub has for this phone: `state` is `ready` (with the bundle),
     *  `building` or `needs-confirmation` (on its way), or `none`; `null` when
     *  not a member. Network: never on the main thread. */
    fun offer(ctx: Context): JSONObject? {
        val client = MeshClient.forMember(ctx) ?: return null
        val (s, o) = client.call("GET", "/member/bundle")
        if (s != 200) throw IllegalStateException("the hub answered $s: ${o.optString("error")}")
        return o
    }

    fun mb(b: Long) = (b + 999_999) / 1_000_000
}
