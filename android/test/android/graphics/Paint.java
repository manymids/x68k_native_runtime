package android.graphics;

/** What the test on a computer needs of the class of Android. */
public class Paint {
    public static final int ANTI_ALIAS_FLAG = 1;

    public enum Style { FILL, STROKE }

    public enum Align { CENTER }

    private float size;

    public Paint(int flags) {
    }

    public void setStyle(Style style) {
    }

    public void setColor(int color) {
    }

    public void setTextAlign(Align align) {
    }

    public void setStrokeWidth(float width) {
    }

    public void setTextSize(float size) {
        this.size = size;
    }

    public float getTextSize() {
        return size;
    }
}
