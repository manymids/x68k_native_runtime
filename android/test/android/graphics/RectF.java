package android.graphics;

/** What the test on a computer needs of the class of Android. */
public class RectF {
    public float left;
    public float top;
    public float right;
    public float bottom;

    public void set(float left, float top, float right, float bottom) {
        this.left = left;
        this.top = top;
        this.right = right;
        this.bottom = bottom;
    }

    public final float width() {
        return right - left;
    }

    public final float height() {
        return bottom - top;
    }

    public final float centerX() {
        return (left + right) / 2;
    }

    public final float centerY() {
        return (top + bottom) / 2;
    }
}
