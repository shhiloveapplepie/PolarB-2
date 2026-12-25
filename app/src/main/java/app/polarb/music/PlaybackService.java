package app.polarb.music;

import android.content.Intent;

import androidx.annotation.Nullable;
import androidx.annotation.OptIn;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.C;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.session.DefaultMediaNotificationProvider;
import androidx.media3.session.MediaSession;
import androidx.media3.session.MediaSessionService;

/**
 * Background playback service. Rust owns the queue and resolves stream URLs
 * one track at a time; this service owns the actual ExoPlayer instance so
 * playback keeps running when the NativeActivity is paused or backgrounded.
 */
@OptIn(markerClass = UnstableApi.class)
public class PlaybackService extends MediaSessionService {
    private ExoPlayer player;
    private MediaSession session;

    @Override
    public void onCreate() {
        super.onCreate();
        try {
            DefaultMediaNotificationProvider provider =
                    new DefaultMediaNotificationProvider.Builder(this).build();
            provider.setSmallIcon(R.drawable.ic_stat_polarb);
            setMediaNotificationProvider(provider);
        } catch (Throwable t) {
            PlaybackBridge.log("notification provider: " + t);
        }

        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(C.USAGE_MEDIA)
                .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
                .build();

        player = new ExoPlayer.Builder(this)
                .setAudioAttributes(attrs, true)
                .setHandleAudioBecomingNoisy(true)
                .build();

        session = new MediaSession.Builder(this, player)
                .setId("polarb")
                .build();

        PlaybackBridge.attach(this, player, session);

        player.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int playbackState) {
                PlaybackBridge.onPlaybackState(playbackState);
                if (playbackState == Player.STATE_ENDED) {
                    PlaybackBridge.onEnded();
                }
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                PlaybackBridge.onIsPlaying(isPlaying);
            }

            @Override
            public void onPlayerError(PlaybackException error) {
                PlaybackBridge.onError(error == null ? "playback error" : String.valueOf(error.getErrorCodeName()));
            }
        });
    }

    @Nullable
    @Override
    public MediaSession onGetSession(MediaSession.ControllerInfo controllerInfo) {
        return session;
    }

    @Override
    public void onTaskRemoved(@Nullable Intent rootIntent) {
        if (player == null || !player.getPlayWhenReady() || player.getMediaItemCount() == 0) {
            stopSelf();
        }
        super.onTaskRemoved(rootIntent);
    }

    @Override
    public void onDestroy() {
        PlaybackBridge.detach(this);
        if (session != null) {
            session.release();
            session = null;
        }
        if (player != null) {
            player.release();
            player = null;
        }
        super.onDestroy();
    }
}
