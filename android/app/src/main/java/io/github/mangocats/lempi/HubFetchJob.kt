package io.github.mangocats.lempi

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import android.os.SystemClock
import android.util.Log
import androidx.core.app.NotificationCompat

/**
 * Waiting bundles fetched with no one at the screen [SPEC-WLM-050]: for a
 * whole-library member, filling it is the hub building a series and walking
 * away, not a tap per bundle. Three jobs, all run by Android's own scheduler:
 *
 * - **the transfer** ([TRANSFER], Android 14 and later) [SPEC-WLM-070]: one
 *   user-initiated data transfer, started by a tap on the Mesh screen while
 *   the screen is visible, as Android requires. It fetches bundle after
 *   bundle until the series is done or a person is needed -- for hours if
 *   it must, and again after Android stops it [SPEC-WLM-085] -- with its
 *   progress in a notification Android
 *   insists on. Measured 2026-12-09: the chain of short jobs below stalled
 *   each time a run ended (16:56, 17:30), its 30 s follow-up never running.
 * - **the hourly look** ([PERIODIC]), on an unmetered network while charging,
 *   kept across a restart. For a member holding the phone selection it is
 *   one question to the hub and a fresh report of what is free.
 * - **the follow-up** ([SOON]), Android 11 to 13 only now, when a series has
 *   more to come. Each such run begins no bundle after [BEGIN_BY], since
 *   Android stops an ordinary job after about ten minutes.
 *
 * What it did is kept ([lastLine]) and shown on the Mesh screen, and in the
 * notification: a fetch no one sees must still leave a trace [GDE-DEP-060].
 */
class HubFetchJob : JobService() {
    @Volatile private var stopped = false

    override fun onStartJob(params: JobParameters): Boolean {
        stopped = false
        val transfer = params.jobId == TRANSFER
        // A user-initiated transfer must show its notification at once, or
        // Android stops it [SPEC-WLM-070].
        if (transfer && Build.VERSION.SDK_INT >= 34) {
            channel(applicationContext)
            setNotification(params, NOTE, notification(applicationContext, "Starting…", null),
                JOB_END_NOTIFICATION_POLICY_DETACH)
        }
        Thread({
            val again = try { work(transfer) } catch (e: Exception) {
                failed(applicationContext, "the fetch job failed: ${e.message ?: e}")
                note(applicationContext, "Fetching from the hub stopped: ${e.message ?: e}")
                false
            }
            jobFinished(params, false)
            if (again && !stopped && !transfer) soon(applicationContext)
        }, "lempi-hub-fetch").start()
        return true
    }

    /**
     * Android's time is up, or Wi-Fi or power went: the bundle in hand is
     * dropped and fetched whole another time. Why, and the device's state,
     * is kept and told to the hub [SPEC-WLM-085] -- 2026-12-09 the tablet's
     * transfer stopped at 18:58 and nothing anywhere said why.
     *
     * The transfer asks to be run again, as the short jobs always have, unless
     * the person stopped it. Until 2026-12-09 it did not, and the same stop
     * left the series waiting 90 min for a tap.
     */
    override fun onStopJob(params: JobParameters): Boolean {
        stopped = true
        val ctx = applicationContext
        val code = if (Build.VERSION.SDK_INT >= 31) params.stopReason else -1
        val why = stopWords(code)
        val byPerson = code == JobParameters.STOP_REASON_USER || code == JobParameters.STOP_REASON_CANCELLED_BY_APP
        val again = params.jobId != TRANSFER || !byPerson
        val state = deviceState(ctx)
        prefs(ctx).edit().putString("stop", org.json.JSONObject()
            .put("at", java.time.Instant.now().toString()).put("job", jobName(params.jobId))
            .put("code", code).put("why", why).put("state", state).put("again", again).toString()).apply()
        Log.i(TAG, "hub fetch stopped by Android: ${jobName(params.jobId)}: $why ($state)")
        if (params.jobId == TRANSFER) note(ctx, if (again) "Paused: $why ($state). It goes on by itself when Android allows."
            else "Stopped: $why. Tap Fetch on the Mesh screen to go on.")
        // Told now if the network still allows; otherwise with the next report.
        Thread({ HubBundles.reportStorage(ctx) }, "lempi-hub-stop").start()
        return again
    }

