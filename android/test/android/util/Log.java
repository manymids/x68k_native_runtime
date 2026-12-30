package android.util;

/** What the test on a computer needs of the class of Android. */
public final class Log {
    private Log() {
    }

    public static int i(String tag, String text) {
        System.err.println(tag + ": " + text);
        return 0;
    }
}
