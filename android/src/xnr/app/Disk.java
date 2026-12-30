package xnr.app;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.Comparator;
import java.util.List;
import java.util.stream.Collectors;
import java.util.stream.Stream;

/** The app's own copy of a game's disk. */
final class Disk {
    private Disk() {
    }

    /** The folder with the disk of a game, or the image of it. */
    static File given(File game) throws IOException {
        for (String name : new String[] {"disk", "disk.hdf", "disk.hds", "disk.xdf", "disk.2hd"}) {
            File disk = new File(game, name);
            if (name.equals("disk") ? disk.isDirectory() : disk.isFile()) {
                return disk;
            }
        }
        throw new IOException("the game has no disk, and no disk.hdf, disk.hds, disk.xdf or disk.2hd");
    }

    /**
     * The copy in `own`, made of `given` if there is none. One at a time: who
     * leaves a game while it is copied and begins it again waits for the first
     * copy, and does not take it apart.
     */
    static synchronized File own(File given, File own) throws IOException {
        File disk = new File(own, given.getName());
        if (!disk.exists()) {
            File unfinished = new File(own, "copying");
            delete(unfinished.toPath());
            Files.createDirectories(own.toPath());
            copy(given.toPath(), unfinished.toPath());
            Files.move(unfinished.toPath(), disk.toPath(), StandardCopyOption.ATOMIC_MOVE);
        }
        return disk;
    }

    private static void copy(Path from, Path to) throws IOException {
        List<Path> files;
        try (Stream<Path> found = Files.walk(from)) {
            files = found.collect(Collectors.toList());
        }
        for (Path file : files) {
            Path place = to.resolve(from.relativize(file).toString());
            if (Files.isDirectory(file)) {
                Files.createDirectories(place);
            } else {
                Files.copy(file, place);
            }
        }
    }

    private static void delete(Path folder) throws IOException {
        if (!Files.exists(folder)) {
            return;
        }
        List<Path> files;
        try (Stream<Path> found = Files.walk(folder)) {
            files = found.sorted(Comparator.reverseOrder()).collect(Collectors.toList());
        }
        for (Path file : files) {
            Files.delete(file);
        }
    }
}
