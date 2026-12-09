package io.github.mangocats.lempi

import android.content.Context
import android.os.Environment
import android.os.StatFs
import android.os.storage.StorageManager
import java.io.File

/**
 * Where music Lempi brings in is placed [REQ-AND-212]: `Music/Lempi` on the
 * removable card while one is mounted, unless the person has chosen this
 * device instead, and on this device otherwise.
 *
 * Every writer asks here -- the import of a bundle, the hub's bundles fetched
 * on the Mesh screen, and the free space reported to the hub for its Export
 * page's check -- so the place music goes and the place whose room is judged
 * cannot be two places. Until 2026-12-09 all four named internal storage
 * themselves, and a tablet with a 465 GB card would have filled its 94 GB of
 * internal storage first without a word.
 *
 * The choice is the person's, kept on this device; it never travels. Reading
 * is not affected: the scan of the phone's own music looks at every volume
 * [REQ-AND-260].
 */
object MusicHome {
    private const val PREFS = "music"
    private const val KEY = "where"
    const val CARD = "card"
    const val DEVICE = "device"

    /** What the person chose: [CARD] (the default) or [DEVICE]. */
    fun choice(ctx: Context): String =
        if (ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, CARD) == DEVICE) DEVICE else CARD

    fun choose(ctx: Context, where: String) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY, if (where == DEVICE) DEVICE else CARD).apply()
    }

    /** The mounted removable volume's root, or null. The first one Android
     *  lists, should there be two -- a card and a USB drive. */
    fun card(ctx: Context): File? {
        val sm = ctx.getSystemService(StorageManager::class.java) ?: return null
        return sm.storageVolumes.firstOrNull { it.isRemovable && it.state == Environment.MEDIA_MOUNTED }?.directory
    }

    private fun device(): File = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MUSIC), "Lempi")

    /** Whether music is placed on the card now: the choice is the card and
     *  one is mounted. Off the card, music and staging share one partition. */
    fun onCard(ctx: Context): Boolean = choice(ctx) == CARD && card(ctx) != null

    /** The folder music is placed in now. */
    fun folder(ctx: Context): File {
        val card = if (choice(ctx) == CARD) card(ctx) else null
        return if (card != null) File(card, "${Environment.DIRECTORY_MUSIC}/Lempi") else device()
    }

    /**
     * Where that is, in words, for the screens that place music. A choice of
     * the card with no card mounted says so rather than reading like a choice
     * of this device: the fallback is visible, not silently equivalent
     * [GOV002].
     */
    fun describe(ctx: Context): String {
        val onCard = choice(ctx) == CARD
        val card = if (onCard) card(ctx) else null
        return when {
            card != null -> "Music/Lempi on the SD card"
            onCard -> "Music/Lempi on this device (no SD card is mounted)"
            else -> "Music/Lempi on this device"
        }
    }

    /** Free bytes where [folder] is, or would be: its nearest existing
     *  ancestor, since `Music/Lempi` may not exist yet. */
    fun free(ctx: Context): Long {
        var dir: File? = folder(ctx)
        while (dir != null && !dir.exists()) dir = dir.parentFile
        return dir?.let { StatFs(it.path).availableBytes } ?: Long.MAX_VALUE
    }
}
