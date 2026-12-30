package xnr.app;

import android.view.KeyEvent;
import android.view.MotionEvent;
import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.stream.Stream;

/** The parts of the app that need no Android, on a computer: the pad, and the pipes with a real xnr. */
public final class AppTest {
    private static final int WIDTH = 2160;
    private static final int HEIGHT = 1080;

    /** Bytes of MIDI that came through the pipes. */
    private static final AtomicInteger MIDI = new AtomicInteger();

    private AppTest() {
    }

    /** The words are the command of xnr for a program that does not end. */
    public static void main(String[] command) throws Exception {
        if (Arrays.asList(command).equals(Arrays.asList("--part-of-a-sample"))) {
            // As a program that the app has started.
            System.out.write(new byte[] {'X', 'N', 'R', 'M', 0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 1, 2, 3, 4, 1, 0, -8}, 0, 23);
            System.out.write(new byte[] {'X', 'N', 'R', 'S', 0, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 1, 2, 3, 4, 5, 6}, 0, 22);
            System.out.flush();
            Thread.sleep(60_000);
            return;
        }
        pad();
        gamepads();
        cores();
        words();
        stock();
        score();
        newest();
        titles();
        record();
        disk();
        partOfASample();
        if (command.length > 0) {
            pipes(Arrays.asList(command));
        }
        System.out.println("the app's own parts work");
    }

    private static void expect(Object wanted, Object found) {
        if (!wanted.equals(found)) {
            throw new AssertionError("not " + wanted + " but " + found);
        }
    }

    private static void pad() {
        List<String> said = new ArrayList<>();
        Pad pad = new Pad(said::add);
        pad.resize(WIDTH, HEIGHT);
        // The middle of the stick is at 234, 792 and button A at 2016, 684.
        touch(pad, MotionEvent.ACTION_DOWN, 0, 234, 650);
        touch(pad, MotionEvent.ACTION_MOVE, 0, 234, 640);
        touch(pad, MotionEvent.ACTION_POINTER_DOWN, 1, 350, 676, 2016, 684);
        touch(pad, MotionEvent.ACTION_POINTER_UP, 0, 350, 676, 2016, 684);
        touch(pad, MotionEvent.ACTION_UP, 0, 2016, 684);
        expect(Arrays.asList("joystick 0 up", "joystick 0 up right a", "joystick 0 a", "joystick 0 "), said);
        said.clear();
        // The left edge has the keys: the first is ESC.
        touch(pad, MotionEvent.ACTION_DOWN, 0, 80, 80);
        touch(pad, MotionEvent.ACTION_CANCEL, 0, 80, 80);
        expect(Arrays.asList("press ESC 01", "release ESC 01"), said);
        said.clear();
        // MODE is the seventh, at the right edge below RET. The stick is keys then.
        touch(pad, MotionEvent.ACTION_DOWN, 0, WIDTH - 100, 27 + 135 + 50);
        touch(pad, MotionEvent.ACTION_UP, 0, WIDTH - 100, 27 + 135 + 50);
        touch(pad, MotionEvent.ACTION_DOWN, 0, 234, 650);
        pad.release();
        expect(Arrays.asList("press up 3c", "release up 3c"), said);
        said.clear();
        // The middle of the screen and the middle of the stick are nothing.
        touch(pad, MotionEvent.ACTION_DOWN, 0, 1080, 540);
        touch(pad, MotionEvent.ACTION_MOVE, 0, 236, 795);
        touch(pad, MotionEvent.ACTION_UP, 0, 236, 795);
        expect(new ArrayList<String>(), said);
    }

