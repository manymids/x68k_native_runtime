using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Diagnostics;
using System.Reflection;
using System.Threading;

namespace XnrWindow
{
    /// <summary>What of the window can be tried without one: tools/windows/build.py --test.</summary>
    static class WindowTest
    {
        static int failed;

        static void Expect(object wanted, object found, string what)
        {
            if (!Equals(wanted, found))
            {
                failed++;
                Console.WriteLine("FAILED {0}:\n  wanted {1}\n  found  {2}", what, wanted, found);
            }
        }

        static int Main(string[] arguments)
        {
            if (arguments.Length > 0)
            {
                // The program of Deaf, which does not listen.
                Thread.Sleep(20000);
                return 0;
            }
            Arguments();
            Lines();
            Stick();
            Pads();
            Table();
            Sound();
            Midi();
            Pictures();
            Messages();
            Disks();
            DriveSettings();
            Kept();
            Deaf();
            Console.WriteLine(failed == 0 ? "the window: all as it should be" : failed + " failed");
            return failed == 0 ? 0 : 1;
        }

        static void Arguments()
        {
            Expect(@"""a b"" ""A:\\"" ""x\y"" ""q\""r"" ""s\\\""t"" """"", Child.CommandLine(new[] { "a b", @"A:\", @"x\y", "q\"r", "s\\\"t", "" }), "arguments");
            Options options = Program.Read(new[] { "--volume", "30", "--run", "--drive", "x", "--volume" });
            Expect("30 --drive x --volume", options.Volume + " " + string.Join(" ", options.Run), "options");
            Expect(null, Program.Read(new[] { "--volume", "101" }), "too loud");
            Expect(null, Program.Read(new[] { "--play" }), "no value");
            Expect(7, Program.Read(new[] { "--memory", "7" }).Memory, "the size of memory");
            foreach (string size in new[] { "0", "13", "-1", "2.5", "" })
            {
                Expect(null, Program.Read(new[] { "--memory", size }), "no size of memory, " + size);
            }
            Expect("--memory 4 --drive x", string.Join(" ", Memory.With(4, new List<string> { "--drive", "x" })), "the size that is chosen");
            Expect("--memory 2 --drive x", string.Join(" ", Memory.With(4, new List<string> { "--memory", "2", "--drive", "x" })), "the size that a game asks for");
            string file = Path.GetTempFileName();
            foreach (string pair in new[] { "6=6", "99=12", "=12" })
            {
                File.WriteAllText(file, pair.Split('=')[0]);
                Expect(pair.Split('=')[1], Memory.Kept(file).ToString(), "the size that is kept, " + pair);
            }
            File.Delete(file);
            Expect(12, Memory.Kept(file), "none is kept");

            Expect(25, Program.Read(new[] { "--clock", "25" }).Clock, "the clock in MHz");
            foreach (string bad in new[] { "9", "101", "0", "-1", "abc", "" })
            {
                Expect(null, Program.Read(new[] { "--clock", bad }), "bad clock " + bad);
            }
            Expect("--clock 50 --drive x", string.Join(" ", Clock.With(50, new[] { "--drive", "x" })), "chosen clock");
            Expect("--clock 16 --drive x", string.Join(" ", Clock.With(50, new[] { "--clock", "16", "--drive", "x" })), "game clock wins");
            string clockFile = Path.GetTempFileName();
            foreach (string pair in new[] { "33=33", "200=10", "=10" })
            {
                File.WriteAllText(clockFile, pair.Split('=')[0]);
                Expect(pair.Split('=')[1], Clock.Kept(clockFile).ToString(), "kept clock " + pair);
            }
            File.Delete(clockFile);
            Expect(10, Clock.Kept(clockFile), "default clock when missing");

            Expect("68ec030+fpu", Program.Read(new[] { "--cpu", "68EC030+FPU" }).Cpu, "the processor");
            Expect(null, Program.Read(new[] { "--cpu", "68020" }), "no processor");
            Expect("sylvia,olivia", Program.Read(new[] { "--ext", "olivia, sylvia" }).Ext, "the engines");
            Expect(null, Program.Read(new[] { "--ext", "venus" }), "no engine");
            Expect("--drive x", string.Join(" ", Processor.With("68000", "", new[] { "--drive", "x" })), "nothing is chosen");
            Expect("--cpu 68030 --ext olivia --drive x", string.Join(" ", Processor.With("68030", "olivia", new[] { "--drive", "x" })), "what is chosen");
            Expect("--cpu 68040 --ext sylvia --drive x", string.Join(" ", Processor.With("68030", "olivia", new[] { "--cpu", "68040", "--ext", "sylvia", "--drive", "x" })), "what a game asks for");
            Expect("sylvia,olivia", Processor.Switch("olivia", "sylvia", true), "one engine on");
            Expect("olivia,mercury", Processor.Switch("olivia", "mercury", true), "the Mercury Unit on");
            Expect("sylvia", Processor.Switch("sylvia,olivia", "olivia", false), "one engine off");
            string cpuFile = Path.GetTempFileName();
            File.WriteAllText(cpuFile, "68030");
            Expect("68030", Processor.Kept(cpuFile), "kept processor");
            File.WriteAllText(cpuFile, "sylvia");
            Expect("sylvia", Processor.KeptEngines(cpuFile), "kept engines");
            File.Delete(cpuFile);
            Expect("68000", Processor.Kept(cpuFile), "default processor when missing");
            Expect("", Processor.KeptEngines(cpuFile), "no engines when missing");
        }

