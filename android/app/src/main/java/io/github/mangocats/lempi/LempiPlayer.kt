package io.github.mangocats.lempi

import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import io.github.mangocats.lempi.ffi.NowPlaying

/**
 * The phone's controls, reaching the player [REQ-AND-130], [GDE-APP-100]: a
 * Media3 player that plays nothing. It describes what Lempi's own player is
 * doing -- playing or not, and what -- so the media session can show it on
 * the lock screen, in the notification, over Bluetooth and in Android Auto;
 * and it turns what those send back into the player's own commands. The audio
 * stays in the Rust engine, which Media3 never touches.
 *
 * Lempi is a radio, not a playlist: there is no seeking, only play, pause,
 * skip and rewind. Skip is offered as "next", which needs a next item to be
 * offered at all, so the timeline holds what is playing and the next one to
 * come; asking for the next is a skip. Rewind is offered as "previous" the
 * same way, with an item before what is playing, and only while the player
 * says Rew can be pressed [SPEC-REW-080]. Bluetooth, the lock screen, the
 * notification and Android Auto all share this one session, so all of them
 * get it.
 *
 * State is pushed in by [PlayerService] from the player's own snapshot, once a
 * second; Media3 asks [getState] after each [publish].
 */
@OptIn(UnstableApi::class)
class LempiPlayer(
    private val onPlay: () -> Unit,
    private val onPause: () -> Unit,
    private val onSkip: () -> Unit,
    private val onRewind: () -> Unit,
) : SimpleBasePlayer(Looper.getMainLooper()) {
    private var now: NowPlaying? = null

    /** What the engine last published, or null when it is not running. */
    fun publish(n: NowPlaying?) {
        now = n
        invalidateState()
    }

    /**
     * Where what is playing sits in the timeline: after the "previous" item
     * while Rew can be pressed, first otherwise. Read by [handleSeek] too, so
     * a seek is judged against the timeline Media3 was last shown.
     */
    private var nowIndex = 0

    override fun getState(): State {
        val n = now
        val rewind = n?.rewindAvailable == true
        val commands = Player.Commands.Builder().addAll(
            Player.COMMAND_PLAY_PAUSE,
            Player.COMMAND_SEEK_TO_NEXT,
            Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
            Player.COMMAND_GET_METADATA,
            Player.COMMAND_GET_TIMELINE,
            Player.COMMAND_SET_MEDIA_ITEM,
            Player.COMMAND_PREPARE,
        )
        // Offered only while it can be honoured [SPEC-REW-060]: a ⏮ that
        // does nothing is worse than none.
        if (rewind) {
            commands.addAll(Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
        }
        val b = State.Builder()
            .setAvailableCommands(commands.build())
            .setPlayWhenReady(n?.playing == true, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackState(if (n == null) Player.STATE_IDLE else Player.STATE_READY)
        if (n != null) {
            val playing = MediaMetadata.Builder()
                .setTitle(n.title ?: "Lempi")
                .setArtist(n.artist)
                .setIsPlayable(true)
                .setIsBrowsable(false)
                .build()
            val next = MediaMetadata.Builder().setTitle("Next").setIsPlayable(true).setIsBrowsable(false).build()
            val items = mutableListOf<MediaItemData>()
            if (rewind) {
                val prev = MediaMetadata.Builder().setTitle("Previous").setIsPlayable(true).setIsBrowsable(false).build()
                items.add(MediaItemData.Builder(PREV).setMediaItem(
                    MediaItem.Builder().setMediaId(PREV).setMediaMetadata(prev).build()).build())
            }
            nowIndex = items.size
            items.add(MediaItemData.Builder(NOW).setMediaItem(
                MediaItem.Builder().setMediaId(NOW).setMediaMetadata(playing).build()).build())
            items.add(MediaItemData.Builder(NEXT).setMediaItem(
                MediaItem.Builder().setMediaId(NEXT).setMediaMetadata(next).build()).build())
            b.setPlaylist(items)
                .setCurrentMediaItemIndex(nowIndex)
                .setContentPositionMs(n.positionMs.toLong())
        }
        return b.build()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        if (playWhenReady) onPlay() else onPause()
        return Futures.immediateVoidFuture()
    }

    /**
     * Next is a skip and previous is Rew [SPEC-REW-080], judged by the command
     * first. Media3's own "previous" goes back to the start of the item once
     * a few seconds in, and would otherwise reach here as a seek within what
     * is playing -- but the command it names is still previous.
     */
    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        when {
            seekCommand == Player.COMMAND_SEEK_TO_PREVIOUS || seekCommand == Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM ||
                mediaItemIndex < nowIndex -> onRewind()
            seekCommand == Player.COMMAND_SEEK_TO_NEXT || seekCommand == Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM ||
                mediaItemIndex > nowIndex -> onSkip()
        }
        return Futures.immediateVoidFuture()
    }

    /** Android Auto choosing "Lempi radio": it plays. */
    override fun handleSetMediaItems(
        mediaItems: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long,
    ): ListenableFuture<*> {
        onPlay()
        return Futures.immediateVoidFuture()
    }

    override fun handlePrepare(): ListenableFuture<*> = Futures.immediateVoidFuture()

    companion object {
        private const val PREV = "previous"
        private const val NOW = "now"
        private const val NEXT = "next"
    }
}