    private static void gamepads() {
        List<String> said = new ArrayList<>();
        Pad pad = new Pad(said::add);
        pad.resize(WIDTH, HEIGHT);
        // Two buttons that are one switch, and a finger on the same one.
        expect(true, pad.button(7, KeyEvent.KEYCODE_BUTTON_A, true));
        pad.button(7, KeyEvent.KEYCODE_BUTTON_X, true);
        touch(pad, MotionEvent.ACTION_DOWN, 0, 2016, 684);
        pad.button(7, KeyEvent.KEYCODE_BUTTON_A, false);
        pad.button(7, KeyEvent.KEYCODE_BUTTON_X, false);
        touch(pad, MotionEvent.ACTION_UP, 0, 2016, 684);
        expect(Arrays.asList("joystick 0 a", "joystick 0 "), said);
        said.clear();
        expect(false, pad.button(7, 4, true));
        pad.axes(7, 0.3f, -0.3f, 0, 0, 0, 0);
        pad.axes(7, 0.7f, -0.7f, 0, 0, 0, 0);
        pad.axes(7, 0, 0, -1, 0, 1, 0);
        pad.release();
        expect(Arrays.asList("joystick 0 up right", "joystick 0 left", "press F1 63", "joystick 0 ", "release F1 63"), said);
        said.clear();
        // The second is on port 1, and on port 0 when the first is gone.
        pad.button(9, KeyEvent.KEYCODE_BUTTON_B, true);
        pad.button(9, KeyEvent.KEYCODE_BUTTON_START, true);
        pad.gone(7);
        pad.gone(9);
        expect(Arrays.asList("joystick 1 b", "press SPACE 35", "joystick 1 ", "joystick 0 b", "joystick 0 ", "release SPACE 35"), said);
        said.clear();
        // With the stick as keys a game pad is keys too.
        touch(pad, MotionEvent.ACTION_DOWN, 0, WIDTH - 100, 27 + 135 + 50);
        touch(pad, MotionEvent.ACTION_UP, 0, WIDTH - 100, 27 + 135 + 50);
        pad.button(7, KeyEvent.KEYCODE_DPAD_LEFT, true);
        pad.button(7, KeyEvent.KEYCODE_DPAD_LEFT, false);
        expect(Arrays.asList("press left 3b", "release left 3b"), said);
    }

    private static byte[] record(int micros, int... message) {
        ByteBuffer record = ByteBuffer.allocate(6 + message.length).order(ByteOrder.LITTLE_ENDIAN);
        record.putInt(micros).putShort((short) message.length);
        for (int one : message) {
            record.put((byte) one);
        }
        return record.array();
    }

    private static void score() {
        List<String> sent = new ArrayList<>();
        Score.Player player = (from, at, length, when) ->
                sent.add(when / 1000 + ":" + Integer.toHexString(from[at] & 0xFF) + "/" + length);
        Score score = new Score();
        // Over the end of the clock, which goes round.
        for (byte[] one : Arrays.asList(record(-1000, 0x90, 60, 100), record(4000, 0x90, 60, 0), record(9000, 0xC0, 1))) {
            score.put(one, one.length, 7000, player);
        }
        expect(Arrays.asList("100007:90/3", "105007:90/3", "110007:c0/2"), sent);
        sent.clear();
        byte[] late = record(19000, 0xF8);
        score.put(late, late.length, 500_000_000, player);
        byte[] other = record(900_000_000, 0xF8);
        score.put(other, other.length, 510_000_000, player);
        expect(Arrays.asList("600000:f8/1", "610000:f8/1"), sent);
        sent.clear();
        score.rest(true, 520_000_000, player);
        expect(16, sent.size());
        expect("610000:b0/6", sent.get(0));
        sent.clear();
        for (byte[] one : Arrays.asList(record(900_001_000, 0x91, 60, 100), record(900_002_000, 0x91, 60, 0))) {
            score.put(one, one.length, 520_000_000, player);
        }
        score.rest(false, 520_000_000, player);
        byte[] again = record(900_003_000, 0x91, 60, 100);
        score.put(again, again.length, 520_000_000, player);
        expect(Arrays.asList("612000:91/3", "613000:91/3"), sent);
        // Records that are none.
        score.put(new byte[] {0, 0, 0, 0, 9, 0, 1}, 7, 0, player);
        score.put(new byte[6], 6, 0, player);
        expect(2, sent.size());
    }