        static string Keys(bool stick, params int[] scans)
        {
            var said = new List<string>();
            var keys = new Keys68(said.Add) { StickIsKeys = stick };
            foreach (int scan in scans)
            {
                // A negative one goes up.
                bool known = scan < 0 ? keys.Up(-scan) : keys.Down(scan);
                if (!known)
                {
                    said.Add("unknown");
                }
            }
            keys.Release();
            return string.Join("; ", said).Replace("press key ", "+").Replace("release key ", "-").Replace("re+", "-");
        }

        static void Lines()
        {
            Expect("+2a; +2a; -2a", Keys(false, 0x2C, 0x2C, -0x2C), "Z, held");
            Expect("+70; -70", Keys(false, 0x2A, 0x2A, 0x36, -0x2A, -0x36), "both SHIFT keys");
            Expect("+3c; -3c; +3e; -3e; +3b; -3b; +3d; -3d", Keys(false, 0x148, -0x148, 0x150, -0x150, 0x14B, -0x14B, 0x14D, -0x14D), "arrows");
            Expect("+35; -35; +1d; -1d; +01; -01; +63; -63; +6c; -6c; +02; -02; +0b; -0b", Keys(false, 0x39, -0x39, 0x1C, -0x1C, 1, -1, 0x3B, -0x3B, 0x44, -0x44, 2, -2, 0x0B, -0x0B), "SPACE RET ESC F1 F10 1 0");
            Expect("+1e; +34; -1e; -34", Keys(false, 0x1E, 0x73), "what is held is let go");
            Expect("unknown; unknown", Keys(false, 0x5B, -0x1E), "a key of Windows, and one that was not down");
        }

