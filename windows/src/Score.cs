using System;
using System.Collections.Generic;

namespace XnrWindow
{
    /// <summary>
    /// When each message of MIDI goes to the instrument. The game tells them a
    /// picture at a time, with the time of its own machine, so all of them wait a
    /// little and go out as far apart as they were. Times are microseconds.
    /// </summary>
    sealed class Score
    {
        /// <summary>For an instrument that sounds at once: as long as the sound waits for the speaker.</summary>
        public const long Cable = 100000;
        /// <summary>For a program, which is later than that by itself: more than there is between two pictures.</summary>
        public const long Soon = 25000;
        const long Far = 170000;
        readonly long wait;

        struct Note
        {
            public long Due;
            public byte[] Message;
        }

        readonly Queue<Note> notes = new Queue<Note>();
        bool begun;
        uint last;
        /// <summary>The time of the machine that does not go round, and what makes it the time here.</summary>
        long at, offset, latest;

        public Score(long wait)
        {
            this.wait = wait;
        }

        /// <summary>Records of `XNRM`: crates/xnr-cli/src/play.rs.</summary>
        public void Put(byte[] body, int length, long now)
        {
            int from = 0;
            while (from + 6 <= length)
            {
                uint time = BitConverter.ToUInt32(body, from);
                int size = BitConverter.ToUInt16(body, from + 4);
                from += 6;
                if (size == 0 || from + size > length)
                {
                    return;
                }
                var message = new byte[size];
                Buffer.BlockCopy(body, from, message, 0, size);
                from += size;
                at += unchecked((int)(time - last));
                last = time;
                long due = at + offset;
                if (!begun || due < now || due > now + wait + Far)
                {
                    // It was late, or it goes on from another moment.
                    begun = true;
                    due = now + wait;
                    offset = due - at;
                }
                latest = Math.Max(latest, due);
                notes.Enqueue(new Note { Due = latest, Message = message });
            }
        }

        /// <summary>The next message when it is time, or else null and how long to wait: -1 for ever.</summary>
        public byte[] Take(long now, out long wait)
        {
            wait = notes.Count == 0 ? -1 : Math.Max(0, notes.Peek().Due - now);
            return wait == 0 ? notes.Dequeue().Message : null;
        }
    }

    /// <summary>
    /// The volume that the user has chosen, for an instrument that has no knob
    /// here: it goes into the volume (controller 7) of each channel.
    /// </summary>
    sealed class Levels
    {
        readonly int[] volumes = new int[16];
        int percent = 100;
        bool rests;

        public Levels()
        {
            Reset();
        }

        void Reset()
        {
            for (int channel = 0; channel < volumes.Length; channel++)
            {
                volumes[channel] = 100;
            }
        }

        byte[] Volume(int channel)
        {
            return new[] { (byte)(0xB0 | channel), (byte)7, (byte)(volumes[channel] * percent / 100) };
        }

        IEnumerable<byte[]> All()
        {
            var all = new List<byte[]>();
            for (int channel = 0; channel < volumes.Length; channel++)
            {
                all.Add(Volume(channel));
            }
            return all;
        }

        /// <summary>What to send when the user chooses.</summary>
        public IEnumerable<byte[]> Choose(int chosen)
        {
            if (chosen == percent)
            {
                return new byte[0][];
            }
            percent = chosen;
            return All();
        }

        /// <summary>In a rest no note begins, and those that sound are ended.</summary>
        public IEnumerable<byte[]> Rest(bool rests)
        {
            this.rests = rests;
            return rests ? Silence() : new byte[0][];
        }

        public static IEnumerable<byte[]> Silence()
        {
            for (int channel = 0; channel < 16; channel++)
            {
                yield return new byte[] { (byte)(0xB0 | channel), 120, 0 };
                yield return new byte[] { (byte)(0xB0 | channel), 123, 0 };
            }
        }

        /// <summary>What to send for a message of the game.</summary>
        public IEnumerable<byte[]> Pass(byte[] message)
        {
            int kind = message[0] & 0xF0;
            if (kind == 0x90 && message.Length == 3 && message[2] != 0 && rests)
            {
                return new byte[0][];
            }
            if (kind == 0xB0 && message.Length == 3 && message[1] == 7)
            {
                volumes[message[0] & 15] = message[2];
                return new[] { Volume(message[0] & 15) };
            }
            var sent = new List<byte[]> { message };
            if (Resets(message))
            {
                Reset();
                if (percent != 100)
                {
                    sent.AddRange(All());
                }
            }
            return sent;
        }

        /// <summary>The resets of GM, GS, XG and the MT-32, which bring the volumes back.</summary>
        static bool Resets(byte[] message)
        {
            string text = message[0] == 0xF0 || message[0] == 0xFF ? BitConverter.ToString(message) : "";
            return text == "FF" || text.StartsWith("F0-7E-", StringComparison.Ordinal) && text.Length >= 14 && text.Substring(8, 5) == "-09-0"
                || text.StartsWith("F0-41-", StringComparison.Ordinal) && (text.Contains("-42-12-40-00-7F-") || text.Contains("-16-12-7F-"))
                || text.StartsWith("F0-43-", StringComparison.Ordinal) && text.Contains("-4C-00-00-7E-");
        }
    }
}
