using System;
using System.Collections.Generic;
using System.Linq;

namespace XnrWindow
{
    /// <summary>
    /// What is held on the keyboard of the PC, as lines of an input log. A key is
    /// taken by its place (its scan code), so a Japanese keyboard has the letters
    /// where the X68000 has them.
    /// </summary>
    sealed class Keys68
    {
        /// <summary>Added to the scan code of a key that came later: the arrows and their neighbours.</summary>
        public const int Extended = 0x100;
        const int LeftShift = 0x2A, RightShift = 0x36;

        /// <summary>The numbers of the X68000 by scan code. In between the two go alike.</summary>
        static readonly Dictionary<int, int> Numbers = new Dictionary<int, int>
        {
            { 0x3A, 0x5D }, // CAPS
            { LeftShift, 0x70 }, { RightShift, 0x70 }, { 0x1D, 0x71 }, { Extended + 0x1D, 0x71 }, // SHIFT, CTRL
            { 0x73, 0x34 }, { 0x7D, 0x0E }, // _ and the yen of a Japanese keyboard
            { 0x37, 0x41 }, { Extended + 0x35, 0x40 }, { 0x4A, 0x42 }, { 0x4E, 0x46 }, { Extended + 0x1C, 0x4E }, // * / - + ENTER
            { 0x47, 0x43 }, { 0x48, 0x44 }, { 0x49, 0x45 }, { 0x4B, 0x47 }, { 0x4C, 0x48 }, { 0x4D, 0x49 },
            { 0x4F, 0x4B }, { 0x50, 0x4C }, { 0x51, 0x4D }, { 0x52, 0x4F }, { 0x53, 0x51 },
            { Extended + 0x47, 0x36 }, { Extended + 0x53, 0x37 }, { Extended + 0x52, 0x5E }, // HOME DEL INS
            { Extended + 0x51, 0x38 }, { Extended + 0x49, 0x39 }, { Extended + 0x4F, 0x3A }, // ROLL UP, ROLL DOWN, UNDO
            { Extended + 0x4B, 0x3B }, { Extended + 0x48, 0x3C }, { Extended + 0x4D, 0x3D }, { Extended + 0x50, 0x3E },
            { 0x45, 0x61 }, // Pause is BREAK
        };

        /// <summary>The stick of port 0 for those who hold it on the keyboard.</summary>
        static readonly Dictionary<int, string> Stick = new Dictionary<int, string>
        {
            { Extended + 0x48, "up" }, { Extended + 0x50, "down" }, { Extended + 0x4B, "left" }, { Extended + 0x4D, "right" },
            { 0x2C, "a" }, { 0x2D, "b" },
        };

        /// <summary>The keys that do the same as the switches of the stick, for games without a stick.</summary>
        static readonly Dictionary<string, int> Instead = new Dictionary<string, int>
        {
            { "up", 0x3C }, { "down", 0x3E }, { "left", 0x3B }, { "right", 0x3D }, { "a", 0x2A }, { "b", 0x2B },
        };

        /// <summary>Added to what a game pad holds, to have a place like that of a key.</summary>
        const int OfPad = 0x1000;

        /// <summary>Keys that a PC does not have.</summary>
        public static readonly KeyValuePair<string, int>[] Others =
        {
            new KeyValuePair<string, int>("HELP", 0x54), new KeyValuePair<string, int>("COPY", 0x62),
            new KeyValuePair<string, int>("BREAK", 0x61), new KeyValuePair<string, int>("CLR", 0x3F),
            new KeyValuePair<string, int>("OPT.1", 0x72), new KeyValuePair<string, int>("OPT.2", 0x73),
            new KeyValuePair<string, int>("XF1", 0x55), new KeyValuePair<string, int>("XF2", 0x56),
            new KeyValuePair<string, int>("XF3", 0x57), new KeyValuePair<string, int>("XF4", 0x58),
            new KeyValuePair<string, int>("XF5", 0x59),
            new KeyValuePair<string, int>("テンキーの =", 0x4A), new KeyValuePair<string, int>("テンキーの ,", 0x50),
            new KeyValuePair<string, int>("かな", 0x5A), new KeyValuePair<string, int>("ローマ字", 0x5B),
            new KeyValuePair<string, int>("コード入力", 0x5C), new KeyValuePair<string, int>("ひらがな", 0x5F),
            new KeyValuePair<string, int>("全角", 0x60), new KeyValuePair<string, int>("記号入力", 0x52),
            new KeyValuePair<string, int>("登録", 0x53),
        };

        /// <summary>The keys of a Japanese keyboard for writing Japanese: 半角/全角, カタカナ, 変換, 無変換.</summary>
        static readonly int[] Writing = { 0x29, 0x70, 0x79, 0x7B };

        /// <summary>Whether a key is one for writing Japanese, which means nothing here.</summary>
        public static bool WritesJapanese(int scan)
        {
            return Array.IndexOf(Writing, scan) >= 0;
        }

        static Keys68()
        {
            for (int at = 0x01; at <= 0x0D; at++)
            {
                Numbers[at] = at; // ESC 1 to 0 - ^
            }
            for (int at = 0x0E; at <= 0x1C; at++)
            {
                Numbers[at] = at + 1; // BS TAB Q to [ RET
            }
            for (int at = 0x1E; at <= 0x28; at++)
            {
                Numbers[at] = at; // A to :
            }
            Numbers[0x2B] = 0x29; // ]
            for (int at = 0x2C; at <= 0x35; at++)
            {
                Numbers[at] = at - 2; // Z to /
            }
            Numbers[0x39] = 0x35; // SPACE
            for (int at = 0x3B; at <= 0x44; at++)
            {
                Numbers[at] = at - 0x3B + 0x63; // F1 to F10
            }
        }

