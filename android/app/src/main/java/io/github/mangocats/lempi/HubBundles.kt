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

    /** Tell the hub what is free, for the Export page's check. Quietly
     *  nothing when not a member or the hub is out of reach: the Export page
     *  shows when it last heard, and treats never as needing a yes. */
    fun reportStorage(ctx: Context) {
        val client = MeshClient.forMember(ctx) ?: return
        try {
            client.call("POST", "/member/storage", JSONObject().put("available_bytes", free(ctx)))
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
