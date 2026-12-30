package xnr.app;

import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.view.MotionEvent;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.function.Consumer;

/**
 * What the fingers hold: a stick on the left, two buttons on the right and keys
 * in the corners. It says what has changed as lines of an input log.
 *
 * A person approved this layout as it is (the user, 2026-12-25), so ask before
 * moving anything.
 */
final class Pad {
    /** The names of the stick and the keys that do the same, by their X68000 numbers. */
    private static final String[][] SWITCHES = {
        {"up", "3c"}, {"down", "3e"}, {"left", "3b"}, {"right", "3d"}, {"a", "2a"}, {"b", "2b"},
    };

    private static final class Spot {
        final RectF place = new RectF();
        final String label;
        /** A switch of the stick, or the number of a key, or neither for the change of the mode. */
        final String what;
        final boolean key;

        Spot(String label, String what, boolean key) {
            this.label = label;
            this.what = what;
            this.key = key;
        }
    }

    private final Consumer<String> say;
    private final List<Spot> spots = new ArrayList<>();
    private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG);
    private float stickX;
    private float stickY;
    private float stickSize;
    private boolean stickIsKeys;
    private Set<String> touched = new LinkedHashSet<>();
    private Set<String> touchedKeys = new LinkedHashSet<>();
    private final Gamepads gamepads = new Gamepads();
    private Set<String> second = new LinkedHashSet<>();
    /** What the fingers and the first game pad hold together. */
    private Set<String> held = new LinkedHashSet<>();
    private Set<String> keys = new LinkedHashSet<>();

    Pad(Consumer<String> say) {
        this.say = say;
        line.setStyle(Paint.Style.STROKE);
        line.setColor(0x90FFFFFF);
        text.setColor(0xB0FFFFFF);
        text.setTextAlign(Paint.Align.CENTER);
        for (String[] key : new String[][] {
            {"ESC", "01"}, {"1", "02"}, {"2", "03"}, {"SPACE", "35"}, {"RET", "1d"}, {"F1", "63"}}) {
            spots.add(new Spot(key[0], key[1], true));
        }
        spots.add(new Spot("MODE", null, false));
        spots.add(new Spot("A", "a", false));
        spots.add(new Spot("B", "b", false));
    }

    void resize(int width, int height) {
        float unit = height / 12f;
        line.setStrokeWidth(unit / 14);
        text.setTextSize(unit * 0.48f);
        stickSize = unit * 2.2f;
        stickX = unit * 2.6f;
        stickY = height - unit * 3.2f;
        float side = unit * 1.5f;
        for (int at = 0; at < 7; at++) {
            // Four keys at the left edge and three at the right one.
            float x = at < 4 ? unit * 0.2f + at % 2 * (side + unit * 0.3f) : width - unit * 2 - (at - 4) % 2 * (side + unit * 0.3f);
            float y = unit * 0.3f + (at < 4 ? at / 2 : (at - 4) / 2) * unit * 1.5f;
            spots.get(at).place.set(x, y, x + side + unit * 0.2f, y + unit * 1.2f);
        }
        round(spots.get(7), width - unit * 1.6f, height - unit * 4.4f, unit * 1.3f);
        round(spots.get(8), width - unit * 3.2f, height - unit * 1.9f, unit * 1.3f);
    }

    private static void round(Spot spot, float x, float y, float size) {
        spot.place.set(x - size, y - size, x + size, y + size);
    }

    void draw(Canvas canvas) {
        canvas.drawCircle(stickX, stickY, stickSize, line);
        for (String[] each : SWITCHES) {
            if (held.contains(each[0]) && each[0].length() > 1) {
                float x = each[0].equals("left") ? -1 : each[0].equals("right") ? 1 : 0;
                float y = each[0].equals("up") ? -1 : each[0].equals("down") ? 1 : 0;
                canvas.drawLine(stickX, stickY, stickX + x * stickSize, stickY + y * stickSize, line);
            }
        }
        for (Spot spot : spots) {
            boolean down = spot.key ? keys.contains(spot.what) : held.contains(spot.what);
            line.setStyle(down ? Paint.Style.FILL : Paint.Style.STROKE);
            float corner = spot.what != null && !spot.key ? spot.place.width() / 2 : spot.place.height() / 4;
            canvas.drawRoundRect(spot.place, corner, corner, line);
            String label = spot.what != null ? spot.label : stickIsKeys ? "KEY" : "JOY";
            canvas.drawText(label, spot.place.centerX(), spot.place.centerY() + text.getTextSize() * 0.35f, text);
        }
        line.setStyle(Paint.Style.STROKE);
    }

    /** Returns whether anything looks different now. */
    boolean touch(MotionEvent event, int width) {
        int action = event.getActionMasked();
        Set<String> nowHeld = new LinkedHashSet<>();
        Set<String> nowKeys = new LinkedHashSet<>();
        boolean over = action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL;
        for (int at = 0; at < event.getPointerCount() && !over; at++) {
            if (action == MotionEvent.ACTION_POINTER_UP && at == event.getActionIndex()) {
                continue;
            }
            float x = event.getX(at);
            float y = event.getY(at);
            Spot spot = spotAt(x, y);
            if (spot == null) {
                stick(x, y, width, nowHeld);
            } else if (spot.what != null) {
                (spot.key ? nowKeys : nowHeld).add(spot.what);
            }
        }
        boolean began = action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN;
        if (began) {
            Spot spot = spotAt(event.getX(event.getActionIndex()), event.getY(event.getActionIndex()));
            if (spot != null && spot.what == null) {
                change(new LinkedHashSet<>(), keys);
                stickIsKeys = !stickIsKeys;
                touched = nowHeld;
                touchedKeys = nowKeys;
                settle();
                return true;
            }
        }
        touched = nowHeld;
        touchedKeys = nowKeys;
        return settle();
    }

    /** A button of a game pad. Returns whether it means anything. */
    boolean button(int device, int code, boolean down) {
        boolean known = gamepads.button(device, code, down);
        settle();
        return known;
    }

    void axes(int device, float x, float y, float hatX, float hatY, float left, float right) {
        gamepads.axes(device, x, y, hatX, hatY, left, right);
        settle();
    }

    /** A game pad was taken away. */
    void gone(int device) {
        gamepads.gone(device);
        settle();
    }

    private boolean settle() {
        Set<String> two = gamepads.switches(1);
        if (!two.equals(second)) {
            say.accept("joystick 1 " + String.join(" ", two));
            second = two;
        }
        Set<String> nowHeld = new LinkedHashSet<>(touched);
        nowHeld.addAll(gamepads.switches(0));
        Set<String> nowKeys = new LinkedHashSet<>(touchedKeys);
        nowKeys.addAll(gamepads.keys());
        return change(nowHeld, nowKeys);
    }

    /** Lets go of all, for when the touches end without a word. */
    void release() {
        touched = new LinkedHashSet<>();
        touchedKeys = new LinkedHashSet<>();
        gamepads.release();
        settle();
    }

    private Spot spotAt(float x, float y) {
        for (Spot spot : spots) {
            float room = spot.place.height() / 8;
            if (x >= spot.place.left - room && x <= spot.place.right + room
                    && y >= spot.place.top - room && y <= spot.place.bottom + room) {
                return spot;
            }
        }
        return null;
    }

    private void stick(float x, float y, int width, Set<String> into) {
        double across = x - stickX;
        double down = y - stickY;
        double far = Math.hypot(across, down);
        if (x > width / 3f || far > stickSize * 2 || far < stickSize * 0.25) {
            return;
        }
        ways(into, across, down);
    }

    /** Eight directions of the same width. */
    static void ways(Set<String> into, double across, double down) {
        double edge = Math.hypot(across, down) * Math.sin(Math.PI / 8);
        if (down < -edge) {
            into.add("up");
        } else if (down > edge) {
            into.add("down");
        }
        if (across < -edge) {
            into.add("left");
        } else if (across > edge) {
            into.add("right");
        }
    }

    private boolean change(Set<String> nowHeld, Set<String> nowKeys) {
        if (nowHeld.equals(held) && nowKeys.equals(keys)) {
            return false;
        }
        if (stickIsKeys) {
            for (String[] each : SWITCHES) {
                key(each[0], each[1], held.contains(each[0]), nowHeld.contains(each[0]));
            }
        } else if (!nowHeld.equals(held)) {
            say.accept("joystick 0 " + String.join(" ", nowHeld));
        }
        for (Spot spot : spots) {
            if (spot.key) {
                key(spot.label, spot.what, keys.contains(spot.what), nowKeys.contains(spot.what));
            }
        }
        held = nowHeld;
        keys = nowKeys;
        return true;
    }

    private void key(String name, String number, boolean was, boolean is) {
        if (was != is) {
            say.accept((is ? "press " : "release ") + name + " " + number);
        }
    }
}