    private static void cores() throws IOException {
        Path folder = Files.createTempDirectory("xnr-cores");
        File cpus = folder.toFile();
        File taskset = new File(cpus, "taskset");
        for (int number = 0; number < 8; number++) {
            Path speed = folder.resolve("cpu" + number + "/cpufreq");
            Files.createDirectories(speed);
            Files.write(speed.resolve("cpuinfo_max_freq"), "1612800\n".getBytes(StandardCharsets.US_ASCII));
        }
        // These are no cores.
        Files.createDirectories(folder.resolve("cpufreq"));
        Files.createDirectories(folder.resolve("cpuidle"));
        expect(new ArrayList<String>(), Cores.faster(cpus, taskset));
        Files.createFile(taskset.toPath());
        expect(new ArrayList<String>(), Cores.faster(cpus, taskset));
        for (int number = 4; number < 8; number++) {
            String speed = number == 7 ? "2800000\n" : "1804800\n";
            Files.write(folder.resolve("cpu" + number + "/cpufreq/cpuinfo_max_freq"), speed.getBytes(StandardCharsets.US_ASCII));
        }
        expect(Arrays.asList(taskset.getPath(), "f0"), Cores.faster(cpus, taskset));
        // One that is off tells nothing.
        Files.delete(folder.resolve("cpu5/cpufreq/cpuinfo_max_freq"));
        expect(Arrays.asList(taskset.getPath(), "d0"), Cores.faster(cpus, taskset));
        expect(new ArrayList<String>(), Cores.faster(new File(cpus, "none"), taskset));
        try (Stream<Path> made = Files.walk(folder)) {
            made.sorted(Comparator.reverseOrder()).forEach(path -> path.toFile().delete());
        }
    }

    private static void newest() throws Exception {
        Newest newest = new Newest();
        newest.put(1, 1, ByteBuffer.wrap(new byte[] {1, 2}));
        newest.put(2, 1, ByteBuffer.wrap(new byte[] {3, 4, 5, 6}));
        expect(1, newest.skipped());
        expect(false, Newest.hasMore(ByteBuffer.wrap(new byte[] {1, 2, 1, 2})));
        expect(true, Newest.hasMore(ByteBuffer.wrap(new byte[] {1, 2, 1, 2, 1, 3})));
        expect(false, Newest.hasMore(ByteBuffer.allocate(0)));
        Newest.Picture held = newest.take();
        // What comes while one is drawn leaves that one alone.
        newest.put(1, 1, ByteBuffer.wrap(new byte[] {7, 8}));
        expect(2, held.width);
        expect(ByteBuffer.wrap(new byte[] {3, 4, 5, 6}), held.dots);
        held = newest.take();
        expect(1, held.width);
        expect(ByteBuffer.wrap(new byte[] {7, 8}), held.dots);
        // The pad alone waits for a picture, but not for ever, and is drawn once.
        long began = System.nanoTime();
        newest.again();
        newest.again();
        expect(true, newest.take() == Newest.SAME);
        expect(true, System.nanoTime() - began >= 50_000_000);
        // With a picture there is nothing left to draw alone, whichever came first.
        newest.again();
        newest.put(1, 1, ByteBuffer.wrap(new byte[] {9, 10}));
        expect(ByteBuffer.wrap(new byte[] {9, 10}), newest.take().dots);
        newest.put(1, 1, ByteBuffer.wrap(new byte[] {11, 12}));
        newest.again();
        expect(ByteBuffer.wrap(new byte[] {11, 12}), newest.take().dots);
        // The end comes to one who waits.
        Thread closer = new Thread(() -> {
            try {
                Thread.sleep(50);
            } catch (InterruptedException stopped) {
                return;
            }
            newest.close();
        });
        closer.start();
        expect(true, newest.take() == null);
        closer.join();
        expect(1, newest.skipped());
        // Nothing is drawn after the end.
        newest.put(1, 1, ByteBuffer.wrap(new byte[] {1, 2}));
        expect(true, newest.take() == null);
    }