        /// <summary>Every key of a Japanese keyboard, by its scan code, and the number of the X68000.</summary>
        static void Table()
        {
            const string table = "01:01 02:02 03:03 04:04 05:05 06:06 07:07 08:08 09:09 0a:0a 0b:0b 0c:0c 0d:0d 7d:0e 0e:0f "
                + "0f:10 10:11 11:12 12:13 13:14 14:15 15:16 16:17 17:18 18:19 19:1a 1a:1b 1b:1c 1c:1d "
                + "1e:1e 1f:1f 20:20 21:21 22:22 23:23 24:24 25:25 26:26 27:27 28:28 2b:29 "
                + "2c:2a 2d:2b 2e:2c 2f:2d 30:2e 31:2f 32:30 33:31 34:32 35:33 73:34 39:35 "
                + "147:36 153:37 151:38 149:39 14f:3a 14b:3b 148:3c 14d:3d 150:3e "
                + "135:40 37:41 4a:42 47:43 48:44 49:45 4e:46 4b:47 4c:48 4d:49 4f:4b 50:4c 51:4d 11c:4e 52:4f 53:51 "
                + "152:5e 3a:5d 45:61 3b:63 3c:64 3d:65 3e:66 3f:67 40:68 41:69 42:6a 43:6b 44:6c 2a:70 36:70 1d:71 11d:71";
            var found = new List<string>();
            var wanted = new Dictionary<int, string>();
            foreach (string pair in table.Split(' '))
            {
                wanted.Add(Convert.ToInt32(pair.Split(':')[0], 16), pair);
            }
            for (int scan = 0; scan < 0x200; scan++)
            {
                string said = null;
                new Keys68(line => said = line).Down(scan);
                string pair;
                wanted.TryGetValue(scan, out pair);
                Expect(false, said != null && Keys68.WritesJapanese(scan), "a key for writing Japanese means nothing, " + scan.ToString("x"));
                Expect(pair, said == null ? null : scan.ToString("x2") + ":" + said.Replace("press key ", ""), "the key " + scan.ToString("x"));
            }
            var both = new List<string>();
            var keys = new Keys68(both.Add);
            keys.Down(0x2A);
            keys.Down(0x36);
            keys.Up(0x36);
            keys.NoShift();
            Expect("press key 70; release key 70", string.Join("; ", both), "of two SHIFT keys only one is told to go up");
        }

        /// <summary>A program that does not listen is stopped.</summary>
        static void Deaf()
        {
            var heard = new Heard();
            var child = new Child(Assembly.GetExecutingAssembly().Location, new[] { "deaf" }, heard);
            Stopwatch clock = Stopwatch.StartNew();
            child.Stop();
            Expect(true, clock.ElapsedMilliseconds < 3500, "one that does not listen is stopped");
            child.Stop();
        }

        static void Stick()
        {
            Expect("joystick 0 up; joystick 0 a up; joystick 0 a; joystick 0", Keys(true, 0x148, 0x148, 0x2C, -0x148, -0x2C), "the stick");
            Expect("joystick 0 b; +35; joystick 0; -35", Keys(true, 0x2D, 0x39), "the stick and a key");
        }

        static HashSet<string> Holds(string names)
        {
            return new HashSet<string>(names.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries));
        }

        static string Sorted(HashSet<string> held)
        {
            return string.Join(" ", held.OrderBy(name => name, StringComparer.Ordinal));
        }

        /// <summary>What a game pad says, after it held each of these. "!" before one is a moment when the window does not listen.</summary>
        static string Said(bool asKeys, params string[] moments)
        {
            var said = new List<string>();
            var keys = new Keys68(said.Add) { PadIsKeys = asKeys, StickIsKeys = true };
            foreach (string moment in moments)
            {
                if (moment[0] == '!')
                {
                    keys.Release();
                }
                keys.Pads(moment.TrimStart('!', ' ').Split('/').Select(Holds).ToList(), moment[0] != '!');
            }
            return string.Join("; ", said).Replace("press key ", "+").Replace("release key ", "-").Replace("re+", "-");
        }

        static void Pads()
        {
            Expect("01 02 03 35 a b down left right up", Sorted(Gamepads.OfX(0xFFFF, 0, 0, 0, 0)), "the buttons of XInput");
            Expect("a", Sorted(Gamepads.OfX(0x1000, 9000, 9000, 100, 100)), "a stick near its middle");
            Expect("1d 63 right up", Sorted(Gamepads.OfX(0, 24000, 24000, 101, 255)), "up is up, and the triggers");
            Expect("down", Sorted(Gamepads.OfX(0, 8000, -32768, 0, 0)), "nearly down");
            Expect("01 02 03 35 a b", Sorted(Gamepads.OfOld(0xFF, 32768, 32768, 0xFFFF)), "the buttons of an old pad");
            Expect("left up", Sorted(Gamepads.OfOld(0, 0, 0, -1)), "the stick of an old pad");
            Expect("up/right up/right/down right/down/down left/left/left up",
                string.Join("/", Enumerable.Range(0, 8).Select(way => Sorted(Gamepads.OfOld(0, 32767, 32767, way * 4500)))), "the hat");
            Expect("joystick 0 right up; joystick 0 a up; joystick 0", Said(false, " up right", " up a", " "), "a stick changes once");
            Expect("+35; -35", Said(false, " 35", " 35", " "), "a key of the pad");
            Expect("+3c; +2a; -3c; -2a", Said(true, " up", " up a", " "), "the pad as keys");
            Expect("joystick 1 b; joystick 0 a; joystick 1", Said(false, " /b", " a/b", " a"), "two pads");
            Expect("joystick 0 a; joystick 0; joystick 0 up", Said(false, " a", "!a", " a", " a up"), "what stays down over a menu is not pressed again");
            var both = new List<string>();
            var keys = new Keys68(both.Add) { StickIsKeys = true };
            keys.Down(0x2C);
            keys.Pads(new List<HashSet<string>> { Holds("a left") }, true);
            keys.Up(0x2C);
            keys.Release();
            Expect("joystick 0 a; joystick 0 a left; joystick 0 a left; joystick 0 left; joystick 0", string.Join("; ", both), "the pad and the keyboard");
        }

