using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

namespace XnrWindow
{
    /// <summary>An instrument of MIDI that Windows knows: its own synthesizer, or one at a cable.</summary>
    sealed class Synth
    {
        /// <summary>What the menu and the file say when the user wants none.</summary>
        public const string None = "none";

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct Caps
        {
            public short Maker, Product;
            public int Version;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
            public string Name;
            public short Technology, Voices, Notes, Channels;
            public int Support;
        }

        [StructLayout(LayoutKind.Sequential)]
        struct Header
        {
            public IntPtr Data;
            public int Length, Recorded;
            public IntPtr User;
            public int Flags;
            public IntPtr Next, Reserved;
            public int Offset;
            [MarshalAs(UnmanagedType.ByValArray, SizeConst = 8)]
            public IntPtr[] More;
        }

        const int Done = 1;
        /// <summary>What Caps says of an instrument at a cable.</summary>
        const short Port = 1;

        [DllImport("winmm.dll")]
        static extern int midiOutGetNumDevs();

        [DllImport("winmm.dll", CharSet = CharSet.Unicode)]
        static extern int midiOutGetDevCapsW(IntPtr device, out Caps caps, int size);

        [DllImport("winmm.dll")]
        static extern int midiOutOpen(out IntPtr midi, int device, IntPtr told, IntPtr user, int flags);

        [DllImport("winmm.dll")]
        static extern int midiOutShortMsg(IntPtr midi, int message);

        [DllImport("winmm.dll")]
        static extern int midiOutLongMsg(IntPtr midi, IntPtr header, int size);

        [DllImport("winmm.dll")]
        static extern int midiOutPrepareHeader(IntPtr midi, IntPtr header, int size);

        [DllImport("winmm.dll")]
        static extern int midiOutUnprepareHeader(IntPtr midi, IntPtr header, int size);

        [DllImport("winmm.dll")]
        static extern int midiOutReset(IntPtr midi);

        [DllImport("winmm.dll")]
        static extern int midiOutClose(IntPtr midi);

        [DllImport("winmm.dll")]
        static extern int timeBeginPeriod(int milliseconds);

        [DllImport("winmm.dll")]
        static extern int timeEndPeriod(int milliseconds);

        /// <summary>The names of the instruments, in the order of Windows.</summary>
        public static List<string> All()
        {
            var all = new List<string>();
            for (int at = 0, count = midiOutGetNumDevs(); at < count; at++)
            {
                Caps caps;
                bool there = midiOutGetDevCapsW((IntPtr)at, out caps, Marshal.SizeOf(typeof(Caps))) == 0;
                all.Add(there ? caps.Name : "");
            }
            return all;
        }

        /// <summary>The name kept in a file, or the first instrument when nobody has chosen.</summary>
        public static string Kept(string file, List<string> all)
        {
            try
            {
                string name = File.ReadAllText(file).Trim();
                if (name.Length > 0)
                {
                    return name;
                }
            }
            catch (IOException)
            {
                // Nobody has chosen yet.
            }
            catch (UnauthorizedAccessException)
            {
            }
            return all.Count > 0 ? all[0] : None;
        }

        readonly object door = new object();
        readonly AutoResetEvent more = new AutoResetEvent(false);
        readonly Stopwatch clock = Stopwatch.StartNew();
        readonly Score score;
        readonly Levels levels = new Levels();
        readonly Queue<byte[]> first = new Queue<byte[]>();
        readonly Thread thread;
        IntPtr midi;
        volatile bool closed;
        long sent, refused, late;

        /// <summary>Null when the instrument is not there or another program has it.</summary>
        public static Synth Open(string name, int volume)
        {
            int device = name == None ? -1 : All().IndexOf(name);
            IntPtr midi;
            if (device < 0 || midiOutOpen(out midi, device, IntPtr.Zero, IntPtr.Zero, 0) != 0)
            {
                return null;
            }
            Caps caps;
            bool cable = midiOutGetDevCapsW((IntPtr)device, out caps, Marshal.SizeOf(typeof(Caps))) == 0 && caps.Technology == Port;
            return new Synth(midi, volume, cable ? Score.Cable : Score.Soon);
        }