    private static void titles() throws IOException {
        Path game = Files.createTempDirectory("xnr-title");
        Path file = game.resolve("title.txt");
        for (String[] each : new String[][] {
                {"遊び68K\nB で開始\n", "遊び68K", "B で開始"}, {"GAME2", "GAME2", ""}, {"  GAME2 \t\n A \n", "GAME2", "A"}, {"\nA\n", null, "A"}, {"", null, ""}, {null, null, ""}}) {
            Files.deleteIfExists(file);
            if (each[0] != null) {
                Files.write(file, each[0].getBytes(StandardCharsets.UTF_8));
            }
            Title title = new Title(game.toFile());
            expect(each[1] == null ? game.getFileName().toString() : each[1], title.name);
            expect(each[2], title.hint);
        }
        Files.delete(game);
    }

    private static void record() throws Exception {
        Path folder = Files.createTempDirectory("xnr-record");
        Record record = new Record(folder.toFile());
        for (int line = 0; line < 5_000; line++) {
            record.add("line " + line + " of what happened while it was played");
        }
        List<String> last = Files.readAllLines(folder.resolve("record.txt"));
        List<String> before = Files.readAllLines(folder.resolve("record-before.txt"));
        expect(true, last.get(last.size() - 1).matches("\\d{4}-\\d\\d-\\d\\d \\d\\d:\\d\\d:\\d\\d line 4999 of .*"));
        long size = Files.size(folder.resolve("record-before.txt"));
        expect(true, size > 100_000 && size < 101_000);
        expect(true, last.get(0).contains(" line " + (Integer.parseInt(before.get(before.size() - 1).split(" ")[3]) + 1) + " "));
        Files.delete(folder.resolve("record.txt"));
        Files.delete(folder.resolve("record-before.txt"));
        // Two screens write at a time, just when a new file is begun.
        byte[] full = new byte[100_001];
        Arrays.fill(full, (byte) '\n');
        for (int turn = 0; turn < 100; turn++) {
            Files.write(folder.resolve("record.txt"), full);
            CountDownLatch go = new CountDownLatch(1);
            List<Thread> writers = new ArrayList<>();
            for (int writer = 0; writer < 8; writer++) {
                Record own = new Record(folder.toFile());
                writers.add(new Thread(() -> {
                    try {
                        go.await();
                    } catch (InterruptedException stopped) {
                        return;
                    }
                    own.add("a line");
                }));
            }
            writers.forEach(Thread::start);
            go.countDown();
            for (Thread writer : writers) {
                writer.join();
            }
            expect(8, Files.readAllLines(folder.resolve("record.txt")).size());
            expect(100_001L, Files.size(folder.resolve("record-before.txt")));
        }
        Files.delete(folder.resolve("record.txt"));
        Files.delete(folder.resolve("record-before.txt"));
        Files.delete(folder);
        // It says nothing when it cannot be written.
        record.add("nowhere");
    }

    /** A game that is left while it is copied, and begun again at once. */
    private static void disk() throws Exception {
        Path folder = Files.createTempDirectory("xnr-disk");
        Path given = Files.createDirectories(folder.resolve("given/disk"));
        Files.createDirectories(given.resolve("inner"));
        for (int file = 0; file < 200; file++) {
            Files.write(given.resolve(file % 2 == 0 ? "f" + file : "inner/f" + file), new byte[1_000]);
        }
        File own = folder.resolve("own").toFile();
        // What a copy left that was cut off is not taken for one.
        Files.createDirectories(own.toPath().resolve("copying/old"));
        List<CompletableFuture<File>> copies = new ArrayList<>();
        for (int copy = 0; copy < 4; copy++) {
            CompletableFuture<File> made = new CompletableFuture<>();
            copies.add(made);
            new Thread(() -> {
                try {
                    made.complete(Disk.own(given.toFile(), own));
                } catch (IOException | RuntimeException failed) {
                    made.completeExceptionally(failed);
                }
            }).start();
        }
        for (CompletableFuture<File> made : copies) {
            Path disk = made.get(60, TimeUnit.SECONDS).toPath();
            try (Stream<Path> found = Files.walk(disk)) {
                expect(202L, found.count());
            }
        }
        // What the game has saved stays.
        Files.write(own.toPath().resolve("disk/f0"), new byte[] {1});
        expect(1L, Files.size(Disk.own(given.toFile(), own).toPath().resolve("f0")));
        // The disk as an image.
        Path game = Files.createDirectories(folder.resolve("game"));
        try {
            Disk.given(game.toFile());
            expect("no disk", "a disk");
        } catch (IOException none) {
            // As it should be.
        }
        Files.write(game.resolve("disk.hds"), new byte[3_000]);
        Files.write(own.toPath().resolve("copying"), new byte[5]);
        Path image = Disk.own(Disk.given(game.toFile()), own).toPath();
        expect(own.toPath().resolve("disk.hds"), image);
        expect(3_000L, Files.size(image));
        Files.write(image, new byte[2]);
        Disk.own(Disk.given(game.toFile()), own);
        expect(2L, Files.size(image));
        expect(3_000L, Files.size(game.resolve("disk.hds")));
        Files.createDirectories(game.resolve("disk"));
        expect("disk", Disk.given(game.toFile()).getName());
        List<Path> all;
        try (Stream<Path> found = Files.walk(folder)) {
            all = found.sorted(Comparator.reverseOrder()).collect(java.util.stream.Collectors.toList());
        }
        for (Path file : all) {
            Files.delete(file);
        }
    }

