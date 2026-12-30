package xnr.app;

import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.os.Process;
import android.util.Log;
import java.util.Locale;
import java.util.function.Consumer;

/** Plays the sound of a game on a thread of its own. */
final class Speaker {
    /** As xnr-sound makes it. */
    private static final int RATE = 62_500;
    /**
     * Milliseconds that wait. The game brings 18 at a time and Android takes 20,
     * and a frame that is late comes up to 50 after the one before.
     */
    private static final int WAITING = 100;
    /** So many when that is not enough. */
    private static final int MOST = 160;
    /** After so many milliseconds without sound the speaker rests. */
    private static final long REST = 500;

    private final Stock stock = new Stock(RATE, WAITING, MOST);

    private final Consumer<String> record;

    /** It tells the record at its end how it went. */
    Speaker(Consumer<String> record) {
        this.record = record;
        new Thread(this::play, "xnr-sound").start();
    }

    void sound(byte[] samples, int length) {
        stock.put(samples, length);
    }

    void close() {
        stock.close();
    }

    private void play() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
        AudioTrack track;
        try {
            int least = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT);
            track = new AudioTrack.Builder()
                    .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME).build())
                    .setAudioFormat(new AudioFormat.Builder().setSampleRate(RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build())
                    .setBufferSizeInBytes(Math.max(least, RATE * MOST / 1000 * Stock.SAMPLE))
                    .build();
        } catch (IllegalArgumentException | UnsupportedOperationException none) {
            Log.w("xnr", "no sound", none);
            return;
        }
        byte[] piece = new byte[RATE / 100 * Stock.SAMPLE];
        boolean playing = false;
        int speed = RATE;
        int written = 0;
        int underruns = 0;
        long began = System.nanoTime();
        // When it was late, and which of these were in the middle of a sound.
        StringBuilder late = new StringBuilder();
        boolean loud = false;
        try {
            for (int length = stock.take(piece, REST); length >= 0; length = stock.take(piece, REST)) {
                if (length == 0) {
                    if (playing) {
                        track.pause();
                        playing = false;
                    }
                    continue;
                }
                // Both numbers go round alike.
                int waiting = written - track.getPlaybackHeadPosition();
                if (!playing || track.getUnderrunCount() != underruns) {
                    if (playing) {
                        late.append(String.format(Locale.ROOT, " %.1f%s", (System.nanoTime() - began) / 1e9, loud ? "" : " (silent)"));
                        if (loud) {
                            stock.more();
                        }
                    }
                    underruns = track.getUnderrunCount();
                    int wanted = stock.begin();
                    // Android plays nothing until so much is there.
                    track.setBufferSizeInFrames(wanted);
                    byte[] silence = new byte[Math.max(0, wanted - waiting) * Stock.SAMPLE];
                    if (!playing) {
                        track.play();
                        playing = true;
                    }
                    written += Math.max(0, track.write(silence, 0, silence.length)) / Stock.SAMPLE;
                    waiting = written - track.getPlaybackHeadPosition();
                }
                int better = stock.speed(waiting + length / Stock.SAMPLE);
                if (speed != better) {
                    speed = better;
                    track.setPlaybackRate(speed);
                }
                int done = track.write(piece, 0, length);
                if (done < 0) {
                    Log.w("xnr", "no more sound: " + done);
                    break;
                }
                written += done / Stock.SAMPLE;
                loud = Stock.loud(piece, length);
            }
        } catch (InterruptedException stopped) {
            Log.i("xnr", "the sound was stopped");
        } finally {
            record.accept("sound: " + (long) written * 1000 / RATE + " ms, late at" + (late.length() > 0 ? late : " no time") + " (s), "
                    + track.getUnderrunCount() + " underruns, "
                    + stock.dropped() * 1000 / RATE + " ms dropped, a buffer of "
                    + track.getBufferSizeInFrames() * 1000 / RATE + " ms, the last speed " + speed);
            track.release();
        }
    }
}