        static byte[] Tone(int samples, short left, short right)
        {
            var bytes = new byte[samples * 4];
            for (int at = 0; at < samples; at++)
            {
                BitConverter.GetBytes(left).CopyTo(bytes, at * 4);
                BitConverter.GetBytes(right).CopyTo(bytes, at * 4 + 2);
            }
            return bytes;
        }

        static void Sound()
        {
            var stock = new Stock(1000, 1000, 40);
            var piece = new short[20];
            stock.Put(Tone(39, 100, -200), 39 * 4);
            Expect(true, stock.Take(piece) && piece.All(one => one == 0), "silence until there is enough");
            stock.Put(Tone(21, 100, -200), 21 * 4);
            Expect(true, stock.Take(piece), "it flows");
            Expect("100 -200", piece[0] + " " + piece[1], "left and right");
            bool whole = true;
            for (int at = 0; at < 6; at++)
            {
                whole &= stock.Take(piece);
            }
            Expect("False 1", whole + " " + stock.Late, "it breaks off once");
            stock.Take(piece);
            Expect(1, stock.Late, "and waits without a word");
            stock.Put(Tone(100, 9, 9), 400);
            stock.Rest(true);
            stock.Put(Tone(100, 9, 9), 400);
            stock.Take(piece);
            Expect("0 1", piece[0] + " " + stock.Late, "nothing is played in a rest");
            stock.Rest(false);
            stock.Take(piece);
            Expect("0 1", piece[0] + " " + stock.Late, "nothing is left after a rest");
            stock.Put(Tone(400, 1, 1), 1600);
            // 160 have room, of which 40 stay: twice 120 go.
            Expect(240L, stock.Dropped, "too much is thrown away");
            // Clocks that differ by 0.3 % for a minute, with the steps of 18 ms.
            var long1 = new Stock(62500, 62500, 40);
            var ten = new short[625 * 2];
            double due = 0;
            for (int at = 0; at < 6000; at++)
            {
                for (due += 10 * 1.003; due >= 18; due -= 18)
                {
                    long1.Put(Tone(1125, 5, 5), 1125 * 4);
                }
                long1.Take(ten);
            }
            Expect("0 0", long1.Late + " " + long1.Dropped, "clocks that differ");
            var other = new Stock(62500, 48000, 40);
            for (int at = 0; at < 1000; at++)
            {
                other.Put(Tone(625, 5, 5), 625 * 4);
                other.Take(new short[480 * 2]);
            }
            Expect("0 0", other.Late + " " + other.Dropped, "a speaker of 48000 Hz");
        }

        static byte[] Record(uint time, params byte[] message)
        {
            return BitConverter.GetBytes(time).Concat(BitConverter.GetBytes((ushort)message.Length)).Concat(message).ToArray();
        }

        /// <summary>The messages and when each goes out, in milliseconds, up to a time.</summary>
        static string Played(Score score, long until)
        {
            var played = new List<string>();
            for (long now = 0; now <= until; now += 1000)
            {
                long wait;
                for (byte[] message = score.Take(now, out wait); message != null; message = score.Take(now, out wait))
                {
                    played.Add(now / 1000 + ":" + BitConverter.ToString(message));
                }
            }
            return string.Join(" ", played);
        }