    private static void partOfASample() throws Exception {
        CompletableFuture<String> end = new CompletableFuture<>();
        List<String> command = Arrays.asList(new File(System.getProperty("java.home"), "bin/java").getPath(), "-cp",
                System.getProperty("java.class.path"), "xnr.app.AppTest", "--part-of-a-sample");
        new Runtime(command, new File("."), new Runtime.Host() {
            @Override
            public void picture(int width, int height, ByteBuffer dots) {
            }

            @Override
            public void sound(byte[] samples, int length) {
                end.complete("it was played");
            }

            @Override
            public void said(String line) {
            }

            @Override
            public void midi(byte[] records, int length) {
                MIDI.addAndGet(length);
            }

            @Override
            public void kept(String said) {
            }

            @Override
            public void ended(String why) {
                end.complete(why);
            }
        });
        expect("xnr: java.io.IOException: a part of a sample", end.get(30, TimeUnit.SECONDS));
        expect(7, MIDI.get());
    }

    private static void words() {
        expect("途中を保存しました", States.words("saved"));
        expect("途中から始めました", States.words("loaded"));
        expect("途中を保存できません。\nno room: none", States.words("not saved: host: no room: none"));
        for (String kind : new String[] {"writing", "files", "damaged", "version", "other", "changed", "lost"}) {
            String words = States.words("not loaded: " + kind + ": more");
            expect(true, words.startsWith("途中から始められません。\n") && !words.endsWith("more"));
        }
    }