    /** Fetch until nothing is waiting, a person is needed, or -- for the
     *  short jobs -- time is short. Whether a follow-up should look soon. */
    private fun work(transfer: Boolean): Boolean {
        val began = SystemClock.elapsedRealtime()
        val ctx = applicationContext
        var imported = 0
        var failingSince = 0L
        var retryIn = RETRY_FIRST
        var waitedSince = 0L
        while (!stopped) {
            if (transfer) lowBattery(ctx)?.let { note(ctx, it); return false }
            val r = HubFetch.once(ctx, { line -> if (transfer) live(ctx, line, null) else progress(ctx, line) }) { p ->
                if (transfer) live(ctx, "", p)
            }
            Log.i(TAG, "hub fetch: ${r.outcome}: ${r.line}")
            when (r.outcome) {
                HubFetch.Outcome.IMPORTED -> {
                    imported++
                    failingSince = 0L
                    retryIn = RETRY_FIRST
                    waitedSince = 0L
                    note(ctx, r.line.replaceFirstChar { it.uppercase() } + if (r.more) "; more to come." else ". All fetched.")
                    if (!r.more) return false
                }
                // The hub builds the next once told of the last; a tap may hold
                // the device's one fetch [SPEC-WLM-055]. The transfer waits,
                // for up to [WAIT_AT_MOST]; a short job leaves it to its follow-up.
                HubFetch.Outcome.BUILDING, HubFetch.Outcome.BUSY -> {
                    if (!transfer) { if (imported == 0 || r.outcome == HubFetch.Outcome.BUSY) return true }
                    else {
                        if (waitedSince == 0L) waitedSince = SystemClock.elapsedRealtime()
                        if (SystemClock.elapsedRealtime() - waitedSince > WAIT_AT_MOST) {
                            note(ctx, "Stopped: the hub has been building the next bundle for 15 min. " +
                                "Look at its Export page, then tap Fetch again.")
                            return false
                        }
                        live(ctx, if (r.outcome == HubFetch.Outcome.BUSY) "Waiting: ${r.line}." else
                            "The hub is building the next bundle…", null)
                    }
                }
                HubFetch.Outcome.NOT_MEMBER, HubFetch.Outcome.NOT_WHOLE_LIBRARY, HubFetch.Outcome.NONE -> {
                    if (transfer && imported > 0) note(ctx, "Done: $imported bundle(s) fetched; nothing more waiting.")
                    return false
                }
                HubFetch.Outcome.NEEDS_A_PERSON -> {
                    note(ctx, r.line.replaceFirstChar { it.uppercase() } + ".")
                    return false
                }
                // A network failure: kept for the hub [SPEC-WLM-085], and the
                // transfer tries again, ever less often, for [RETRY_FOR]
                // [SPEC-WLM-070]. Five tries 30 s apart, until 2026-12-09, were
                // nearly spent by one bundle: four downloads of bundle 25
                // dropped part-way, and the fifth was the last allowed.
                HubFetch.Outcome.FAILED -> {
                    failed(ctx, r.line)
                    val now = SystemClock.elapsedRealtime()
                    if (failingSince == 0L) failingSince = now
                    if (!transfer || now - failingSince > RETRY_FOR) {
                        note(ctx, r.line.replaceFirstChar { it.uppercase() } +
                            if (transfer) ". Stopped after failing for ${RETRY_FOR / 3_600_000} h; tap Fetch to go on." else ".")
                        return false
                    }
                    live(ctx, "Trying again in ${spell(retryIn)} (${r.line}).", null)
                    pause(retryIn)
                    retryIn = minOf(retryIn * 2, RETRY_MAX)
                    continue
                }
            }
            if (!transfer && SystemClock.elapsedRealtime() - began > BEGIN_BY) return true
            // A moment for the hub to start building the next before asking.
            pause(if (transfer) 10_000 else 15_000)
        }
        return !transfer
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
        private const val TRANSFER = 44
        private const val CHANNEL = "hub"
        /** No new bundle is begun this long into a short run [SPEC-WLM-050]. */
        private const val BEGIN_BY = 5 * 60_000L
        /** How long the transfer waits on a hub still building [SPEC-WLM-070]. */
        private const val WAIT_AT_MOST = 15 * 60_000L
        /** The transfer's wait after a failure: this, doubling with each
         *  failure in a row to [RETRY_MAX] -- 30 s, 1, 2, 4, 8, then every
         *  10 min -- until it has failed for [RETRY_FOR] [SPEC-WLM-070]. */
        private const val RETRY_FIRST = 30_000L
        private const val RETRY_MAX = 10 * 60_000L
        private const val RETRY_FOR = 2 * 60 * 60_000L
        /** Below this, and not charging, the transfer pauses itself. */
        private const val BATTERY_FLOOR = 25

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

        /** The next of a series, soon: the hub is building it now. Android
         *  11 to 13; on 14 and later [transfer] carries a series. */
        fun soon(ctx: Context) {
            val js = ctx.getSystemService(JobScheduler::class.java) ?: return
            js.schedule(job(ctx, SOON).setMinimumLatency(30_000).build())
        }

        /**
         * The rest of a series in one user-initiated transfer [SPEC-WLM-070],
         * from a screen the person can see -- Android refuses it otherwise.
         * Unmetered network only: Android allows no charging requirement on
         * this kind of job, so [BATTERY_FLOOR] stands in for one.
         *
         * Null when it is scheduled; otherwise why not, in words, for the
         * screen to show -- below Android 14, Android's refusal, or the
         * exception it threw. Until 2026-12-09 the reason went only to the
         * system log, which a release build's cannot be read from, and a
         * refused transfer on the tablet could not be told from one running.
         */
        fun transfer(ctx: Context): String? {
            if (Build.VERSION.SDK_INT < 34) return "this is Android ${Build.VERSION.RELEASE}; a transfer needs 14"
            val js = ctx.getSystemService(JobScheduler::class.java) ?: return "no job scheduler"
            return try {
                val r = js.schedule(JobInfo.Builder(TRANSFER, ComponentName(ctx, HubFetchJob::class.java))
                    .setUserInitiated(true)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                    .build())
                if (r == JobScheduler.RESULT_SUCCESS) null
                else "Android declined it (result $r), as it does when Lempi is not on screen"
            } catch (e: Exception) {
                Log.w(TAG, "the transfer could not be started: ${e.message}")
                "${e.javaClass.simpleName}: ${e.message}"
            }
        }

        /** Whether a transfer is running or waiting to, for the Mesh screen. */
        fun transferring(ctx: Context): Boolean =
            Build.VERSION.SDK_INT >= 34 && ctx.getSystemService(JobScheduler::class.java)?.getPendingJob(TRANSFER) != null

        /** A reason to pause, or null: low and not charging. */
        private fun lowBattery(ctx: Context): String? {
            val b = ctx.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) ?: return null
            val level = b.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
            val scale = b.getIntExtra(BatteryManager.EXTRA_SCALE, 100)
            val plugged = b.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0
            if (level < 0 || plugged) return null
            val pct = level * 100 / maxOf(scale, 1)
            return if (pct < BATTERY_FLOOR) "Paused: the battery is at $pct% and not charging. " +
                "Plug it in, then tap Fetch on the Mesh screen to go on." else null
        }