        readonly Action<string> say;
        /// <summary>The keys that are down, and what each of them holds: a number, or a switch of the stick.</summary>
        readonly Dictionary<int, object> held = new Dictionary<int, object>();
        /// <summary>What was held on each game pad when it was last looked at.</summary>
        readonly HashSet<string>[] pads = Enumerable.Range(0, Gamepads.Most).Select(port => new HashSet<string>()).ToArray();
        readonly List<string> padNames = new List<string>();
        bool stickIsKeys, padIsKeys;

        public Keys68(Action<string> say)
        {
            this.say = say;
        }

        /// <summary>Whether the arrows, Z and X are the stick.</summary>
        public bool StickIsKeys
        {
            get { return stickIsKeys; }
            set
            {
                Release();
                stickIsKeys = value;
            }
        }

        /// <summary>
        /// A key goes down. It comes again and again while it is held, as from the
        /// keyboard of an X68000. False for a key that means nothing.
        /// </summary>
        public bool Down(int scan)
        {
            object what;
            bool again = held.TryGetValue(scan, out what);
            string name;
            int number;
            if (!again)
            {
                if (stickIsKeys && Stick.TryGetValue(scan, out name))
                {
                    what = new Switch(0, name);
                }
                else if (Numbers.TryGetValue(scan, out number))
                {
                    what = number;
                }
                else
                {
                    return false;
                }
                // Two keys of the PC may be one of the X68000.
                again = held.ContainsValue(what);
                held[scan] = what;
            }
            if (what is int)
            {
                // Those that are only held say so once.
                if (!again || (int)what < 0x5A)
                {
                    say(string.Format("press key {0:x2}", what));
                }
            }
            else if (!again)
            {
                SayStick(0);
            }
            return true;
        }

        /// <summary>A switch of a stick, and the port the stick is on.</summary>
        sealed class Switch : Tuple<int, string>
        {
            public Switch(int port, string name) : base(port, name)
            {
            }
        }

        /// <summary>Whether the stick of a game pad is the arrows, Z and X.</summary>
        public bool PadIsKeys
        {
            get { return padIsKeys; }
            set
            {
                Release();
                padIsKeys = value;
            }
        }

        /// <summary>
        /// What each game pad holds now. With `heard` false it is only kept in mind,
        /// so that a button that is still down later is not taken for a new one.
        /// </summary>
        public void Pads(List<HashSet<string>> now, bool heard)
        {
            for (int port = 0; port < pads.Length; port++)
            {
                HashSet<string> before = pads[port], after = port < now.Count ? now[port] : new HashSet<string>();
                pads[port] = after;
                if (!heard || before.SetEquals(after))
                {
                    continue;
                }
                // The guest hears of the stick once, however many of its switches change.
                bool stick = false;
                foreach (string name in before.Except(after).Concat(after.Except(before)).ToList())
                {
                    if (!padNames.Contains(name))
                    {
                        padNames.Add(name);
                    }
                    int place = OfPad * (port + 1) + padNames.IndexOf(name), number;
                    bool goesDown = after.Contains(name);
                    if (!goesDown)
                    {
                        object what;
                        stick |= held.TryGetValue(place, out what) && what is Switch && held.Remove(place);
                        Up(place);
                    }
                    else if (!Instead.TryGetValue(name, out number))
                    {
                        Hold(place, Convert.ToInt32(name, 16));
                    }
                    else if (padIsKeys)
                    {
                        Hold(place, number);
                    }
                    else
                    {
                        held[place] = new Switch(port, name);
                        stick = true;
                    }
                }
                if (stick)
                {
                    SayStick(port);
                }
            }
        }

        void Hold(int place, int number)
        {
            bool again = held.ContainsValue(number);
            held[place] = number;
            if (!again)
            {
                say(string.Format("press key {0:x2}", number));
            }
        }

        public bool Up(int scan)
        {
            object what;
            if (!held.TryGetValue(scan, out what))
            {
                return false;
            }
            held.Remove(scan);
            var one = what as Switch;
            if (one != null)
            {
                SayStick(one.Item1);
            }
            else if (!held.ContainsValue(what))
            {
                say(string.Format("release key {0:x2}", what));
            }
            return true;
        }

        /// <summary>
        /// No SHIFT key is down any more. Of two that were, Windows tells only of
        /// the last that goes up.
        /// </summary>
        public bool NoShift()
        {
            return Up(LeftShift) | Up(RightShift);
        }

        /// <summary>Lets go of all, for when the window no longer hears the keys.</summary>
        public void Release()
        {
            foreach (int scan in held.Keys.ToList())
            {
                Up(scan);
            }
        }

        void SayStick(int port)
        {
            IEnumerable<string> names = held.Values.OfType<Switch>().Where(one => one.Item1 == port).Select(one => one.Item2).Distinct();
            say(string.Join(" ", new[] { "joystick", port.ToString() }.Concat(names.OrderBy(name => name, StringComparer.Ordinal))));
        }
    }
}