    private static void stock() throws InterruptedException {
        // 1,000 samples in a second, of which 60 wait: 240 bytes.
        Stock stock = new Stock(1_000, 60, 100);
        byte[] out = new byte[40];
        expect(0, stock.take(out, 1));
        // What comes goes on at once and in order, also around the end of the ring.
        int next = 0;
        for (int at = 0; at < 2_000; at += 100) {
            stock.put(numbers(at, 100), 100);
            for (int length = stock.take(out, 1); length > 0; length = stock.take(out, 1)) {
                for (int place = 0; place < length; place++) {
                    expect((byte) next++, out[place]);
                }
            }
        }
        expect(2_000, next);
        expect(0L, stock.dropped());
        // A speaker that takes nothing loses the oldest, and what stays is in order.
        for (int at = 0; at < 1_000; at += 100) {
            stock.put(numbers(at, 100), 100);
        }
        stock.put(numbers(1_000, 1_000), 1_000);
        expect(40, stock.take(out, 1));
        expect((byte) (2_000 - 80), out[0]);
        expect(40, stock.take(out, 1));
        expect((byte) 1_999, out[39]);
        expect(0, stock.take(out, 1));
        expect(480L, stock.dropped());
        // The speed follows a clock that is a thousandth off, and what waits stays near.
        for (double clock : new double[] {0.999, 1.001}) {
            Stock other = new Stock(1_000, 60, 100);
            double speaker = other.begin();
            for (int turn = 0; turn < 20_000; turn++) {
                other.put(new byte[72], 72);
                for (int length = other.take(out, 1); length > 0; length = other.take(out, 0)) {
                    speaker += length / Stock.SAMPLE;
                    double speed = other.speed((int) speaker);
                    speaker -= length / Stock.SAMPLE * speed / 1_000 / clock;
                }
                expect(true, speaker > 30 && speaker < 90);
            }
        }
        // After a break more waits, up to the most, and none of it is thrown away.
        expect(60, stock.begin());
        stock.more();
        expect(80, stock.begin());
        stock.more();
        stock.more();
        expect(100, stock.begin());
        stock.put(numbers(0, 400), 400);
        expect(480L, stock.dropped());
        for (int at = 0; at < 400; at += 40) {
            expect(40, stock.take(out, 1));
            expect((byte) at, out[0]);
        }
        expect(false, Stock.loud(new byte[] {-1, 0, -128, -1, 127, 0}, 6));
        expect(true, Stock.loud(new byte[] {0, 0, 0, 1}, 4));
        expect(true, Stock.loud(new byte[] {0, -2}, 2));
        expect(false, Stock.loud(new byte[] {0, 0, 0, 99}, 2));
        stock.close();
        expect(-1, stock.take(out, 1));
    }

    private static byte[] numbers(int from, int count) {
        byte[] made = new byte[count];
        for (int at = 0; at < count; at++) {
            made[at] = (byte) (from + at);
        }
        return made;
    }

    private static void touch(Pad pad, int action, int index, float... places) {
        pad.touch(new MotionEvent(action, index, places), WIDTH);
    }

    private static void pipes(List<String> command) throws Exception {
        CountDownLatch pictures = new CountDownLatch(3);
        List<String> said = java.util.Collections.synchronizedList(new ArrayList<>());
        CountDownLatch sounds = new CountDownLatch(3);
        CompletableFuture<String> end = new CompletableFuture<>();
        LinkedBlockingQueue<String> kept = new LinkedBlockingQueue<>();
        Runtime runtime = new Runtime(command, new File("."), new Runtime.Host() {
            @Override
            public void picture(int width, int height, ByteBuffer dots) {
                if (dots.remaining() == width * height * 2) {
                    pictures.countDown();
                }
            }

            @Override
            public void sound(byte[] samples, int length) {
                if (length % Stock.SAMPLE == 0) {
                    sounds.countDown();
                }
            }

            @Override
            public void said(String line) {
                said.add(line);
            }

            @Override
            public void midi(byte[] records, int length) {
                MIDI.addAndGet(length);
            }

            @Override
            public void kept(String said) {
                kept.add(said);
            }

            @Override
            public void ended(String why) {
                end.complete(why);
            }
        });
        runtime.say("joystick 0 up a");
        if (!pictures.await(60, TimeUnit.SECONDS)) {
            throw new AssertionError("no pictures; " + end.getNow("still running"));
        }
        expect(true, sounds.await(60, TimeUnit.SECONDS));
        Path folder = Files.createTempDirectory("xnr app");
        States states = new States(folder.toFile());
        runtime.say("load " + states.kept);
        expect(true, kept.poll(60, TimeUnit.SECONDS).startsWith("not loaded: host: "));
        // As the app does it when the player leaves.
        runtime.say("pause");
        runtime.say("save " + states.kept);
        expect("saved", kept.poll(60, TimeUnit.SECONDS));
        runtime.say("load " + states.kept);
        expect("loaded", kept.poll(60, TimeUnit.SECONDS));
        runtime.say("resume");
        Files.delete(states.kept.toPath());
        Files.delete(folder);
        runtime.stop();
        expect("told to stop", end.get(60, TimeUnit.SECONDS));
        for (int turn = 0; turn < 100 && said.size() < 2; turn++) {
            Thread.sleep(50);
        }
        expect("xnr: told to stop", said.get(0));
    }
}