        static string Texts(IEnumerable<byte[]> messages)
        {
            return string.Join(" ", messages.Select(one => BitConverter.ToString(one)));
        }

        static void Midi()
        {
            var score = new Score(30000);
            byte[] two = Record(uint.MaxValue - 999, 0x90, 60, 100).Concat(Record(4000, 0x80, 60, 0)).ToArray();
            score.Put(two, two.Length, 0);
            byte[] next = Record(14000, 0xF8);
            score.Put(next, next.Length, 17000);
            Expect("30:90-3C-64 35:80-3C-00 45:F8", Played(score, 60000), "as far apart as they were, over the end of the clock");
            next = Record(24000, 0xF8);
            score.Put(next, next.Length, 100000);
            Expect("130:F8", Played(score, 200000), "one that is late goes on from there");
            next = Record(900000000, 0xF8).Concat(Record(5, 0xFA)).ToArray();
            score.Put(next, next.Length, 200000);
            Expect("230:F8 230:FA", Played(score, 300000), "another moment of the game");
            score.Put(new byte[] { 0, 0, 0, 0, 9, 0, 1 }, 7, 0);
            score.Put(new byte[] { 0, 0, 0, 0, 0, 0 }, 6, 0);
            long wait;
            Expect(null, score.Take(long.MaxValue, out wait), "records that are none");
            Expect(-1L, wait, "nothing to wait for");

            var levels = new Levels();
            Expect("B2-07-50 90-01-02", Texts(levels.Pass(new byte[] { 0xB2, 7, 80 }).Concat(levels.Pass(new byte[] { 0x90, 1, 2 }))), "all as it was");
            Expect("B0-07-32 B1-07-32 B2-07-28", Texts(levels.Choose(50).Take(3)), "half the volume");
            Expect("", Texts(levels.Choose(50)), "the same again");
            Expect("B2-07-14", Texts(levels.Pass(new byte[] { 0xB2, 7, 40 })), "the game's own volume");
            foreach (string reset in new[] { "F0 7E 7F 09 01 F7", "F0 41 10 42 12 40 00 7F 00 41 F7", "F0 43 10 4C 00 00 7E 00 F7", "F0 41 10 16 12 7F 00 00 01 00 F7", "FF" })
            {
                levels.Pass(new byte[] { 0xB2, 7, 40 }).Count();
                Expect("17 B2-07-32", string.Join(" ", new[] { levels.Pass(reset.Split(' ').Select(one => Convert.ToByte(one, 16)).ToArray()).ToList() }.Select(all => all.Count + " " + BitConverter.ToString(all[3]))), "after a reset, " + reset);
            }
            Expect(1, levels.Pass(new byte[] { 0xF0, 0x7E, 0x7F, 6, 1, 0xF7 }).Count(), "no reset");
            Expect(32, levels.Rest(true).Count(), "all is silent in a rest");
            Expect(" 90-01-00 C0-05", string.Join(" ", new[] { new byte[] { 0x90, 1, 2 }, new byte[] { 0x90, 1, 0 }, new byte[] { 0xC0, 5 } }.Select(one => Texts(levels.Pass(one)))), "no note begins in a rest");
            levels.Rest(false);
            Expect("90-01-02", Texts(levels.Pass(new byte[] { 0x90, 1, 2 })), "after a rest");

            string file = Path.GetTempFileName();
            Expect("one", Synth.Kept(file, new List<string> { "one", "two" }), "the first instrument at first");
            File.WriteAllText(file, "two");
            Expect("two", Synth.Kept(file, new List<string> { "one", "two" }), "the instrument that is kept");
            File.Delete(file);
            Expect("none", Synth.Kept(file, new List<string>()), "no instrument at all");
            Expect(null, Synth.Open("no such instrument", 100), "an instrument that is gone");
            Expect("none", Program.Read(new[] { "--midi", "none" }).Midi, "the instrument that is asked for");
        }