        private fun prefs(ctx: Context) = ctx.getSharedPreferences("hubfetch", Context.MODE_PRIVATE)

        private fun jobName(id: Int) = when (id) {
            TRANSFER -> "transfer"; PERIODIC -> "hourly look"; SOON -> "follow-up"; else -> "job $id"
        }

        private fun spell(ms: Long) = if (ms < 60_000) "${ms / 1000} s" else "${ms / 60_000} min"

        /** Android's reason for a stop, in words; its number where Android
         *  gives none we know, and "not said" before Android 12. */
        private fun stopWords(code: Int): String = when (code) {
            -1 -> "Android stopped it, and Android ${Build.VERSION.RELEASE} does not say why"
            JobParameters.STOP_REASON_CANCELLED_BY_APP -> "cancelled by Lempi"
            JobParameters.STOP_REASON_PREEMPT -> "pre-empted by other work"
            JobParameters.STOP_REASON_TIMEOUT -> "its time ran out"
            JobParameters.STOP_REASON_DEVICE_STATE -> "the device's state (memory, power or thermal)"
            JobParameters.STOP_REASON_CONSTRAINT_BATTERY_NOT_LOW -> "the battery is low"
            JobParameters.STOP_REASON_CONSTRAINT_CHARGING -> "charging stopped"
            JobParameters.STOP_REASON_CONSTRAINT_CONNECTIVITY -> "the network went, or became metered"
            JobParameters.STOP_REASON_CONSTRAINT_DEVICE_IDLE -> "the device left idle"
            JobParameters.STOP_REASON_CONSTRAINT_STORAGE_NOT_LOW -> "storage is low"
            JobParameters.STOP_REASON_QUOTA -> "Lempi's job quota ran out"
            JobParameters.STOP_REASON_BACKGROUND_RESTRICTION -> "background use is restricted for Lempi"
            JobParameters.STOP_REASON_APP_STANDBY -> "Lempi was put in standby (app sleeping)"
            JobParameters.STOP_REASON_USER -> "stopped by the person, from Android's task manager"
            JobParameters.STOP_REASON_SYSTEM_PROCESSING -> "Android needed the time"
            JobParameters.STOP_REASON_ESTIMATED_APP_LAUNCH_TIME_CHANGED -> "Android expects Lempi to be opened soon"
            JobParameters.STOP_REASON_UNDEFINED -> "Android gave no reason"
            else -> "Android's reason $code"
        }

