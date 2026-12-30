package android.view;

/** What the test on a computer needs of the class of Android. */
public final class MotionEvent {
    public static final int ACTION_DOWN = 0;
    public static final int ACTION_UP = 1;
    public static final int ACTION_MOVE = 2;
    public static final int ACTION_CANCEL = 3;
    public static final int ACTION_POINTER_DOWN = 5;
    public static final int ACTION_POINTER_UP = 6;

    private final int action;
    private final int index;
    private final float[] places;

    /** The places are across and down for each finger. */
    public MotionEvent(int action, int index, float... places) {
        this.action = action;
        this.index = index;
        this.places = places;
    }

    public int getActionMasked() {
        return action;
    }

    public int getActionIndex() {
        return index;
    }

    public int getPointerCount() {
        return places.length / 2;
    }

    public float getX(int at) {
        return places[at * 2];
    }

    public float getY(int at) {
        return places[at * 2 + 1];
    }
}
