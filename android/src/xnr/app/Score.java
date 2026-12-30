package xnr.app;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/**
 * When each message of MIDI goes to the instrument. The game tells them a
 * picture at a time, with the time of its own machine, so all of them wait a
 * little and go out as far apart as they were. It has no Android in it.
 */
final class Score {
    interface Player {
        void send(byte[] from, int at, int length, long nanoseconds);
    }

    /** As long as the sound waits in the speaker, so that both are heard together. */
    static final long WAIT = 100_000_000;
    private static final long FAR = 300_000_000;

    private boolean begun;
    private boolean rests;
    private int last;
    /** The time of the machine that does not go round, and what makes it the time here. */
    private long time;
    private long offset;
    private long latest = Long.MIN_VALUE;

    /** Records of `XNRM`: crates/xnr-cli/src/play.rs. */
    void put(byte[] body, int length, long now, Player player) {
        ByteBuffer fields = ByteBuffer.wrap(body).order(ByteOrder.LITTLE_ENDIAN);
        int from = 0;
        while (from + 6 <= length) {
            int micros = fields.getInt(from);
            int size = fields.getShort(from + 4) & 0xFFFF;
            from += 6;
            if (size == 0 || from + size > length) {
                return;
            }
            time += (micros - last) * 1000L;
            last = micros;
            long due = time + offset;
            if (!begun || due < now || due > now + FAR) {
                // It was late, or it goes on from another moment.
                begun = true;
                due = now + WAIT;
                offset = due - time;
            }
            latest = Math.max(latest, due);
            // In a rest no note begins. One without strength is an end.
            boolean begins = (body[from] & 0xF0) == 0x90 && size == 3 && body[from + 2] != 0;
            if (!rests || !begins) {
                player.send(body, from, size, latest);
            }
            from += size;
        }
    }

    /** The game stands still: what sounds is ended, after what is under way. */
    void rest(boolean rests, long now, Player player) {
        if (rests && !this.rests) {
            silence(Math.max(latest, now), player);
        }
        this.rests = rests;
    }

    static void silence(long when, Player player) {
        for (int channel = 0; channel < 16; channel++) {
            byte status = (byte) (0xB0 | channel);
            player.send(new byte[] {status, 120, 0, status, 123, 0}, 0, 6, when);
        }
    }
}