        static void Pictures()
        {
            var scaler = new Scaler();
            int[] same = scaler.Make(new ushort[] { 0xFFFF, 0xF800, 0x07E0, 0x001F }, 2, 2, 2, 2);
            Expect("FFFFFF FF0000 00FF00 0000FF", string.Join(" ", same.Select(dot => dot.ToString("X6"))), "colours");
            Expect(true, scaler.Make(new ushort[] { 0x8410, 0x8410 }, 2, 1, 7, 5).All(dot => dot == 0x848284), "an even picture stays even");
            int[] high = scaler.Make(new ushort[] { 0, 0xFFFF }, 1, 2, 1, 8);
            Expect(true, high[0] == 0 && high[7] == 0xFFFFFF && high[3] > 0 && high[3] < high[4], "between two lines");
            int[] wide = scaler.Make(new ushort[] { 0, 0xFFFF }, 2, 1, 8, 1);
            Expect(true, wide[0] == 0 && wide[7] == 0xFFFFFF && wide[3] > 0 && wide[3] < wide[4], "between two dots");
        }

        sealed class Heard : IHost
        {
            public readonly List<string> All = new List<string>();

            public void Picture(int width, int height, byte[] dots)
            {
                All.Add(width + "x" + height + ":" + dots.Length);
            }

            public void Sound(byte[] samples, int length)
            {
                All.Add("sound " + length);
            }

            public void Said(string line)
            {
            }

            public void Midi(byte[] records, int length)
            {
                All.Add("midi " + length);
            }

            public void Kept(string said)
            {
                All.Add(said);
            }

            public void Ended(string why)
            {
            }
        }

        static byte[] Message(string kind, int first, int length, params byte[] body)
        {
            return Encoding.ASCII.GetBytes(kind).Concat(BitConverter.GetBytes(first)).Concat(new byte[4]).Concat(BitConverter.GetBytes(length)).Concat(body).ToArray();
        }

        static string Read(params byte[][] messages)
        {
            var heard = new Heard();
            string why = Child.Read(new MemoryStream(messages.SelectMany(one => one).ToArray()), heard);
            return string.Join(" ", heard.All) + "|" + (why ?? "null");
        }

        static void Messages()
        {
            byte[] picture = Message("XNRP", 2 | 1 << 16, 4, 1, 2, 3, 4), end = Message("XNRE", 0, 3, 0xE7, 0xB5, 0x82);
            Expect("2x1:4 sound 4|終", Read(picture, Message("XNRS", 62500, 4, 1, 2, 3, 4), end), "messages");
            Expect("途 2x1:4|終", Read(Message("XNRT", 0, 3, 0xE9, 0x80, 0x94), picture, end), "what is said of a state");
            Expect("midi 7|終", Read(Message("XNRM", 0, 7, 0, 0, 0, 0, 1, 0, 0xF8), end), "a message of MIDI");
            Expect("2x1:4|null", Read(picture), "an end without a word");
            Expect("|null", Read(picture.Take(18).ToArray()), "half a message");
            Expect("|null", Read(Message("XNRP", 2 | 2 << 16, 4, 1, 2, 3, 4), end), "a picture of another size");
            Expect("|null", Read(Message("XNRS", 0, 3, 1, 2, 3), end), "half a sample");
            Expect("|null", Read(Message("XNRX", 0, 0), end), "an unknown one");
            Expect("|null", Read(Message("XNRS", 0, -1), end), "a length below nothing");
            const int much = 1024 * 1024 * 2 + 4;
            Expect("|null", Read(Message("XNRS", 0, much, new byte[much]), end), "more than there can be");
        }

