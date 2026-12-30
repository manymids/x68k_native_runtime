package xnr.app;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.List;

/** How a game is shown: the first line of its "title.txt", and how it is begun, the second. Both may be missing. */
final class Title {
    final String name;
    final String hint;

    Title(File game) {
        String found = "";
        String more = "";
        try {
            List<String> lines = Files.readAllLines(new File(game, "title.txt").toPath(), StandardCharsets.UTF_8);
            found = lines.isEmpty() ? "" : lines.get(0).trim();
            more = lines.size() < 2 ? "" : lines.get(1).trim();
        } catch (IOException none) {
            // The name of the folder has to do.
        }
        name = found.isEmpty() ? game.getName() : found;
        hint = more;
    }
}
