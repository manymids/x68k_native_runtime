package xnr.app;

import android.content.Context;
import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.List;

/**
 * A game that the user has put on the device: a folder with the files of its
 * disk in "disk", or an image of it as "disk.hdf", "disk.hds", "disk.xdf" or
 * "disk.2hd", and with "game.txt", which has an argument of `xnr play` on
 * each line. "title.txt" may say how it is shown.
 */
final class Game {
    /** The name of the folder. */
    final String name;
    final Title title;
    private final File given;
    private final File own;

    private Game(File given, File ownGames) {
        this.name = given.getName();
        this.given = given;
        this.title = new Title(given);
        this.own = new File(ownGames, name);
    }

    /** Where the user puts games: a computer can write there without a permission. */
    static File folder(Context context) {
        return new File(context.getExternalFilesDir(null), "games");
    }

    static List<Game> all(Context context) {
        List<Game> games = new ArrayList<>();
        File[] found = folder(context).listFiles(file -> new File(file, "game.txt").isFile());
        if (found != null) {
            for (File file : found) {
                games.add(new Game(file, new File(context.getFilesDir(), "games")));
            }
        }
        games.sort(Comparator.comparing((Game game) -> game.title.name).thenComparing(game -> game.name));
        return games;
    }

    static Game named(Context context, String name) {
        for (Game game : all(context)) {
            if (game.name.equals(name)) {
                return game;
            }
        }
        return null;
    }

    /** Where it was left. */
    States states() {
        own.mkdirs();
        return new States(own);
    }

    /**
     * The command that plays it, from a state if there is one to go on from, and with MIDI if there is an instrument. The game runs on a copy of its disk in the
     * app's own storage, which keeps what the game saves.
     */
    List<String> command(Context context, File state, boolean midi) throws IOException {
        File disk = Disk.own(Disk.given(given), own);
        List<String> command = Cores.faster(new File("/sys/devices/system/cpu"), new File("/system/bin/taskset"));
        command.addAll(Arrays.asList(new File(context.getApplicationInfo().nativeLibraryDir, "libxnr.so").getPath(), "play", "--sound"));
        if (midi) {
            command.add("--midi");
        }
        if (state != null) {
            command.addAll(Arrays.asList("--state", state.getPath()));
        }
        List<String> lines = Files.readAllLines(new File(given, "game.txt").toPath());
        lines.removeIf(String::isEmpty);
        if (lines.isEmpty()) {
            throw new IOException("game.txt names no program");
        }
        // The last line is the program with its arguments.
        String program = lines.remove(lines.size() - 1);
        // A game may ask for a size of its own.
        if (!lines.contains("--memory")) {
            command.addAll(Arrays.asList("--memory", String.valueOf(Memory.chosen(context))));
        }
        command.addAll(lines);
        command.addAll(Arrays.asList("--drive", disk.getPath(), "--writable"));
        File font = new File(folder(context), "cgrom.dat");
        if (font.isFile()) {
            File ownFont = new File(context.getFilesDir(), "cgrom.dat");
            Files.copy(font.toPath(), ownFont.toPath(), StandardCopyOption.REPLACE_EXISTING);
            command.addAll(Arrays.asList("--cgrom", ownFont.getPath()));
        }
        command.add(program);
        return command;
    }
}