        static void Kept()
        {
            string root = Path.Combine(Path.GetTempPath(), "xnr-states-" + Guid.NewGuid().ToString("N"));
            Func<string, States> of = argument => new States(root, new Job { Arguments = new List<string> { argument } });
            var states = new States(root, new Job { Name = "g", Arguments = new List<string>() });
            Expect(Path.Combine(root, "g", "2.xst"), states.File(2), "the place of a game");
            Expect(false, states.Has(2) || Directory.Exists(root), "looking makes nothing");
            Expect("2: 空き", states.Name(2), "an empty place");
            try
            {
                File.WriteAllText(states.New(2), "");
                File.SetLastWriteTime(states.File(2), new DateTime(2026, 12, 27, 9, 5, 0));
                Expect(true, states.Has(2) && !states.Has(1), "a place that is used");
                Expect("2: 2026", states.Name(2).Substring(0, 7), "its date");
            }
            finally
            {
                Directory.Delete(root, true);
            }
            Expect(of("a").File(1), of("a").File(1), "the same program");
            Expect(false, of("a").File(1) == of("b").File(1), "another program");
            Expect("途中を保存しました", States.Words("saved"), "saved");
            Expect("途中を保存できません：no room: none", States.Words("not saved: host: no room: none"), "not saved");
            foreach (string kind in new[] { "writing", "files", "damaged", "version", "other", "changed", "lost" })
            {
                string words = States.Words("not loaded: " + kind + ": more");
                Expect(true, words.StartsWith("途中から再開できません：") && !words.EndsWith("more"), kind);
            }
        }

        static void Disks()
        {
            string root = Path.Combine(Path.GetTempPath(), "xnr-window-" + Guid.NewGuid().ToString("N"));
            try
            {
                string game = Path.Combine(root, "games", "g"), sub = Path.Combine(game, "disk", "SUB"), saves = Path.Combine(root, "saves");
                Directory.CreateDirectory(sub);
                File.WriteAllText(Path.Combine(sub, "A.TXT"), "given");
                File.WriteAllText(Path.Combine(game, "game.txt"), "--before\ncd x y\nrun me\n");
                File.WriteAllText(Path.Combine(game, "title.txt"), "名前\n始め方\n");
                Directory.CreateDirectory(Path.Combine(root, "games", "none"));
                List<Game> games = Game.All(Path.Combine(root, "games"));
                Expect("名前 始め方", string.Join(",", games.Select(one => one.Title + " " + one.Hint)), "games");
                using (new FileStream(Path.Combine(game, "title.txt"), FileMode.Open, FileAccess.Read, FileShare.None))
                {
                    Expect("g", Game.All(Path.Combine(root, "games"))[0].Title, "a title that cannot be read");
                }
                Expect(true, Directory.Exists(games[0].Job(Path.Combine(root, "new")).Arguments[3]), "a game that was never played");
                // What is left of a copy that was broken off is not used.
                Directory.CreateDirectory(Path.Combine(saves, "g", "unfinished", "OLD"));
                Job job = games[0].Job(saves);
                string disk = Path.Combine(saves, "g", "disk");
                Expect("--before|cd x y|--drive|" + disk + "|--writable|--font|compat|run me", string.Join("|", job.Arguments), "the arguments of a game");
                Expect(false, Directory.Exists(Path.Combine(disk, "OLD")), "a broken copy");
                File.WriteAllText(Path.Combine(disk, "SUB", "A.TXT"), "saved");
                games[0].Job(saves);
                Expect("saved given", File.ReadAllText(Path.Combine(disk, "SUB", "A.TXT")) + " " + File.ReadAllText(Path.Combine(sub, "A.TXT")), "what the game saved stays");
                // The disk as an image, which the user may have protected.
                Directory.Delete(Path.Combine(game, "disk"), true);
                string fault = "";
                try
                {
                    games[0].Job(saves);
                }
                catch (IOException none)
                {
                    fault = none.Message;
                }
                Expect(true, fault.Contains("disk.hds"), "a game with no disk");
                string image = Path.Combine(game, "disk.hds"), copy = Path.Combine(saves, "g", "disk.hds");
                File.WriteAllText(image, "given");
                File.SetAttributes(image, FileAttributes.ReadOnly);
                string first = Path.Combine(root, "first");
                Expect(true, File.Exists(games[0].Job(first).Arguments[3]), "the image of a game that was never played");
                File.WriteAllText(Path.Combine(saves, "g", "unfinished"), "a broken copy");
                Expect(copy, games[0].Job(saves).Arguments[3], "the image of a game");
                File.WriteAllText(copy, "saved");
                games[0].Job(saves);
                Expect("saved given", File.ReadAllText(copy) + " " + File.ReadAllText(image), "what is saved on an image stays");
                File.SetAttributes(image, FileAttributes.Normal);
                Expect(0, Game.All(Path.Combine(root, "nowhere")).Count, "no folder of games");
            }
            finally
            {
                Directory.Delete(root, true);
            }
        }

