package xnr.app;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.TreeMap;

/**
 * Keeps a program off the slowest cores. A machine at its real pace sleeps for
 * a part of each frame, so Android takes it for light work and moves it to
 * them, where it is late.
 */
final class Cores {
    private Cores() {
    }

    /**
     * What to put before a command, which is nothing where all cores are alike
     * or something is not known.
     */
    static List<String> faster(File cpus, File taskset) {
        TreeMap<Long, Long> masks = new TreeMap<>();
        File[] found = cpus.listFiles((folder, name) -> name.matches("cpu[0-9]{1,2}"));
        if (found == null || !taskset.exists()) {
            return new ArrayList<>();
        }
        for (File cpu : found) {
            int number = Integer.parseInt(cpu.getName().substring(3));
            try {
                byte[] most = Files.readAllBytes(new File(cpu, "cpufreq/cpuinfo_max_freq").toPath());
                if (number < 63) {
                    masks.merge(Long.parseLong(new String(most, StandardCharsets.US_ASCII).trim()), 1L << number, (a, b) -> a | b);
                }
            } catch (IOException | NumberFormatException unknown) {
                // A core that is off may not tell its speed.
            }
        }
        if (masks.size() < 2) {
            return new ArrayList<>();
        }
        masks.pollFirstEntry();
        long mask = 0;
        for (long each : masks.values()) {
            mask |= each;
        }
        return new ArrayList<>(Arrays.asList(taskset.getPath(), Long.toHexString(mask)));
    }
}
