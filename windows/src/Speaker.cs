using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace XnrWindow
{
    /// <summary>Plays the sound of one run on the speaker that Windows has chosen.</summary>
    sealed class Speaker
    {
        /// <summary>What `xnr play` makes: crates/xnr-sound/src/lib.rs.</summary>
        public const int Rate = 62500;
        const int Pieces = 6;
        const int Milliseconds = 10;

        [StructLayout(LayoutKind.Sequential, Pack = 1)]
        struct Format
        {
            public short Tag, Channels;
            public int Rate, BytesPerSecond;
            public short Block, Bits, Extra;
        }

        [StructLayout(LayoutKind.Sequential)]
        struct Header
        {
            public IntPtr Data;
            public int Length, Recorded;
            public IntPtr User;
            public int Flags, Loops;
            public IntPtr Next, Reserved;
        }

        const int Done = 1;

        [DllImport("winmm.dll")]
        static extern int waveOutOpen(out IntPtr wave, int device, ref Format format, SafeHandle told, IntPtr user, int flags);

        [DllImport("winmm.dll")]
        static extern int waveOutPrepareHeader(IntPtr wave, IntPtr header, int size);

        [DllImport("winmm.dll")]
        static extern int waveOutUnprepareHeader(IntPtr wave, IntPtr header, int size);

        [DllImport("winmm.dll")]
        static extern int waveOutWrite(IntPtr wave, IntPtr header, int size);

        [DllImport("winmm.dll")]
        static extern int waveOutReset(IntPtr wave);

        [DllImport("winmm.dll")]
        static extern int waveOutClose(IntPtr wave);

        readonly AutoResetEvent told = new AutoResetEvent(false);
        readonly Stopwatch since = Stopwatch.StartNew();
        readonly List<double> late = new List<double>();
        readonly Stream record;
        readonly Thread thread;
        Stock stock;
        volatile bool closed;
        int rate;

        /// <summary>0 to 100.</summary>
        public volatile int Volume;

        /// <summary>With `record`, what goes to the speaker is written there too, at full volume.</summary>
        public Speaker(int volume, string record)
        {
            Volume = volume;
            this.record = record == null ? null : new FileStream(record, FileMode.Create);
            IntPtr wave = Open(Rate);
            if (wave == IntPtr.Zero)
            {
                wave = Open(48000);
            }
            stock = new Stock(Rate, wave == IntPtr.Zero ? Rate : rate, 40);
            thread = new Thread(() => Play(wave)) { IsBackground = true, Name = "speaker", Priority = ThreadPriority.Highest };
            if (wave != IntPtr.Zero)
            {
                thread.Start();
            }
        }

        public bool Works
        {
            get { return thread.ThreadState != System.Threading.ThreadState.Unstarted; }
        }

        IntPtr Open(int wanted)
        {
            IntPtr wave;
            var format = new Format { Tag = 1, Channels = 2, Rate = wanted, BytesPerSecond = wanted * Stock.Sample, Block = Stock.Sample, Bits = 16 };
            const int mapper = -1, tellByEvent = 0x50000;
            rate = wanted;
            return waveOutOpen(out wave, mapper, ref format, told.SafeWaitHandle, IntPtr.Zero, tellByEvent) == 0 ? wave : IntPtr.Zero;
        }

        public void Put(byte[] sound, int length)
        {
            stock.Put(sound, length);
        }

        public void Rest(bool rests)
        {
            stock.Rest(rests);
        }

        void Play(IntPtr wave)
        {
            var piece = new short[rate * Milliseconds / 1000 * 2];
            int size = Marshal.SizeOf(typeof(Header)), flags = Marshal.OffsetOf(typeof(Header), "Flags").ToInt32();
            var headers = new IntPtr[Pieces];
            var data = new IntPtr[Pieces];
            for (int at = 0; at < Pieces; at++)
            {
                headers[at] = Marshal.AllocHGlobal(size);
                data[at] = Marshal.AllocHGlobal(piece.Length * 2);
                Marshal.StructureToPtr(new Header { Data = data[at], Length = piece.Length * 2 }, headers[at], false);
                waveOutPrepareHeader(wave, headers[at], size);
                Marshal.WriteInt32(headers[at], flags, Marshal.ReadInt32(headers[at], flags) | Done);
            }
            using (Stream file = record)
            {
                if (file != null)
                {
                    file.Write(new byte[44], 0, 44);
                }
                bool works = true;
                for (int next = 0; !closed && works; next = (next + 1) % Pieces)
                {
                    while (!closed && (Marshal.ReadInt32(headers[next], flags) & Done) == 0)
                    {
                        // A speaker that was pulled out does not tell.
                        told.WaitOne(200);
                    }
                    if (closed)
                    {
                        break;
                    }
                    if (!stock.Take(piece))
                    {
                        lock (late)
                        {
                            late.Add(since.Elapsed.TotalSeconds);
                        }
                    }
                    if (file != null)
                    {
                        var bytes = new byte[piece.Length * 2];
                        Buffer.BlockCopy(piece, 0, bytes, 0, bytes.Length);
                        file.Write(bytes, 0, bytes.Length);
                    }
                    int volume = Volume;
                    for (int at = 0; at < piece.Length; at++)
                    {
                        piece[at] = (short)(piece[at] * volume / 100);
                    }
                    Marshal.Copy(piece, 0, data[next], piece.Length);
                    works = waveOutWrite(wave, headers[next], size) == 0;
                }
                if (file != null)
                {
                    Head(file);
                }
            }
            waveOutReset(wave);
            for (int at = 0; at < Pieces; at++)
            {
                waveOutUnprepareHeader(wave, headers[at], size);
                Marshal.FreeHGlobal(headers[at]);
                Marshal.FreeHGlobal(data[at]);
            }
            waveOutClose(wave);
        }

        /// <summary>The head of a WAV file, now that its length is known.</summary>
        void Head(Stream file)
        {
            int length = (int)file.Length - 44;
            file.Position = 0;
            var writer = new BinaryWriter(file, Encoding.ASCII);
            writer.Write("RIFF".ToCharArray());
            writer.Write(length + 36);
            writer.Write("WAVEfmt ".ToCharArray());
            writer.Write(16);
            writer.Write((short)1);
            writer.Write((short)2);
            writer.Write(rate);
            writer.Write(rate * Stock.Sample);
            writer.Write((short)Stock.Sample);
            writer.Write((short)16);
            writer.Write("data".ToCharArray());
            writer.Write(length);
            writer.Flush();
        }

        /// <summary>Stops, and tells how it went.</summary>
        public string Close()
        {
            if (!Works)
            {
                if (record != null)
                {
                    record.Dispose();
                }
                return "sound: no speaker";
            }
            closed = true;
            told.Set();
            thread.Join();
            lock (late)
            {
                string when = string.Join(" ", late.ConvertAll(at => at.ToString("0.0")));
                return string.Format("sound: {0} Hz, late {1} times{2}, {3} ms dropped", rate, late.Count,
                    late.Count > 0 ? " (at " + when + " s)" : "", stock.Dropped * 1000 / Rate);
            }
        }
    }
}