        static void DriveSettings()
        {
            string root = Path.Combine(Path.GetTempPath(), "xnr-drive-" + Path.GetRandomFileName());
            Directory.CreateDirectory(root);
            try
            {
                string dirA = Path.Combine(root, "a");
                string dirB = Path.Combine(root, "b");
                string hdd = Path.Combine(root, "disk.hds");
                Directory.CreateDirectory(dirA);
                Directory.CreateDirectory(dirB);
                File.WriteAllText(hdd, "dummy");
                string file = Path.Combine(root, "drive.txt");

                DriveConfig empty = DriveConfig.Load(file);
                Expect("COMMAND.X", empty.Program, "default drive config program");
                Expect("C", empty.HddLetter, "default hdd letter");

                var saved = new DriveConfig
                {
                    DriveA = dirA,
                    WritableA = true,
                    DriveB = dirB,
                    WritableB = false,
                    HddLetter = "D",
                    Hdd = hdd,
                    WritableHdd = true,
                    Program = "COMMAND.X /P",
                    PathEnv = @"A:\;D:\BIN;",
                    Before = new List<string> { "FLOAT2.X" },
                    Devices = new List<string> { "SUSIE.X" },
                };
                saved.Save(file);

                DriveConfig loaded = DriveConfig.Load(file);
                Expect(dirA, loaded.DriveA, "loaded drive A");
                Expect(true, loaded.WritableA, "loaded writable A");
                Expect(dirB, loaded.DriveB, "loaded drive B");
                Expect(false, loaded.WritableB, "loaded writable B");
                Expect("D", loaded.HddLetter, "loaded hdd letter");
                Expect(hdd, loaded.Hdd, "loaded hdd path");
                Expect(true, loaded.WritableHdd, "loaded writable hdd");
                Expect("COMMAND.X /P", loaded.Program, "loaded program");
                Expect(@"A:\;D:\BIN;", loaded.PathEnv, "loaded path");
                Expect("FLOAT2.X", string.Join(",", loaded.Before), "loaded before");
                Expect("SUSIE.X", string.Join(",", loaded.Devices), "loaded devices");

                Job job = loaded.BuildJob(root);
                Expect(true, job != null, "job built with A, B, D");
                Expect(
                    "--path|A:\\;D:\\BIN;|--before|FLOAT2.X|--device|SUSIE.X|--mount|B=" + dirB + ":ro|--mount|D=" + hdd + ":rw|--drive|" + dirA + "|--writable|--font|compat|COMMAND.X|/P",
                    string.Join("|", job.Arguments),
                    "job arguments with drive B and HDD on D"
                );

                loaded.DriveB = Path.Combine(root, "missing");
                Expect(null, loaded.BuildJob(root), "missing drive B is refused");
                loaded.DriveB = "";
                loaded.Hdd = Path.Combine(root, "missing.hds");
                Expect(null, loaded.BuildJob(root), "missing hdd is refused");

                // HDD-only boot: Drive A empty + HDD specified boots HDD as A: (matching Human68k HDD boot).
                var hddOnly = new DriveConfig
                {
                    DriveA = "",
                    HddLetter = "D",
                    Hdd = hdd,
                    WritableHdd = true,
                    Program = "COMMAND.X",
                    PathEnv = @"A:\;A:\BIN;",
                };
                Job hddJob = hddOnly.BuildJob(root);
                Expect(true, hddJob != null, "hdd-only job built");
                Expect(
                    "--path|A:\\;A:\\BIN;|--drive|" + hdd + "|--writable|--font|compat|COMMAND.X",
                    string.Join("|", hddJob.Arguments),
                    "hdd-only boots as drive A"
                );
            }
            finally
            {
                Directory.Delete(root, true);
            }
        }
    }
}