        Synth(IntPtr midi, int volume, long wait)
        {
            score = new Score(wait);
            this.midi = midi;
            Volume = volume;
            thread = new Thread(Play) { IsBackground = true, Name = "midi", Priority = ThreadPriority.Highest };
            thread.Start();
        }

        long Now
        {
            get { return clock.ElapsedTicks * 1000000 / Stopwatch.Frequency; }
        }

        public void Put(byte[] body, int length)
        {
            lock (door)
            {
                score.Put(body, length, Now);
            }
            more.Set();
        }

        /// <summary>0 to 100.</summary>
        public int Volume
        {
            set { AtOnce(() => levels.Choose(value)); }
        }

        /// <summary>The game stands still: nothing sounds.</summary>
        public void Rest(bool rests)
        {
            AtOnce(() => levels.Rest(rests));
        }

        void AtOnce(Func<IEnumerable<byte[]>> messages)
        {
            lock (door)
            {
                foreach (byte[] message in messages())
                {
                    first.Enqueue(message);
                }
            }
            more.Set();
        }

        void Play()
        {
            // Without this a wait takes 15 ms.
            timeBeginPeriod(1);
            var out1 = new List<byte[]>();
            while (!closed)
            {
                long wait = 0;
                out1.Clear();
                lock (door)
                {
                    out1.AddRange(first);
                    first.Clear();
                    byte[] message = out1.Count > 0 ? null : score.Take(Now, out wait);
                    if (message != null)
                    {
                        out1.AddRange(levels.Pass(message));
                    }
                    else if (out1.Count == 0)
                    {
                        // Asked again below.
                        wait = wait < 0 ? -1 : Math.Max(1, wait / 1000);
                    }
                }
                foreach (byte[] message in out1)
                {
                    Send(message);
                }
                if (wait != 0)
                {
                    more.WaitOne((int)wait);
                }
            }
            foreach (byte[] message in Levels.Silence())
            {
                Send(message);
            }
            midiOutReset(midi);
            midiOutClose(midi);
            timeEndPeriod(1);
        }

        void Send(byte[] message)
        {
            sent++;
            long began = Now;
            int fault;
            if (message[0] == 0xF0 || message.Length > 3)
            {
                fault = SendLong(message);
            }
            else
            {
                int packed = 0;
                for (int at = 0; at < message.Length; at++)
                {
                    packed |= message[at] << at * 8;
                }
                fault = midiOutShortMsg(midi, packed);
            }
            refused += fault == 0 ? 0 : 1;
            late = Math.Max(late, Now - began);
        }

        /// <summary>Waits until it is gone, as the next one has to come after it.</summary>
        int SendLong(byte[] message)
        {
            int size = Marshal.SizeOf(typeof(Header)), flags = Marshal.OffsetOf(typeof(Header), "Flags").ToInt32();
            IntPtr data = Marshal.AllocHGlobal(message.Length), header = Marshal.AllocHGlobal(size);
            Marshal.Copy(message, 0, data, message.Length);
            Marshal.StructureToPtr(new Header { Data = data, Length = message.Length, Recorded = message.Length, More = new IntPtr[8] }, header, false);
            int fault = midiOutPrepareHeader(midi, header, size);
            if (fault == 0)
            {
                fault = midiOutLongMsg(midi, header, size);
                // A cable takes 3125 bytes in a second.
                long until = Now + 1000000 + message.Length * 1000L;
                while (fault == 0 && (Marshal.ReadInt32(header, flags) & Done) == 0 && Now < until && !closed)
                {
                    Thread.Sleep(1);
                }
                if (fault == 0 && (Marshal.ReadInt32(header, flags) & Done) == 0)
                {
                    midiOutReset(midi);
                }
                if (midiOutUnprepareHeader(midi, header, size) != 0)
                {
                    // Windows still holds it, so its memory has to stay.
                    return -1;
                }
            }
            Marshal.FreeHGlobal(header);
            Marshal.FreeHGlobal(data);
            return fault;
        }

        /// <summary>Ends all notes, and tells how it went.</summary>
        public string Close()
        {
            closed = true;
            more.Set();
            thread.Join();
            return string.Format("midi: {0} messages, {1} refused, the longest took {2:0.0} ms", sent, refused, late / 1000.0);
        }
    }
}
