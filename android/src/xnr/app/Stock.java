package xnr.app;

/**
 * The sound between the game and the speaker. The two have clocks of their own,
 * so this also tells how fast the speaker has to be. It has no Android in it.
 */
final class Stock {
    /** Bytes of one sample, left and right. */
    static final int SAMPLE = 4;

    private final int rate;
    /** Samples that are to wait here and in the speaker together. */
    private int wanted;
    private final int most;
    private final byte[] ring;
    private int first;
    private int stored;
    /** What waits, without the steps of the pieces. */
    private double usual;
    private boolean closed;
    /** Bytes that were thrown away. */
    private long dropped;

    /** With so many milliseconds waiting at first, and at most. */
    Stock(int rate, int milliseconds, int most) {
        this.rate = rate;
        wanted = rate * milliseconds / 1000;
        this.most = rate * most / 1000;
        ring = new byte[this.most * SAMPLE];
        usual = wanted;
    }

    /**
     * The speaker takes what it has room for, so what stays here is too late.
     * When it is more than is wanted in all, all but the newest third goes.
     */
    synchronized void put(byte[] sound, int length) {
        int room = wanted * SAMPLE;
        int keep = wanted / 3 * SAMPLE;
        if (stored + length > room) {
            int gone = Math.min(stored, stored + length - keep);
            first = (first + gone) % ring.length;
            stored -= gone;
            dropped += gone;
        }
        int from = stored + length > room ? length - keep : 0;
        dropped += from;
        int more = length - from;
        int end = (first + stored) % ring.length;
        int straight = Math.min(more, ring.length - end);
        System.arraycopy(sound, from, ring, end, straight);
        System.arraycopy(sound, from + straight, ring, 0, more - straight);
        stored += more;
        notifyAll();
    }

    /**
     * Fill some of the buffer and tell how much, or 0 when nothing came for so
     * many milliseconds, or -1 when it is closed.
     */
    synchronized int take(byte[] sound, long milliseconds) throws InterruptedException {
        long end = System.nanoTime() + milliseconds * 1_000_000;
        while (!closed && stored == 0) {
            long left = (end - System.nanoTime()) / 1_000_000;
            if (left <= 0) {
                return 0;
            }
            wait(left);
        }
        if (closed) {
            return -1;
        }
        int length = Math.min(sound.length, stored);
        int straight = Math.min(length, ring.length - first);
        System.arraycopy(ring, first, sound, 0, straight);
        System.arraycopy(ring, 0, sound, straight, length - straight);
        first = (first + length) % ring.length;
        stored -= length;
        return length;
    }

    /** A sound broke off, so this device needs more: 20 ms at a time. */
    synchronized void more() {
        wanted = Math.min(most, wanted + rate / 50);
    }

    /** The speaker begins, or begins again: what waits is as it should be. */
    synchronized int begin() {
        usual = wanted;
        return wanted;
    }

    /**
     * The speed for the speaker, which has so many samples: a little faster when
     * much waits, and slower when little does. It is 0.5 % at most, which nobody
     * hears.
     */
    synchronized int speed(int speaker) {
        usual += (speaker + stored / SAMPLE - usual) / 64;
        double over = Math.max(-1, Math.min(1, (usual - wanted) / wanted * 2));
        return (int) Math.round(rate * (1 + over * 0.005));
    }

    /** Whether anybody would hear it. */
    static boolean loud(byte[] sound, int length) {
        for (int at = 1; at < length; at += 2) {
            // The high byte is 0 or -1 below 1/128 of the loudest.
            if (sound[at] > 0 || sound[at] < -1) {
                return true;
            }
        }
        return false;
    }

    synchronized long dropped() {
        return dropped / SAMPLE;
    }

    synchronized void close() {
        closed = true;
        notifyAll();
    }
}
