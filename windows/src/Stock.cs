using System;

namespace XnrWindow
{
    /// <summary>
    /// The sound between the game and the speaker. The two have clocks of their
    /// own, so what is taken goes a little faster when much waits and slower when
    /// little does: 0.5 % at most, which nobody hears.
    /// </summary>
    sealed class Stock
    {
        /// <summary>Bytes of one sample, left and right.</summary>
        public const int Sample = 4;
        readonly short[] ring;
        /// <summary>Samples that are to wait here.</summary>
        readonly int wanted;
        /// <summary>Samples of the game for one of the speaker.</summary>
        readonly double pace;
        int first;
        int stored;
        /// <summary>How far the speaker is between the first sample and the next.</summary>
        double between;
        /// <summary>What waits, without the steps of the pieces.</summary>
        double usual;
        bool flows;
        bool rests;

        public Stock(int rate, int speaker, int milliseconds)
        {
            wanted = rate * milliseconds / 1000;
            ring = new short[wanted * 4 * 2];
            pace = (double)rate / speaker;
        }

        /// <summary>Samples that were thrown away because too much waited.</summary>
        public long Dropped { get; private set; }

        /// <summary>How often the speaker found nothing in the middle of the sound.</summary>
        public int Late { get; private set; }

        public void Put(byte[] sound, int length)
        {
            lock (ring)
            {
                if (rests)
                {
                    return;
                }
                int room = ring.Length / 2;
                for (int at = 0; at + Sample <= length; at += Sample)
                {
                    if (stored == room)
                    {
                        // What is this late would stay late: keep what is wanted.
                        int gone = room - wanted;
                        first = (first + gone) % room;
                        stored -= gone;
                        Dropped += gone;
                    }
                    int end = (first + stored) % room * 2;
                    ring[end] = BitConverter.ToInt16(sound, at);
                    ring[end + 1] = BitConverter.ToInt16(sound, at + 2);
                    stored++;
                }
            }
        }

        /// <summary>
        /// Fills all of the buffer, with silence where there is no sound. False when
        /// the sound broke off in it.
        /// </summary>
        public bool Take(short[] buffer)
        {
            lock (ring)
            {
                Array.Clear(buffer, 0, buffer.Length);
                if (!flows)
                {
                    if (stored < wanted)
                    {
                        return true;
                    }
                    flows = true;
                    usual = stored;
                }
                usual += (stored - usual) / 64;
                double over = Math.Max(-1, Math.Min(1, (usual - wanted) / wanted * 2));
                double step = pace * (1 + over * 0.005);
                int room = ring.Length / 2;
                for (int at = 0; at < buffer.Length; at += 2)
                {
                    if (stored < 2)
                    {
                        flows = false;
                        Late++;
                        return false;
                    }
                    int next = (first + 1) % room;
                    for (int side = 0; side < 2; side++)
                    {
                        buffer[at + side] = (short)Math.Round(ring[first * 2 + side] * (1 - between) + ring[next * 2 + side] * between);
                    }
                    between += step;
                    int whole = Math.Min((int)between, stored);
                    between -= (int)between;
                    first = (first + whole) % room;
                    stored -= whole;
                }
                return true;
            }
        }

        /// <summary>
        /// The game stands still on purpose, so silence is no fault, and what is
        /// still under way is not played.
        /// </summary>
        public void Rest(bool rests)
        {
            lock (ring)
            {
                this.rests = rests;
                flows = false;
                stored = 0;
                between = 0;
            }
        }
    }
}
