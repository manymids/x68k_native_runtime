using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;

namespace XnrWindow
{
    /// <summary>
    /// The game pads of the PC. Each gives the names of what is held: a switch of
    /// the stick, or the number of a key. The keys are those the pad on the screen
    /// of the Android app has.
    /// </summary>
    sealed class Gamepads
    {
        /// <summary>As many as an X68000 has ports.</summary>
        public const int Most = 2;
        /// <summary>Asking for a pad that is not there takes long, so it is done seldom.</summary>
        const int LookAgain = 2000;

        [StructLayout(LayoutKind.Sequential)]
        struct XState
        {
            public uint Packet;
            public ushort Buttons;
            public byte Left, Right;
            public short X, Y, RightX, RightY;
        }

        [StructLayout(LayoutKind.Sequential)]
        struct OldState
        {
            public int Size, Flags, X, Y, Z, R, U, V, Buttons, Number, Hat, Reserved1, Reserved2;
        }

        [DllImport("xinput1_4.dll")]
        static extern int XInputGetState(int user, out XState state);

        [DllImport("winmm.dll")]
        static extern int joyGetPosEx(int number, ref OldState state);

        static readonly string[] Ways = { "up", "down", "left", "right" };
        /// <summary>From the lowest bit of XInput. Those without a name are not used.</summary>
        static readonly string[] XButtons = { "up", "down", "left", "right", "35", "01", null, null, "02", "03", null, null, "a", "b", "a", "b" };
        /// <summary>The usual order of a pad that is not one of XInput.</summary>
        static readonly string[] OldButtons = { "a", "b", "a", "b", "02", "03", "01", "35" };

        readonly bool[] here = new bool[4 + 16];
        int looked;
        bool first = true, modern = true;

        /// <summary>What is held on each pad that is there, the first ones first.</summary>
        public List<HashSet<string>> Read()
        {
            int now = Environment.TickCount;
            bool all = first || unchecked((uint)(now - looked)) >= LookAgain;
            if (all)
            {
                looked = now;
                first = false;
            }
            var found = new List<HashSet<string>>();
            for (int user = 0; user < 4 && modern; user++)
            {
                XState state;
                if (!all && !here[user])
                {
                    continue;
                }
                try
                {
                    here[user] = XInputGetState(user, out state) == 0;
                }
                catch (Exception fault)
                {
                    if (!(fault is DllNotFoundException || fault is EntryPointNotFoundException))
                    {
                        throw;
                    }
                    modern = false;
                    break;
                }
                if (here[user])
                {
                    found.Add(OfX(state.Buttons, state.X, state.Y, state.Left, state.Right));
                }
            }
            // A pad of XInput is among the old ones too.
            if (found.Count == 0)
            {
                for (int number = 0; number < 16 && found.Count < Most; number++)
                {
                    if (!all && !here[4 + number])
                    {
                        continue;
                    }
                    var state = new OldState { Size = Marshal.SizeOf(typeof(OldState)), Flags = 0xFF };
                    here[4 + number] = joyGetPosEx(number, ref state) == 0;
                    if (here[4 + number])
                    {
                        found.Add(OfOld(state.Buttons, state.X, state.Y, state.Hat));
                    }
                }
            }
            return found.Take(Most).ToList();
        }

        internal static HashSet<string> OfX(int buttons, int x, int y, int left, int right)
        {
            HashSet<string> held = Named(buttons, XButtons);
            // It goes up where the screen goes down.
            Lean(held, x / 32768.0, -y / 32768.0);
            if (left > 100)
            {
                held.Add("63");
            }
            if (right > 100)
            {
                held.Add("1d");
            }
            return held;
        }

        /// <summary>The axes go from 0 to 65535, and the hat has hundredths of a degree.</summary>
        internal static HashSet<string> OfOld(int buttons, int x, int y, int hat)
        {
            HashSet<string> held = Named(buttons, OldButtons);
            Lean(held, (x - 32768) / 32768.0, (y - 32768) / 32768.0);
            if (hat >= 0 && hat < 36000)
            {
                double way = hat * Math.PI / 18000;
                Lean(held, Math.Sin(way), -Math.Cos(way));
            }
            return held;
        }

        static HashSet<string> Named(int buttons, string[] names)
        {
            return new HashSet<string>(names.Where((name, bit) => name != null && (buttons >> bit & 1) != 0));
        }

        /// <summary>Eight directions of the same width, from the middle to the half on nothing.</summary>
        static void Lean(HashSet<string> held, double across, double down)
        {
            double far = Math.Sqrt(across * across + down * down);
            if (far < 0.5)
            {
                return;
            }
            double edge = far * Math.Sin(Math.PI / 8);
            bool[] on = { down < -edge, down > edge, across < -edge, across > edge };
            held.UnionWith(Ways.Where((way, at) => on[at]));
        }
    }
}
