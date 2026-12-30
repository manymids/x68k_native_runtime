package xnr.app;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;

/** What happened while games were played: one line each, for who looks into a problem later. */
final class Record {
    private static final long MOST = 100_000;

    private final Path file;
    private final Path before;

    /** The file and one older one stay in the folder. */
    Record(File folder) {
        file = new File(folder, "record.txt").toPath();
        before = new File(folder, "record-before.txt").toPath();
    }

    /** No game stops because this cannot be written. */
    void add(String line) {
        // The old screen may still write while the new one begins.
        synchronized (Record.class) {
            write(line);
        }
    }

    private void write(String line) {
        try {
            if (Files.exists(file) && Files.size(file) > MOST) {
                Files.move(file, before, StandardCopyOption.REPLACE_EXISTING);
            }
            String now = new SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.ROOT).format(new Date());
            Files.write(file, (now + " " + line + "\n").getBytes(StandardCharsets.UTF_8),
                    StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        } catch (IOException full) {
            android.util.Log.i("xnr", "not recorded: " + line);
        }
    }
}
