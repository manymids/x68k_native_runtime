package xnr.app;

import android.content.Context;
import android.media.midi.MidiDevice;
import android.media.midi.MidiDeviceInfo;
import android.media.midi.MidiInputPort;
import android.media.midi.MidiManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.Consumer;

/** An instrument of MIDI that Android knows: one at a cable or by radio, or another app that is one. */
final class Instrument {
    /** Messages that wait for the instrument to open. */
    private static final int MOST = 4096;

    private final MidiDeviceInfo info;
    private final Consumer<String> record;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Score score = new Score();
    private final List<byte[]> waiting = new ArrayList<>();
    private MidiDevice device;
    private MidiInputPort port;
    private boolean closed;
    private long sent;
    private long refused;

    /** Null when there is none. */
    static Instrument find(Context context, Consumer<String> record) {
        MidiManager manager = context.getSystemService(MidiManager.class);
        if (manager != null) {
            for (MidiDeviceInfo info : manager.getDevices()) {
                // What takes messages has a port to put them in.
                if (info.getInputPortCount() > 0) {
                    return new Instrument(manager, info, record);
                }
            }
        }
        return null;
    }

    private Instrument(MidiManager manager, MidiDeviceInfo info, Consumer<String> record) {
        this.info = info;
        this.record = record;
        manager.openDevice(info, this::opened, handler);
    }

    private synchronized void opened(MidiDevice device) {
        this.device = device;
        int first = first();
        port = device == null || closed || first < 0
                ? null
                : device.openInputPort(info.getPorts()[first].getPortNumber());
        Bundle about = info.getProperties();
        record.accept("midi: " + about.getString(MidiDeviceInfo.PROPERTY_NAME) + (port == null ? " cannot be opened" : ""));
        if (port == null) {
            closed = true;
            shut();
        }
        for (byte[] message : waiting) {
            send(message, 0, message.length, System.nanoTime());
        }
        waiting.clear();
    }

    private int first() {
        MidiDeviceInfo.PortInfo[] ports = info.getPorts();
        for (int at = 0; at < ports.length; at++) {
            if (ports[at].getType() == MidiDeviceInfo.PortInfo.TYPE_INPUT) {
                return at;
            }
        }
        return -1;
    }

    synchronized void put(byte[] records, int length) {
        score.put(records, length, System.nanoTime(), this::send);
    }

    synchronized void rest(boolean rests) {
        score.rest(rests, System.nanoTime(), this::send);
    }

    private void send(byte[] from, int at, int length, long when) {
        if (closed) {
            return;
        }
        if (port == null) {
            if (waiting.size() < MOST) {
                waiting.add(Arrays.copyOfRange(from, at, at + length));
            }
            return;
        }
        try {
            port.send(from, at, length, when);
            sent++;
        } catch (IOException gone) {
            // The cable was pulled out.
            refused++;
        }
    }

    synchronized void close() {
        if (closed) {
            return;
        }
        if (port != null) {
            try {
                port.flush();
            } catch (IOException gone) {
                refused++;
            }
            Score.silence(System.nanoTime(), this::send);
        }
        closed = true;
        record.accept("midi: " + sent + " messages, " + refused + " refused");
        // What was sent has to arrive before the way is gone.
        handler.postDelayed(this::shut, 200);
    }

    private synchronized void shut() {
        try {
            if (port != null) {
                port.close();
            }
            if (device != null) {
                device.close();
            }
        } catch (IOException gone) {
            refused++;
        }
    }
}
