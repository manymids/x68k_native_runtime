package xnr.app;

import java.nio.ByteBuffer;

/**
 * The newest picture on its way from the one who reads to the one who draws.
 * Drawing waits for the screen, and what is read has the sound in it, so the
 * reader never waits for the drawer. A picture that was not taken yet is gone
 * when the next one comes.
 */
final class Newest {
    static final class Picture {
        int width;
        int height;
        ByteBuffer dots = ByteBuffer.allocate(0);
    }

    /** What {@link #take} gives when the last picture is to be drawn once more. */
    static final Picture SAME = new Picture();
    /** About three pictures of a game. A finger does not notice it. */
    private static final long PATIENCE = 50_000_000;

    private Picture coming = new Picture();
    private Picture taken = new Picture();
    private boolean here;
    private boolean again;
    private long asked;
    private boolean closed;
    private int skipped;

    /** The dots are copied. */
    synchronized void put(int width, int height, ByteBuffer dots) {
        if (here) {
            skipped++;
        }
        if (coming.dots.capacity() < dots.remaining()) {
            coming.dots = ByteBuffer.allocate(dots.remaining());
        }
        coming.dots.clear();
        coming.dots.put(dots);
        coming.dots.flip();
        coming.width = width;
        coming.height = height;
        here = true;
        notifyAll();
    }

    /**
     * What is around the picture has changed. It is drawn with the next picture,
     * as drawing it alone would hold that one up, or alone if none comes soon.
     */
    synchronized void again() {
        if (!again) {
            again = true;
            asked = System.nanoTime();
            notifyAll();
        }
    }

    /** Waits for one. It is the caller's until the next call. Null after the end. */
    synchronized Picture take() throws InterruptedException {
        while (!here && !closed) {
            if (!again) {
                wait();
                continue;
            }
            long left = asked + PATIENCE - System.nanoTime();
            if (left <= 0) {
                again = false;
                return SAME;
            }
            wait(left / 1_000_000 + 1);
        }
        if (closed) {
            return null;
        }
        again = false;
        Picture next = coming;
        coming = taken;
        taken = next;
        here = false;
        return next;
    }

    /** Whether the dots are not all alike. */
    static boolean hasMore(ByteBuffer dots) {
        for (int at = 2; at + 1 < dots.limit(); at += 2) {
            if (dots.getShort(at) != dots.getShort(0)) {
                return true;
            }
        }
        return false;
    }

    synchronized void close() {
        closed = true;
        notifyAll();
    }

    synchronized int skipped() {
        return skipped;
    }
}
