package xnr.app;

import android.util.Log;
import java.io.BufferedReader;
import java.io.DataInputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;

/** The program `xnr play` and its pipes. crates/xnr-cli/src/play.rs has the form of the messages. */
final class Runtime {
    interface Host {
        /** RGB565 dots. The buffer is used again after this returns. */
        void picture(int width, int height, ByteBuffer dots);

        /** 16 bits, left and right. The bytes are used again after this returns. */
        void sound(byte[] samples, int length);

        /** Messages of MIDI with their times: Score. The bytes are used again after this returns. */
        void midi(byte[] records, int length);

        void ended(String why);

        /** What came of `save` or `load`. */
        void kept(String said);

        /** A line that the program says beside the messages. */
        void said(String line);
    }

    private static final int PICTURE = 0x50524E58; // "XNRP", the low byte first
    private static final int SOUND = 0x53524E58;
    private static final int MIDI = 0x4D524E58;
    private static final int STATE = 0x54524E58;
    private static final int END = 0x45524E58;
    private static final int MOST = 800 * 600 * 2;

    private final Process process;
    /** The pipe may be full, so the thread of the touches does not write. */
    private final ExecutorService writer = Executors.newSingleThreadExecutor();

    Runtime(List<String> command, File folder, Host host) throws IOException {
        process = new ProcessBuilder(command).directory(folder).start();
        new Thread(() -> log(host), "xnr-log").start();
        new Thread(() -> host.ended(read(host)), "xnr-pictures").start();
    }

    /** A line for the program. */
    void say(String line) {
        try {
            writer.execute(() -> {
                try {
                    OutputStream out = process.getOutputStream();
                    out.write((line + "\n").getBytes(StandardCharsets.UTF_8));
                    out.flush();
                } catch (IOException gone) {
                    // The reader of the pictures tells why it ended.
                }
            });
        } catch (RejectedExecutionException stopped) {
            // Nobody plays any more.
        }
    }

    void stop() {
        say("quit");
        writer.shutdown();
    }

    private String read(Host host) {
        byte[] head = new byte[16];
        byte[] body = new byte[MOST];
        ByteBuffer fields = ByteBuffer.wrap(head).order(ByteOrder.LITTLE_ENDIAN);
        try (DataInputStream in = new DataInputStream(process.getInputStream())) {
            while (true) {
                in.readFully(head);
                int kind = fields.getInt(0);
                int length = fields.getInt(12);
                if (length < 0 || length > MOST) {
                    throw new IOException("a message of " + length + " bytes");
                }
                in.readFully(body, 0, length);
                if (kind == END) {
                    return new String(body, 0, length, StandardCharsets.UTF_8);
                }
                if (kind == STATE) {
                    host.kept(new String(body, 0, length, StandardCharsets.UTF_8));
                    continue;
                }
                if (kind == MIDI) {
                    host.midi(body, length);
                    continue;
                }
                if (kind == SOUND) {
                    if (length % Stock.SAMPLE != 0) {
                        throw new IOException("a part of a sample");
                    }
                    host.sound(body, length);
                    continue;
                }
                int width = fields.getShort(4);
                int height = fields.getShort(6);
                if (kind != PICTURE || width <= 0 || height <= 0 || width * height * 2 != length) {
                    throw new IOException("not a message");
                }
                host.picture(width, height, ByteBuffer.wrap(body, 0, length));
            }
        } catch (IOException broken) {
            process.destroy();
            return "xnr: " + broken;
        }
    }

    private void log(Host host) {
        try (BufferedReader said = new BufferedReader(new InputStreamReader(process.getErrorStream(), StandardCharsets.UTF_8))) {
            for (String line = said.readLine(); line != null; line = said.readLine()) {
                host.said(line);
            }
        } catch (IOException gone) {
            Log.i("xnr", "no more is said");
        }
    }
}
