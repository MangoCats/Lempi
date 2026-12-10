package io.github.mangocats.lempi

import android.app.Activity
import android.app.AlertDialog
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.security.keystore.KeyProperties
import android.text.InputType
import android.util.Base64
import android.view.View
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import org.json.JSONObject
import java.math.BigInteger
import java.security.KeyFactory
import java.security.SecureRandom
import java.security.Signature
import java.security.spec.X509EncodedKeySpec

/**
 * This phone's membership of a mesh [SPEC049]: joining one, and what it is once
 * joined.
 *
 * Joining is Bluetooth's numeric comparison [SPEC-MTR-130]. The phone asks
 * the hub, the hub commits to a nonce, the phone sends its own signed with its
 * key, the hub reveals its nonce, and both show a six-digit code made from
 * both keys and both nonces. A person compares the two screens and confirms
 * on each. Only then does the hub add the phone to the roster it signs.
 *
 * Once a member, the phone holds that roster and the hub's key. It pins the
 * hub by that key, verifies every roster it is given against the mesh's key,
 * and never accepts an older one.
 */
class MeshActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var col: LinearLayout
    private lateinit var log: TextView
    private val prefs by lazy { getSharedPreferences("mesh", MODE_PRIVATE) }
    /** What the hub left for this phone [REQ-AND-235], and the way to take it. */
    private var bundleLine: TextView? = null

    /** The bundle under way, redrawn every five seconds while this screen is open
     *  [SPEC-WLM-075]: what is downloading, how far, how fast, and what the
     *  series has still to come. From [HubFetch.live], not the notification,
     *  so it is seen whatever Android does with Lempi's notifications. */
    private var liveLine: TextView? = null
    private val tick: Runnable = object : Runnable {
        override fun run() {
            drawLive()
            // Every 5 s, the maintainer's choice: often enough to see a
            // bundle move, rarely enough not to busy the screen.
            if (shown) main.postDelayed(this, 5_000)
        }
    }

    private fun drawLive() {
        val line = liveLine ?: return
        val p = HubFetch.live
        val phase = HubFetch.phase
        val transferring = HubFetchJob.transferring(applicationContext)
        if (p == null && phase == null && !transferring) {
            line.visibility = View.GONE
            return
        }
        line.visibility = View.VISIBLE
        if (p == null) {
            line.text = "Transfer running: between bundles — the hub is building the next, or it is about to be asked for."
            return
        }
        val s = p.offer.optJSONObject("series")
        val which = if (s != null && s.optInt("of") > 1) "Bundle ${s.optInt("batch")} of ${s.optInt("of")}" else "Bundle"
        val pct = if (p.total > 0) 100 * p.sent / p.total else 0
        val now = if (phase != null && phase != "downloading") phase.replaceFirstChar { it.uppercase() } + "…"
            else "${HubBundles.mb(p.sent)} of ${HubBundles.mb(p.total)} MB ($pct%), ${"%.1f".format(p.bytesPerSecond / 1e6)} MB/s"
        val after = s?.let { "\nAfter it: ${it.optInt("remaining_files")} file(s), " +
            "${"%.1f".format(it.optLong("remaining_bytes") / 1e9)} GB still to come." } ?: ""
        line.text = "$which — $now$after"
    }
    private var fetchBundle: Button? = null
    /** Music the hub no longer sends, held here [SPEC-PHF-060], and the way to remove it. */
    private var withheldLine: TextView? = null
    private var removeWithheld: Button? = null
    /** The files a removal is for, while Android's dialog asks the person's leave. */
    private var removing: List<String> = emptyList()

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        title = "Mesh membership"
        col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(32, 32, 32, 32) }
        log = TextView(this).apply { textSize = 14f; setPadding(0, 24, 0, 0) }
        setContentView(fitBars(ScrollView(this).apply { addView(col) }))
        draw()
        // A member asks for its programme when this screen opens [SPEC-PGM-310],
        // and says what it has free, for the Export page [REQ-AND-235].
        Thread({
            Programmes.exchange(applicationContext)?.let { say(it) }
            HubBundles.reportStorage(applicationContext)
            HubFetchJob.ensureScheduled(applicationContext) // [SPEC-WLM-050]
        }, "lempi-programme").start()
    }

    /** Back from an import: what waits may have changed. */
    override fun onRestart() {
        super.onRestart()
        draw()
    }

    /** On screen, so a bundle on its way is looked for again. */
    private var shown = false
    private val lookAgain = Runnable { Thread({ showOffer() }, "lempi-offer").start() }

    override fun onStart() {
        super.onStart()
        shown = true
        main.post(tick)
    }

    override fun onStop() {
        super.onStop()
        shown = false
        main.removeCallbacks(lookAgain)
        main.removeCallbacks(tick)
    }

    private fun showOffer() {
        val o = try {
            HubBundles.offer(applicationContext)
        } catch (e: Exception) {
            main.post { bundleLine?.text = "Could not ask the hub: ${e.message ?: e}" }
            return
        }
        val j = if (o?.optString("state") == "ready") HubBundles.judge(applicationContext, o) else null
        // [SPEC-WLM-050]: a whole-library member fetches by itself; the screen
        // says so, and what the last unattended fetch did.
        val whole = o?.optString("holds") == "library"
        val last = HubFetchJob.lastLine(applicationContext)
        val auto = if (!whole) "" else "\nThe hub sends this device the whole library: waiting bundles are fetched " +
            "by themselves on Wi-Fi while charging." + (last?.let { "\nLast: $it" } ?: "")
        main.post {
            val state = o?.optString("state") ?: "none"
            if (state != "ready") {
                bundleLine?.text = when (state) {
                    // On its way: looked for again every few seconds while
                    // this screen is open. Read as "nothing" at first, a
                    // bundle being built showed "Nothing waiting" (2026-10-17).
                    "building" -> "The hub is building a bundle for this device…"
                    "needs-confirmation" -> "A bundle for this device waits for a yes on the hub's Export page."
                    else -> "Nothing waiting. The hub's Export page can leave music here for this device."
                } + auto
                fetchBundle?.visibility = View.GONE
                main.removeCallbacks(lookAgain)
                if (shown && state != "none") main.postDelayed(lookAgain, 5_000)
                return@post
            }
            o!!
            // [SPEC-WLM-055]: one fetch at a time on the device. While one is
            // under way the offer is that one, so there is nothing to tap.
            (HubFetch.fetching ?: if (HubFetchJob.transferring(applicationContext))
                "the series, by a transfer between bundles" else null)?.let { now ->
                bundleLine?.text = "Being fetched now: $now. It imports by itself.$auto"
                fetchBundle?.visibility = View.GONE
                main.removeCallbacks(lookAgain)
                if (shown) main.postDelayed(lookAgain, 5_000)
                return@post
            }
            val series = o.optJSONObject("series")
            val part = if (series != null && series.optInt("of") > 1)
                " Bundle ${series.optInt("batch")} of ${series.optInt("of")}." else ""
            bundleLine?.text = "${o.getInt("files")} file(s) waiting: ${HubBundles.mb(o.getLong("bytes"))} MB to fetch; " +
                "importing it needs ${j!!.words} (${"%.0f".format(100 * j.ratio)}%).$part$auto"
            fetchBundle?.visibility = View.VISIBLE
            fetchBundle?.setOnClickListener { fetchOffer(o) }
        }
    }

    /** [SPEC-PHF-060]: how many of the files the hub no longer sends are here. */
    private fun showWithheld() {
        val held = try {
            PhoneFiles.held(applicationContext)
        } catch (e: Exception) {
            main.post { withheldLine?.text = "Could not ask the hub: ${e.message ?: e}"; removeWithheld?.visibility = View.GONE }
            return
        }
        main.post {
            if (held.isNullOrEmpty()) {
                withheldLine?.text = "None. Files unticked on the hub's Phone page are offered for removal here."
                removeWithheld?.visibility = View.GONE
                return@post
            }
            withheldLine?.text = "${held.size} file(s) on this phone, ${PhoneFiles.mb(held)} MB, are ones the hub's " +
                "Phone page no longer sends."
            removeWithheld?.visibility = View.VISIBLE
            removeWithheld?.setOnClickListener {
                AlertDialog.Builder(this)
                    .setMessage("Remove ${held.size} file(s), ${PhoneFiles.mb(held)} MB, from this phone? They are " +
                        "deleted from its storage and from Lempi; their plays stay in its history. Any that Lempi " +
                        "did not put here need your leave in Android's own dialog.")
                    .setPositiveButton("Remove") { _, _ ->
                        removeWithheld?.isEnabled = false
                        Thread({ remove(held) }, "lempi-remove").start()
                    }
                    .setNegativeButton("Keep them", null).show()
            }
        }
    }

    /** Delete what Lempi may, then ask leave for the rest in one system dialog. */
    private fun remove(held: List<io.github.mangocats.lempi.ffi.WithheldFile>) {
        val (deleted, needLeave) = PhoneFiles.deleteOwn(applicationContext, held)
        say("Removed $deleted of ${held.size} file(s).")
        removing = held.map { it.audioMd5 }
        if (needLeave.isEmpty()) return finishRemoval()
        val request = android.provider.MediaStore.createDeleteRequest(contentResolver, needLeave)
        main.post {
            say("Asking leave to delete ${needLeave.size} file(s) Lempi did not put here…")
            @Suppress("DEPRECATION")
            startIntentSenderForResult(request.intentSender, REQ_DELETE, null, 0, 0, 0)
        }
    }

    /** Whatever the answer: forget what is gone, keep what is not. */
    @Deprecated("Activity's own result handling; this app has no AndroidX")
    override fun onActivityResult(code: Int, result: Int, data: android.content.Intent?) {
        if (code != REQ_DELETE) return
        if (result != RESULT_OK) say("Not allowed, so those files stay on the phone and in Lempi.")
        Thread({ finishRemoval() }, "lempi-remove").start()
    }

    private fun finishRemoval() {
        val md5s = removing
        removing = emptyList()
        try {
            val (f, more) = PhoneFiles.finish(applicationContext, md5s)
            say("Gone from Lempi: ${f.forgotten.size}." +
                (if (f.stillThere.isNotEmpty()) " Still on the phone, and kept: ${f.stillThere.size}." else "") +
                (if (f.folderGone.isNotEmpty()) " Their folder is gone too, so kept until it is back: ${f.folderGone.size}." else "") +
                more)
        } catch (e: Exception) {
            say("Removing failed: ${e.message ?: e}")
        }
        main.post { removeWithheld?.isEnabled = true }
        showWithheld()
    }

    /**
     * [REQ-AND-235]: judged again here, against what is free now -- the hub's
     * check used what the phone said earlier. Above 99% it is not fetched;
     * above 80% a person says yes first.
     */
    private fun fetchOffer(o: JSONObject) {
        // Each side against its own room where music goes to the card
        // [SPEC-WLM-030]; one volume otherwise.
        val j = HubBundles.judge(applicationContext, o)
        // [SPEC-WLM-070]: on Android 14 and later a whole-library member's
        // tap starts one transfer for the rest of the series -- from here,
        // while this screen is visible, as Android requires. Only a bundle
        // that fits without a yes; one that needs a yes is asked below, as before.
        if (o.optString("holds") == "library" && j.verdict == "ok" && android.os.Build.VERSION.SDK_INT >= 34) {
            if (HubFetchJob.transferring(applicationContext)) {
                return say("A transfer is running already; its progress is below, and in the notification.")
            }
            // Scheduled first, while this screen is unmistakably in view; the
            // permission dialog comes after. Asked the other way round, the
            // dialog may be what Android sees on top (2026-12-09).
            val refused = HubFetchJob.transfer(applicationContext)
            askToNotify()
            if (refused == null) {
                say("Fetching the rest of the series in the background, bundle after bundle; its progress is below, " +
                    "and in the notification. It stops if Wi-Fi goes, or if the battery is below 25% and not charging.")
                fetchBundle?.visibility = View.GONE
                main.postDelayed(lookAgain, 5_000)
                return
            }
            say("A transfer could not be started ($refused), so this one bundle is fetched instead.")
        }
        val go = {
            startActivity(android.content.Intent(this, ImportActivity::class.java)
                .setAction(ImportActivity.FROM_HUB)
                .putExtra(ImportActivity.EXTRA_STAMP, o.getString("stamp"))
                .putExtra(ImportActivity.EXTRA_UNPACKED, o.optLong("unpacked_bytes"))
                .putExtra(ImportActivity.EXTRA_SHA256, o.optString("sha256"))
                // [SPEC-WLM-050]: a whole-library member's series continues by
                // itself after a tapped bundle, as after one the job fetched.
                .putExtra(ImportActivity.EXTRA_SERIES_FOLLOWS, o.optString("holds") == "library" &&
                    (o.optJSONObject("series")?.optInt("remaining_files") ?: 0) > 0))
        }
        when (j.verdict) {
            "refuse" -> say("Not fetched: importing it needs ${j.words}, more than " +
                "${(HubBundles.REFUSE_AT * 100).toInt()}% on the fuller side. Make room, or ask for less.")
            "confirm" -> AlertDialog.Builder(this)
                .setMessage("Importing this needs ${j.words}: " +
                    "${"%.0f".format(100.0 * j.ratio)}% on the fuller side. Fetch it?")
                .setPositiveButton("Fetch") { _, _ -> go() }
                .setNegativeButton("Not now", null).show()
            else -> go()
        }
    }

    private fun say(line: String) {
        main.post { log.append(line + "\n") }
    }

    /** The transfer's progress is a notification [SPEC-WLM-070]; on Android
     *  13 and later one is seen only once the person allows it. Asked here,
     *  at the tap that wants it, never at start. The transfer runs either way. */
    private fun askToNotify() {
        if (android.os.Build.VERSION.SDK_INT >= 33 &&
            checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 7)
        }
    }

    private fun text(s: String, size: Float = 15f) = TextView(this).apply { text = s; textSize = size; setPadding(0, 8, 0, 8) }

    private fun draw() {
        col.removeAllViews()
        val fp = try {
            NodeIdentity.fingerprint()
        } catch (e: Exception) {
            col.addView(text("This phone could not make its key: $e"))
            return
        }
        col.addView(text("This phone", 18f))
        val name = EditText(this).apply {
            hint = "a name for this phone (optional)"
            setText(prefs.getString("name", Build.MODEL))
            inputType = InputType.TYPE_CLASS_TEXT
        }
        col.addView(name)
        col.addView(text("fingerprint  ${NodeIdentity.show(fp)}", 13f))
        // Which build this is, on the device itself [SPEC-WLM-080]; the hub
        // hears the same with every storage report.
        col.addView(text("Lempi ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})", 13f))
        if (prefs.getString("roster", null) == null) drawJoin(name) else drawMember(name)
        col.addView(log)
    }

    // ---- joining ----------------------------------------------------------

    private fun drawJoin(name: EditText) {
        col.addView(text("\nNot in a mesh. To join, name the hub — the computer running Vipunen's intake — " +
            "and open its console's mesh page to confirm.", 14f))
        val hub = EditText(this).apply {
            hint = "the hub's address, e.g. 192.0.2.10"
            setText(prefs.getString("hub", getSharedPreferences("intake", MODE_PRIVATE).getString("node", "")))
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
        }
        col.addView(hub)
        val found = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        col.addView(Button(this).apply {
            text = "Look for hubs on this network"
            setOnClickListener { Thread({ lookForHubs(found, hub) }, "lempi-look").start() }
        })
        col.addView(found)
        col.addView(Button(this).apply {
            text = "Ask to join"
            setOnClickListener {
                isEnabled = false
                val nm = name.text.toString().trim()
                prefs.edit().putString("name", nm).apply()
                Thread({ join(hub.text.toString().trim().removePrefix("https://").trimEnd('/'), nm) }, "lempi-join").start()
            }
        })
    }

    /**
     * [SPEC050]: ask the network segment which hubs a device could join. The
     * query is broadcast, three times under one nonce; each hub answers this
     * phone directly, so no multicast lock is held [GDE-NDS-130]. A list only -- choosing one fills
     * in its address, and joining still goes through the code comparison.
     */
    private fun lookForHubs(found: LinearLayout, hub: EditText) {
        val nonce = NodeIdentity.hex(ByteArray(8).also { SecureRandom().nextBytes(it) })
        val answers = mutableListOf<Pair<String, JSONObject>>()
        try {
            java.net.DatagramSocket().use { s ->
                s.broadcast = true
                val q = JSONObject().put("lempi", 1).put("q", "hubs").put("nonce", nonce).toString().toByteArray()
                val to = java.net.InetAddress.getByName("255.255.255.255")
                val buf = ByteArray(4096)
                val start = System.currentTimeMillis()
                val until = start + 3000
                // Asked again at 0.5 s and 1.2 s under the same nonce: Wi-Fi drops
                // broadcasts, measured at one in two on a Pi Zero [SPEC-DSC-060].
                val due = mutableListOf(0L, 500L, 1200L)
                while (System.currentTimeMillis() < until) {
                    val now = System.currentTimeMillis() - start
                    if (due.isNotEmpty() && now >= due[0]) {
                        due.removeAt(0)
                        s.send(java.net.DatagramPacket(q, q.size, to, DISCOVERY_PORT))
                    }
                    s.soTimeout = (if (due.isNotEmpty()) (due[0] - now).coerceIn(50L, 3000L) else (until - System.currentTimeMillis()).coerceAtLeast(50L)).toInt()
                    val p = java.net.DatagramPacket(buf, buf.size)
                    try {
                        s.receive(p)
                    } catch (_: java.net.SocketTimeoutException) {
                        continue
                    }
                    val a = try { JSONObject(String(p.data, 0, p.length)) } catch (_: Exception) { continue }
                    if (a.optString("nonce") == nonce && a.optString("a") == "hub") {
                        answers += (p.address.hostAddress ?: "") to a
                    }
                }
            }
        } catch (e: Exception) {
            return say("Could not look: ${e.message ?: e}")
        }
        main.post {
            found.removeAllViews()
            if (answers.isEmpty()) {
                found.addView(text("No hub answered on this network. Type its address instead.", 13f))
                return@post
            }
            for ((ip, a) in answers.distinctBy { it.first + it.second.optString("fingerprint") }) {
                val port = a.optInt("members_port", MEMBER_PORT)
                val addr = if (port == MEMBER_PORT) ip else "$ip:$port"
                found.addView(Button(this).apply {
                    text = "“${a.optString("mesh")}” — ${a.optString("name")} at $ip · hub " +
                        NodeIdentity.show(a.optString("fingerprint"), short = true)
                    setOnClickListener { hub.setText(addr) }
                })
            }
        }
    }

    private fun base(host: String) = "https://" + (if (host.contains(':')) host else "$host:$MEMBER_PORT")

    private fun join(host: String, name: String) {
        if (host.isEmpty()) return say("Name the hub first.")
        try {
            val client = MeshClient(base(host), pinHub = null, present = false)
            val me = NodeIdentity.fingerprint()
            val (s1, start) = client.call("POST", "/enrol/start", JSONObject()
                .put("certificate", NodeIdentity.pem()).put("name", name).put("role", "phone"))
            if (s1 != 200) return say("The hub refused: ${start.optString("error", "status $s1")}")
            val hubFp = client.seenHub ?: return say("The hub showed no key.")
            if (hubFp != start.getString("hub_fingerprint")) return say("The hub's key and its answer disagree; not joining.")
            val sid = start.getString("session")
            val commit = start.getString("commit")
            val nonce = NodeIdentity.hex(ByteArray(16).also { SecureRandom().nextBytes(it) })
            val (s2, n) = client.call("POST", "/enrol/nonce", JSONObject().put("session", sid).put("nonce", nonce)
                .put("signature", NodeIdentity.sign("lempi-enrol|$sid|$commit|$nonce")))
            if (s2 != 200) return say("The hub refused: ${n.optString("error", "status $s2")}")
            val nonceH = n.getString("nonce")
            if (NodeIdentity.hex(NodeIdentity.sha256(nonceH.toByteArray())) != commit) {
                return say("The hub's nonce does not match what it committed to; not joining.")
            }
            val code = sasCode(hubFp, me, nonceH, nonce)
            main.post { compare(host, client, sid, code, start, hubFp) }
        } catch (e: Exception) {
            say("Could not reach the hub's members' port: ${e.message ?: e}. Is tools/intake.py running there, with a mesh made?")
        }
    }

    /** The same six digits the hub derives in `mesh.code()`. */
    private fun sasCode(hubFp: String, me: String, nonceH: String, nonceC: String): String {
        val d = NodeIdentity.sha256("lempi-sas|$hubFp|$me|$nonceH|$nonceC".toByteArray())
        val n = BigInteger(1, d.copyOf(8)).mod(BigInteger.valueOf(1_000_000)).toInt()
        return "%03d %03d".format(n / 1000, n % 1000)
    }

    private fun compare(host: String, client: MeshClient, sid: String, code: String, start: JSONObject, hubFp: String) {
        col.removeAllViews()
        col.addView(text("Joining “${start.getString("mesh")}”", 18f))
        col.addView(text("Does the hub's mesh page show this code?", 15f))
        col.addView(text(code, 44f))
        col.addView(text("hub ${NodeIdentity.show(hubFp, short = true)} · mesh ${NodeIdentity.show(start.getString("mesh_fingerprint"), short = true)}", 13f))
        val row = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        row.addView(Button(this).apply {
            text = "The codes match"
            setOnClickListener {
                isEnabled = false
                Thread({ confirm(host, client, sid, code, start, hubFp) }, "lempi-confirm").start()
            }
        })
        row.addView(Button(this).apply {
            text = "They differ"
            setOnClickListener {
                say("Not joined. Codes that differ mean the phone and the hub did not see each other's keys: " +
                    "something between them may be answering for one of them. Nothing was sent.")
                main.postDelayed({ draw() }, 4000)
            }
        })
        col.addView(row)
        col.addView(log)
    }

    private fun confirm(host: String, client: MeshClient, sid: String, code: String, start: JSONObject, hubFp: String) {
        try {
            val (s, c) = client.call("POST", "/enrol/confirm", JSONObject().put("session", sid)
                .put("signature", NodeIdentity.sign("lempi-confirm|$sid|$code")))
            if (s != 200) return say("The hub refused: ${c.optString("error", "status $s")}")
            say("Confirmed here. Now accept it on the hub's mesh page…")
            val until = System.currentTimeMillis() + 15 * 60_000L
            while (System.currentTimeMillis() < until) {
                val (_, st) = client.call("GET", "/enrol/status/$sid")
                when (st.optString("state")) {
                    "accepted" -> {
                        val signed = st.getJSONObject("roster")
                        val r = verifyRoster(signed, start.getString("mesh_fingerprint"), 0)
                            ?: return say("The roster the hub sent does not verify; not joined.")
                        prefs.edit().putString("hub", host).putString("hub_fp", hubFp)
                            .putString("mesh_fp", start.getString("mesh_fingerprint"))
                            .putString("roster", signed.toString()).putInt("version", r.getInt("version")).apply()
                        say("Joined “${r.getJSONObject("mesh").getString("name")}”.")
                        // What it has free, at once, and the hourly look for
                        // bundles [SPEC-WLM-050]: the hub can choose the whole
                        // library for it from here on.
                        HubBundles.reportStorage(applicationContext)
                        HubFetchJob.ensureScheduled(applicationContext)
                        main.post { draw() }
                        return
                    }
                    "rejected" -> return say("The hub rejected it.")
                    "expired" -> return say("It took too long, and the hub let it go. Ask again.")
                }
                Thread.sleep(2000)
            }
            say("No answer from the hub in 15 minutes.")
        } catch (e: Exception) {
            say("Lost the hub: ${e.message ?: e}")
        }
    }

    /**
     * A signed roster, checked: signed by the mesh key whose fingerprint was
     * pinned at enrolment, and not older than `atLeast`. Returns its contents.
     */
    private fun verifyRoster(signed: JSONObject, meshFp: String, atLeast: Int): JSONObject? {
        val body = signed.getString("roster")
        val r = JSONObject(body)
        val pem = r.getJSONObject("mesh").getString("public_key")
        val der = Base64.decode(pem.lines().filter { !it.startsWith("-----") }.joinToString(""), Base64.DEFAULT)
        if (NodeIdentity.hex(NodeIdentity.sha256(der)) != meshFp) return null
        val key = KeyFactory.getInstance(KeyProperties.KEY_ALGORITHM_EC).generatePublic(X509EncodedKeySpec(der))
        val ok = Signature.getInstance("SHA256withECDSA").run {
            initVerify(key)
            update(body.toByteArray())
            verify(Base64.decode(signed.getString("signature"), Base64.DEFAULT))
        }
        return if (ok && r.getInt("version") >= atLeast) r else null
    }

    // ---- a member ---------------------------------------------------------

    private fun drawMember(name: EditText) {
        val r = JSONObject(JSONObject(prefs.getString("roster", "{}")!!).getString("roster"))
        val mesh = r.getJSONObject("mesh")
        col.addView(text("\nA member of “${mesh.getString("name")}”", 18f))
        col.addView(text("mesh ${NodeIdentity.show(prefs.getString("mesh_fp", "")!!)}\n" +
            "hub at ${prefs.getString("hub", "")}, ${NodeIdentity.show(prefs.getString("hub_fp", "")!!, short = true)} · " +
            "roster version ${r.getInt("version")}", 13f))
        val all = CheckBox(this).apply { text = "Show fingerprints" }
        val list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        fun fill() {
            list.removeAllViews()
            val ms = r.getJSONArray("members")
            val members = (0 until ms.length()).map { ms.getJSONObject(it) }
            val names = members.map { it.optString("name").trim() }
            members.forEachIndexed { i, m ->
                val fp = m.getString("fingerprint")
                val short = NodeIdentity.show(fp, short = true)
                val shown = when {
                    names[i].isEmpty() -> short
                    all.isChecked || names.count { it == names[i] } > 1 -> "${names[i]} ($short)"
                    else -> names[i]
                }
                val me = if (fp == NodeIdentity.fingerprint()) "  ← this phone" else ""
                list.addView(text("• $shown — ${m.getString("role")}$me", 14f))
            }
        }
        all.setOnCheckedChangeListener { _, _ -> fill() }
        fill()
        col.addView(all)
        col.addView(list)
        col.addView(Button(this).apply {
            text = "Sync my edits with the mesh"
            setOnClickListener { Thread({ syncEdits() }, "lempi-mesh-sync").start() }
        })
        col.addView(text("Takes what the household decided at the last sync, then sends this phone's " +
            "preferences, occasion values and flags — never its plays — for the next one.", 13f))
        val everything = CheckBox(this).apply { text = "all of it, not only what changed" }
        col.addView(Button(this).apply {
            text = "Get catalogue updates from the hub"
            setOnClickListener {
                isEnabled = false
                val button = this
                Thread({ getCatalogue(everything.isChecked); main.post { button.isEnabled = true } }, "lempi-mesh-catalogue").start()
            }
        })
        col.addView(everything)
        col.addView(text("Vipunen's names, credits, albums and covers for the music on this phone: " +
            "only what changed since it last took them.", 13f))
        col.addView(text("\nMusic from the hub", 16f))
        bundleLine = text("Asking the hub…", 13f).also { col.addView(it) }
        liveLine = text("", 14f).apply { visibility = View.GONE }.also { col.addView(it) }
        fetchBundle = Button(this).apply { text = "Fetch and import"; visibility = View.GONE }.also { col.addView(it) }
        col.addView(Button(this).apply {
            text = "Look again"
            setOnClickListener {
                bundleLine?.text = "Asking the hub…"
                Thread({ showOffer() }, "lempi-offer").start()
            }
        })
        Thread({ showOffer() }, "lempi-offer").start()
        col.addView(text("\nMusic the hub no longer sends", 16f))
        withheldLine = text("Asking the hub…", 13f).also { col.addView(it) }
        removeWithheld = Button(this).apply { text = "Remove from this phone"; visibility = View.GONE }
            .also { col.addView(it) }
        Thread({ showWithheld() }, "lempi-withheld").start()
        col.addView(Button(this).apply {
            text = "Check the channel"
            setOnClickListener { Thread({ check() }, "lempi-mesh-check").start() }
        })
        col.addView(Button(this).apply {
            text = "Leave the mesh"
            setOnClickListener {
                AlertDialog.Builder(this@MeshActivity)
                    .setMessage("Forget this mesh on the phone? The hub still lists the phone until someone removes it there.")
                    .setPositiveButton("Leave") { _, _ ->
                        prefs.edit().remove("roster").remove("hub_fp").remove("mesh_fp").remove("version").apply()
                        draw()
                    }
                    .setNegativeButton("Cancel", null).show()
            }
        })
        name.isEnabled = false   // the name the hub holds is the one given at enrolment
    }

    /**
     * [REQ-AND-330]: the household's edits down, then this phone's up.
     *
     * Down first: what the last star sync decided waits in this phone's
     * outbox at the hub, and is applied by the three-way rule -- a row changed
     * here since the upload it was merged from is kept. Then up: the shared
     * tables as they now stand, for the next sync, with this phone's clock so
     * the hub can refuse edits it could not order.
     */
    private fun syncEdits() {
        try {
            val listener = java.io.File(filesDir, "listener.db").path
            val client = MeshClient(base(prefs.getString("hub", "")!!), pinHub = prefs.getString("hub_fp", null), present = true)
            val (s, o) = client.call("GET", "/member/updates")
            if (s != 200) return say("The hub answered $s: ${o.optString("error")}")
            if (o.isNull("run")) {
                say("Nothing waiting from the household.")
            } else {
                val run = o.getString("run")
                val a = io.github.mangocats.lempi.ffi.meshApply(listener, o.getJSONObject("patch").toString())
                client.call("POST", "/member/updates/applied", JSONObject().put("run", run)
                    .put("applied", a.applied.toLong()).put("already", a.already.toLong()).put("kept", a.kept.toLong()))
                say("From the household's sync of $run: ${a.applied} change(s) taken, ${a.already} already here" +
                    (if (a.kept > 0u) ", ${a.kept} changed here since and kept — they go up now" else "") + ".")
            }
            val out = java.io.File(cacheDir, "mesh-upload.db")
            val snap = io.github.mangocats.lempi.ffi.meshSnapshot(listener, out.path)
            val (s2, up) = client.send("POST", "/member/listener", out.readBytes(), "application/octet-stream",
                mapOf("X-Lempi-Clock" to System.currentTimeMillis().toString()))
            out.delete()
            if (s2 != 200) return say("Not sent: ${up.optString("error", "the hub answered $s2")}")
            say("Sent ${snap.rows} edit(s) for the next sync; this phone's clock is ${up.getLong("clock_offset_ms")} ms " +
                "from the hub's." + (if (snap.heldBack > 0u) " ${snap.heldBack} about single passages stay on the phone." else ""))
        } catch (e: Exception) {
            say("The sync failed: ${e.message ?: e}")
        }
    }

    /**
     * [REQ-AND-330]: Vipunen's catalogue for the music this phone holds, as a
     * bundle carried by hand would bring it, asked for over the members'
     * channel. The phone names its files; the hub bundles the ones whose data
     * changed since it last delivered them; the phone imports that bundle with
     * the importer every bundle goes through, and only then says so.
     */
    private fun getCatalogue(all: Boolean) {
        try {
            val library = java.io.File(filesDir, "library.db")
            val files = org.json.JSONArray()
            android.database.sqlite.SQLiteDatabase.openDatabase(library.path, null,
                android.database.sqlite.SQLiteDatabase.OPEN_READONLY).use { db ->
                db.rawQuery("SELECT sha256, audio_md5 FROM files", null).use { c ->
                    while (c.moveToNext()) {
                        files.put(JSONObject().put("sha256", c.getString(0) ?: "").put("audio_md5", c.getString(1) ?: ""))
                    }
                }
            }
            val client = MeshClient(base(prefs.getString("hub", "")!!), pinHub = prefs.getString("hub_fp", null), present = true)
            val (s, _) = client.call("POST", "/member/catalogue", JSONObject().put("files", files).put("full", all))
            if (s != 202) return say("The hub would not prepare an update (status $s).")
            say("Asked about ${files.length()} file(s); the hub is working out what has changed…")
            var st = JSONObject()
            val until = System.currentTimeMillis() + 10 * 60_000L
            while (System.currentTimeMillis() < until) {
                Thread.sleep(2000)
                st = client.call("GET", "/member/catalogue").second
                if (st.optString("state") != "preparing") break
            }
            when (st.optString("state")) {
                "up-to-date" -> return say("Up to date: the hub has nothing newer for the ${st.optInt("known")} file(s) it knows here" +
                    (if (st.optInt("unknown") > 0) "; ${st.optInt("unknown")} are not Vipunen's." else "."))
                "failed" -> return say("The hub could not prepare it: ${st.optString("error")}")
                "ready" -> {}
                else -> return say("No answer from the hub (${st.optString("state")}).")
            }
            val stamp = st.getString("stamp")
            val zip = java.io.File(cacheDir, "mesh-catalogue.zip")
            say("Fetching ${st.getInt("files")} file(s)' data, ${(st.getLong("bytes") + 999_999) / 1_000_000} MB…")
            client.download("/member/catalogue/$stamp.zip", zip)
            if (sha256(zip) != st.getString("sha256")) {
                zip.delete()
                return say("What arrived is not what the hub prepared; nothing imported.")
            }
            val staging = java.io.File(cacheDir, "mesh-catalogue-$stamp")
            try {
                staging.mkdirs()
                zip.inputStream().use { unzipBundle(it, staging) }
                val music = MusicHome.folder(this) // [REQ-AND-212]
                val r = io.github.mangocats.lempi.ffi.importBundle(library.path, staging.path, music.path)
                if (r.refused.isNotEmpty()) return say("The import refused it, and nothing changed: ${r.refused.joinToString("; ")}")
                // [SPEC-PL-109]: the files whose credits could not be corrected are
                // named back, so the hub does not take them as delivered.
                val counts = JSONObject().put("imported", r.imported.toLong()).put("already", r.already.toLong())
                    .put("upgraded", r.upgraded.toLong()).put("rekeyed", r.rekeyed.toLong())
                    .put("releases", r.releases.toLong()).put("covers", r.covers.toLong()).put("bad_covers", r.badCovers.size)
                    .put("passage_credits_set", r.passageCreditsSet.toLong())
                    .put("passage_credits_unmatched", org.json.JSONArray(r.passageCreditsUnmatched))
                client.call("POST", "/member/catalogue/$stamp/imported", counts)
                say("Imported: ${r.upgraded} file(s) given Vipunen's newer data, ${r.already} unchanged, " +
                    "${r.releases} album(s) with ${r.covers} cover picture(s)" +
                    (if (r.passageCreditsSet > 0u) "; ${r.passageCreditsSet} track(s) re-identified" else "") +
                    (if (r.passageCreditsUnmatched.isNotEmpty()) "; ${r.passageCreditsUnmatched.size} file(s) whose " +
                        "tracks were re-cut on Vipunen could not be corrected here" else "") +
                    (if (r.badCovers.isNotEmpty()) "; ${r.badCovers.size} cover(s) damaged in transit, not stored" else "") + ".")
                if (r.upgraded > 0u || r.rekeyed > 0u || r.covers > 0u || r.passageCreditsSet > 0u) {
                    say(when (Lempi.reload()) {
                        null -> "The player is not running; it takes this up when it starts."
                        in 200..299 -> "The player is rebuilding its choices with it."
                        else -> "The player will take this up at its next start."
                    })
                }
            } finally {
                staging.deleteRecursively()
                zip.delete()
            }
        } catch (e: Exception) {
            say("The update failed: ${e.message ?: e}")
        }
    }

    /** [SPEC-MTR-200] in use: a request only a member can make, to the hub
     *  pinned by its key, and the latest roster, checked. */
    private fun check() {
        try {
            val hub = prefs.getString("hub", "")!!
            val client = MeshClient(base(hub), pinHub = prefs.getString("hub_fp", null), present = true)
            val (s, hello) = client.call("GET", "/member/hello")
            if (s != 200) return say("The hub answered $s: ${hello.optString("error")}")
            say("Verified: the hub is the one this phone enrolled with, and it knows this phone as " +
                "“${hello.optString("name").ifEmpty { NodeIdentity.show(NodeIdentity.fingerprint(), true) }}”, " +
                "a ${hello.getString("role")}. Roster version ${hello.getInt("roster_version")}.")
            val (s2, signed) = client.call("GET", "/member/roster")
            if (s2 != 200) return say("Could not fetch the roster: $s2")
            val r = verifyRoster(signed, prefs.getString("mesh_fp", "")!!, prefs.getInt("version", 0))
                ?: return say("The hub's roster does not verify, or is older than the one held; kept the one held.")
            prefs.edit().putString("roster", signed.toString()).putInt("version", r.getInt("version")).apply()
            main.post { draw() }
        } catch (e: javax.net.ssl.SSLException) {
            // The hub refuses a key its roster no longer holds during the handshake,
            // so a removed member sees a TLS alert, not an answer.
            val m = e.message ?: ""
            say(when {
                "not the hub this phone enrolled with" in m ->
                    "Something answered at the hub's address with a different key, so the phone did not talk to it. " +
                        "Either the hub was set up again, or something else is answering in its place."
                "UNKNOWN_CA" in m || "CERTIFICATE_VERIFY" in m ->
                    "The hub refused this phone's key: it is no longer a member of this mesh. " +
                        "It can be enrolled again from the hub's mesh page."
                else -> "The secure connection failed: $m"
            })
        } catch (e: Exception) {
            say("The channel failed: ${e.message ?: e}")
        }
    }

    companion object {
        const val MEMBER_PORT = 5732
        private const val REQ_DELETE = 7
        const val DISCOVERY_PORT = 13492
    }
}