        /** Screen, power and Wi-Fi at the moment, for a stop's record. */
        private fun deviceState(ctx: Context): String {
            val parts = mutableListOf<String>()
            ctx.getSystemService(android.os.PowerManager::class.java)?.let {
                parts += if (it.isInteractive) "screen on" else "screen off"
                if (it.isPowerSaveMode) parts += "battery saver on"
                if (it.isDeviceIdleMode) parts += "dozing"
            }
            ctx.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))?.let { b ->
                val level = b.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
                val scale = b.getIntExtra(BatteryManager.EXTRA_SCALE, 100)
                val plugged = b.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0
                if (level >= 0) parts += "${level * 100 / maxOf(scale, 1)}%" + if (plugged) " on power" else " on battery"
            }
            try {
                val cm = ctx.getSystemService(android.net.ConnectivityManager::class.java)
                val caps = cm?.getNetworkCapabilities(cm.activeNetwork)
                parts += when {
                    caps == null -> "no network"
                    caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI) -> "on Wi-Fi"
                    else -> "network not Wi-Fi"
                }
            } catch (e: SecurityException) {
                parts += "network not known"
            }
            return parts.joinToString(", ")
        }

        /** A failed fetch, kept for the hub's next report [SPEC-WLM-085]. */
        private fun failed(ctx: Context, line: String) {
            prefs(ctx).edit().putString("failure", org.json.JSONObject()
                .put("at", java.time.Instant.now().toString()).put("line", line.take(300)).toString()).apply()
        }

        /** The last stop by Android and the last failed fetch, as kept, for
         *  each storage report to carry [SPEC-WLM-085]; null for none. */
        fun lastStop(ctx: Context) = prefs(ctx).getString("stop", null)?.let { runCatching { org.json.JSONObject(it) }.getOrNull() }
        fun lastFailure(ctx: Context) = prefs(ctx).getString("failure", null)?.let { runCatching { org.json.JSONObject(it) }.getOrNull() }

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
            show(ctx, notification(ctx, line, null))
        }

        /** A step under way: shown, not kept. */
        private fun progress(ctx: Context, line: String) = show(ctx, notification(ctx, line, null))

        /** The transfer's notification: the step, or the bundle's download
         *  with a bar and its place in the series [SPEC-WLM-070]. */
        private fun live(ctx: Context, line: String, p: HubFetch.Progress?) =
            show(ctx, notification(ctx, line, p))

        private fun channel(ctx: Context) {
            ctx.getSystemService(NotificationManager::class.java)?.createNotificationChannel(
                NotificationChannel(CHANNEL, "Music from the hub", NotificationManager.IMPORTANCE_LOW))
        }

        private fun notification(ctx: Context, line: String, p: HubFetch.Progress?): android.app.Notification {
            channel(ctx)
            val b = NotificationCompat.Builder(ctx, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle("Lempi: music from the hub")
                .setOnlyAlertOnce(true)
            if (p == null) {
                b.setContentText(line).setStyle(NotificationCompat.BigTextStyle().bigText(line))
            } else {
                val s = p.offer.optJSONObject("series")
                val which = if (s != null && s.optInt("of") > 1) "Bundle ${s.optInt("batch")} of ${s.optInt("of")}" else "Bundle"
                val pct = if (p.total > 0) (100 * p.sent / p.total).toInt() else 0
                val rest = s?.optLong("remaining_bytes")?.takeIf { it > 0 }
                    ?.let { " · about ${"%.1f".format(it / 1e9)} GB to come after it" } ?: ""
                val text = "$which · ${HubBundles.mb(p.sent)} of ${HubBundles.mb(p.total)} MB · " +
                    "${"%.1f".format(p.bytesPerSecond / 1e6)} MB/s$rest"
                b.setContentText(text).setStyle(NotificationCompat.BigTextStyle().bigText(text))
                    .setProgress(100, pct, p.total <= 0)
            }
            return b.build()
        }

        /** Always sent. Android drops it where notifications are not allowed,
         *  and a check of our own here dropped the transfer's progress too:
         *  Android showed the transfer's required notification -- its icon --
         *  while every update to it was skipped (2026-12-09). */
        private fun show(ctx: Context, n: android.app.Notification) {
            val nm = ctx.getSystemService(NotificationManager::class.java) ?: return
            try {
                nm.notify(NOTE, n)
            } catch (e: SecurityException) {
                Log.i(TAG, "notification not shown: ${e.message}")
            }
        }
    }
}
