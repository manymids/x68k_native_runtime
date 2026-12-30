package xnr.app;

import android.view.KeyEvent;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;

/**
 * What the game pads hold that are attached to the phone, by cable or by radio:
 * the switches of a stick, and keys by their X68000 numbers. The keys are those
 * of the pad on the screen.
 */
final class Gamepads {
    /** The ways that a stick or a cross leans. */
    private static final class One {
        final int device;
        final Set<String> buttons = new LinkedHashSet<>();
        final Set<String> leans = new LinkedHashSet<>();

        One(int device) {
            this.device = device;
        }
    }

    /** In the order they were first used: the first is on port 0. */
    private final List<One> all = new ArrayList<>();

    /** Whether the button means anything. */
    boolean button(int device, int code, boolean down) {
        String name = name(code);
        if (name == null) {
            return false;
        }
        Set<String> buttons = of(device).buttons;
        // Two buttons may be one switch, so each is kept by its own code.
        String place = code + " " + name;
        if (down) {
            buttons.add(place);
        } else {
            buttons.remove(place);
        }
        return true;
    }

    /** The stick, the cross where it comes as one, and the triggers. All from -1 to 1, down and right above 0. */
    void axes(int device, float x, float y, float hatX, float hatY, float left, float right) {
        Set<String> leans = of(device).leans;
        leans.clear();
        lean(leans, x, y);
        lean(leans, hatX, hatY);
        if (left > 0.4f) {
            leans.add("63");
        }
        if (right > 0.4f) {
            leans.add("1d");
        }
    }

    /** One that is gone holds nothing any more, and leaves its port. */
    void gone(int device) {
        all.removeIf(one -> one.device == device);
    }

    void release() {
        for (One one : all) {
            one.buttons.clear();
            one.leans.clear();
        }
    }

    /** The switches that are held on the stick of a port. */
    Set<String> switches(int port) {
        Set<String> held = new LinkedHashSet<>();
        if (port < all.size()) {
            gather(all.get(port), held, false);
        }
        return held;
    }

    /** The keys that are held on any of the two. */
    Set<String> keys() {
        Set<String> held = new LinkedHashSet<>();
        for (int port = 0; port < Math.min(2, all.size()); port++) {
            gather(all.get(port), held, true);
        }
        return held;
    }

    private static void gather(One one, Set<String> held, boolean keys) {
        Set<String> names = new LinkedHashSet<>(one.leans);
        for (String place : one.buttons) {
            names.add(place.substring(place.indexOf(' ') + 1));
        }
        for (String name : names) {
            // The numbers of keys begin with a digit.
            if (Character.isDigit(name.charAt(0)) == keys) {
                held.add(name);
            }
        }
    }

    private One of(int device) {
        for (One one : all) {
            if (one.device == device) {
                return one;
            }
        }
        One one = new One(device);
        all.add(one);
        return one;
    }

    private static String name(int code) {
        switch (code) {
            case KeyEvent.KEYCODE_DPAD_UP:
                return "up";
            case KeyEvent.KEYCODE_DPAD_DOWN:
                return "down";
            case KeyEvent.KEYCODE_DPAD_LEFT:
                return "left";
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                return "right";
            case KeyEvent.KEYCODE_BUTTON_A:
            case KeyEvent.KEYCODE_BUTTON_X:
                return "a";
            case KeyEvent.KEYCODE_BUTTON_B:
            case KeyEvent.KEYCODE_BUTTON_Y:
                return "b";
            case KeyEvent.KEYCODE_BUTTON_START:
                return "35";
            case KeyEvent.KEYCODE_BUTTON_SELECT:
                return "01";
            case KeyEvent.KEYCODE_BUTTON_L1:
                return "02";
            case KeyEvent.KEYCODE_BUTTON_R1:
                return "03";
            case KeyEvent.KEYCODE_BUTTON_L2:
                return "63";
            case KeyEvent.KEYCODE_BUTTON_R2:
                return "1d";
            default:
                return null;
        }
    }

    /** Eight directions of the same width, from the middle to the half on nothing. */
    static void lean(Set<String> into, double across, double down) {
        double far = Math.hypot(across, down);
        if (far >= 0.5) {
            Pad.ways(into, across, down);
        }
    }
}
