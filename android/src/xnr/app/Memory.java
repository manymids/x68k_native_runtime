package xnr.app;

import android.content.Context;
import android.content.SharedPreferences;

/** The main memory of the guest in MB, which the user has chosen for all runs to come. */
final class Memory {
    static final int[] SIZES = {1, 2, 4, 6, 8, 10, 12};
    private static final int MOST = 12;
    private static final String KEY = "memory";

    private Memory() {
    }

    static int chosen(Context context) {
        return kept(context).getInt(KEY, MOST);
    }

    static void choose(Context context, int size) {
        kept(context).edit().putInt(KEY, size).apply();
    }

    private static SharedPreferences kept(Context context) {
        return context.getSharedPreferences("settings", Context.MODE_PRIVATE);
    }
}
