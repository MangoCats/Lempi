package io.github.mangocats.lempi

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.os.SystemClock
import android.util.Log
import androidx.core.app.NotificationCompat

/**
 * Waiting bundles fetched by themselves, on Wi-Fi while charging
 * [SPEC-WLM-050]: for a whole-library member, filling it is the hub building
 * a series and walking away, not a tap per bundle.
 *
 * Android's own scheduler runs it, so it needs no service of Lempi's
 * running and survives a restart (`setPersisted`). Two jobs:
 *
 * - **the hourly look** ([PERIODIC]), whenever the device is on an unmetered
 *   network and charging. For a member that holds the phone selection it is
 *   one question to the hub, answered "fetch from the Mesh screen", and a
 *   fresh report of what is free -- nothing is fetched.
 * - **the follow-up** ([SOON]), scheduled when a series has more to come, so
 *   the next bundle is fetched within a minute or so rather than an hour.
 *
 * A run fetches bundles one after another while it has time: Android stops
 * a job after about ten minutes, so no new bundle is begun after [BEGIN_BY].
 * A bundle is at most 500 MB of audio for that reason (`BATCH_BYTES`). One
 * stopped part-way is fetched whole again next time; the staging goes.
 *
 * What it did is kept ([lastLine]) and shown on the Mesh screen, and said
 * in a quiet notification where notifications are allowed: a fetch no one
 * sees must still leave a trace [GDE-DEP-060].
 */
class HubFetchJob : JobService() {
    @Volatile private var stopped = false

    override fun onStartJob(params: JobParameters): Boolean {
        stopped = false
        Thread({
            val again = try { work() } catch (e: Exception) {
                note(applicationContext, "Fetching from the hub stopped: ${e.message ?: e}")
                false
            }
            jobFinished(params, false)
            if (again && !stopped) soon(applicationContext)
        }, "lempi-hub-fetch").start()
        return true
    }

    /** Android's time is up, or Wi-Fi or power went: the bundle in hand is
     *  dropped and fetched whole another time. */
    override fun onStopJob(params: JobParameters): Boolean {
        stopped = true
        return true
    }

    /** Fetch until nothing is waiting, a person is needed, or time is short.
     *  Whether a follow-up should look again soon. */
    private fun work(): Boolean {
        val began = SystemClock.elapsedRealtime()
        val ctx = applicationContext
        var imported = 0
        while (!stopped) {
            val r = HubFetch.once(ctx) { line -> progress(ctx, line) }
            Log.i(TAG, "hub fetch: ${r.outcome}: ${r.line}")
            when (r.outcome) {
                HubFetch.Outcome.IMPORTED -> {
                    imported++
                    note(ctx, r.line.replaceFirstChar { it.uppercase() } + if (r.more) "; more to come." else ". All fetched.")
                    if (!r.more) return false
                }
                // The hub builds the next once told of the last: ask again shortly.
                HubFetch.Outcome.BUILDING -> if (imported == 0) return true
                // A tapped fetch holds the device's one fetch [SPEC-WLM-055]:
                // step aside, and look again when the follow-up runs.
                HubFetch.Outcome.BUSY -> return true
                HubFetch.Outcome.NOT_MEMBER, HubFetch.Outcome.NOT_WHOLE_LIBRARY -> return false
                HubFetch.Outcome.NONE -> return false
                HubFetch.Outcome.NEEDS_A_PERSON, HubFetch.Outcome.FAILED -> {
                    note(ctx, r.line.replaceFirstChar { it.uppercase() } + ".")
                    return false
                }
            }
            if (SystemClock.elapsedRealtime() - began > BEGIN_BY) return true
            // A moment for the hub to start building the next before asking.
            pause(15_000)
        }
        return true
    }

    private fun pause(ms: Long) {
        val until = SystemClock.elapsedRealtime() + ms
        while (!stopped && SystemClock.elapsedRealtime() < until) Thread.sleep(500)
    }

    companion object {
        private const val TAG = "lempi"
        private const val PERIODIC = 41
        private const val SOON = 42
        private const val NOTE = 43
        private const val CHANNEL = "hub"
        /** No new bundle is begun this long into a run [SPEC-WLM-050]. */
        private const val BEGIN_BY = 5 * 60_000L

        private fun job(ctx: Context, id: Int) = JobInfo.Builder(id, ComponentName(ctx, HubFetchJob::class.java))
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
            .setRequiresCharging(true)
            .setPersisted(true)

        /** The hourly look, for a member of a mesh; once, kept across
         *  restarts. Asked at every start of the app and on joining. */
        fun ensureScheduled(ctx: Context) {
            if (MeshClient.forMember(ctx) == null) return
            val js = ctx.getSystemService(JobScheduler::class.java) ?: return
            if (js.getPendingJob(PERIODIC) != null) return
            js.schedule(job(ctx, PERIODIC).setPeriodic(60 * 60_000L).build())
        }

        /** The next of a series, soon: the hub is building it now. */
        fun soon(ctx: Context) {
            val js = ctx.getSystemService(JobScheduler::class.java) ?: return
            js.schedule(job(ctx, SOON).setMinimumLatency(30_000).build())
        }

        private fun prefs(ctx: Context) = ctx.getSharedPreferences("hubfetch", Context.MODE_PRIVATE)

        /** The last thing an unattended fetch did, and when, for the Mesh screen. */
        fun lastLine(ctx: Context): String? {
            val p = prefs(ctx)
            val line = p.getString("line", null) ?: return null
            val at = p.getLong("at", 0L)
            return "$line (${android.text.format.DateFormat.format("yyyy-MM-dd HH:mm", at)})"
        }

        /** Kept, and shown in the notification where that is allowed. */
        private fun note(ctx: Context, line: String) {
            prefs(ctx).edit().putString("line", line).putLong("at", System.currentTimeMillis()).apply()
            show(ctx, line)
        }

        /** A step under way: shown, not kept. Never an ongoing notification --
         *  a run Android ends part-way would leave one standing. */
        private fun progress(ctx: Context, line: String) = show(ctx, line)

        private fun show(ctx: Context, line: String) {
            val nm = ctx.getSystemService(NotificationManager::class.java) ?: return
            if (!nm.areNotificationsEnabled()) return
            nm.createNotificationChannel(NotificationChannel(CHANNEL, "Music from the hub", NotificationManager.IMPORTANCE_LOW))
            nm.notify(NOTE, NotificationCompat.Builder(ctx, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle("Lempi: music from the hub")
                .setContentText(line)
                .setStyle(NotificationCompat.BigTextStyle().bigText(line))
                .setOnlyAlertOnce(true)
                .build())
        }
    }
}
