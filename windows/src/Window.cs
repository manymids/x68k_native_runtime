using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Linq;
using System.Text;
using System.Windows.Forms;

namespace XnrWindow
{
    /// <summary>How the window begins.</summary>
    sealed class Options
    {
        public string Games, Record, Play;
        public int Volume = 100;
        /// <summary>In MB, or 0 for what was chosen before.</summary>
        public int Memory;
        public int Clock;
        /// <summary>The processor and the engines, or null for what was chosen before.</summary>
        public string Cpu, Ext;
        /// <summary>The name of an instrument, "none", or null for what was chosen before.</summary>
        public string Midi;
        public List<string> Run;
    }

    sealed class Window : Form, IMessageFilter
    {
        const string NoJapanese = "日本語入力はできません（半角の英数字とカナだけ）";
        const string PadHint = "ゲームパッド：START = SPACE、BACK = ESC、L = 1、R = 2、L2 = F1、R2 = RET";
        readonly string home = AppDomain.CurrentDomain.BaseDirectory;
        readonly Options options;
        readonly MenuStrip menu = new MenuStrip();
        readonly StatusStrip strip = new StatusStrip();
        readonly ToolStripStatusLabel state = new ToolStripStatusLabel(), input = new ToolStripStatusLabel { Spring = true, TextAlign = ContentAlignment.MiddleRight };
        readonly Screen68 screen = new Screen68 { Dock = DockStyle.Fill };
        readonly ToolStripMenuItem stick, padKeys, mouse, pause, reset, stop, save, load, picture, whole, others;
        readonly Keys68 keys;
        readonly Timer clock = new Timer { Interval = 200 }, look = new Timer { Interval = 10 };
        readonly Gamepads pads = new Gamepads();
        Run run;
        Job job;
        bool inMenu, moreInput;
        string lastInput = "";

        /// <summary>One run of a program. What comes from an old one is not taken for the new one's.</summary>
        sealed class Run : IHost
        {
            readonly Window window;
            public Speaker Speaker;
            /// <summary>Null when the user wants no instrument.</summary>
            public Synth Synth;
            public Child Child;
            public bool Over;

            public Run(Window window)
            {
                this.window = window;
            }

            public void Picture(int width, int height, byte[] dots)
            {
                if (window.run == this)
                {
                    window.screen.Show68(width, height, dots);
                }
            }

            public void Sound(byte[] samples, int length)
            {
                Speaker.Put(samples, length);
            }

            public void Midi(byte[] records, int length)
            {
                if (Synth != null)
                {
                    Synth.Put(records, length);
                }
            }

            public void Said(string line)
            {
                window.Log(line);
            }

            public void Kept(string said)
            {
                window.Log("the state: " + said);
                try
                {
                    window.BeginInvoke((Action)(() => window.state.Text = States.Words(said)));
                }
                catch (InvalidOperationException)
                {
                    // The window is gone.
                }
            }

            public void Ended(string why)
            {
                try
                {
                    window.BeginInvoke((Action)(() => window.Finish(this, why)));
                }
                catch (InvalidOperationException)
                {
                    // The window is gone.
                }
            }
        }

        public Window(Options options)
        {
            this.options = options;
            Text = "XNR";
            Font = SystemFonts.MessageBoxFont;
            AutoScaleMode = AutoScaleMode.Dpi;
            KeyPreview = true;
            AllowDrop = true;
            keys = new Keys68(Say);

            var file = new ToolStripMenuItem("ファイル(&F)");
            file.DropDownOpening += (sender, e) => List(file);
            file.DropDownItems.Add("");
            stick = Check("カーソルキー、Z、X をジョイスティックにする", () => keys.StickIsKeys = stick.Checked);
            padKeys = Check("ゲームパッドをカーソルキー、Z、X にする", () => keys.PadIsKeys = padKeys.Checked);
            mouse = Check("画面のクリックでマウスを渡す（中ボタンか Alt で戻る）", Tell);
            others = new ToolStripMenuItem("X68000 だけのキー");
            foreach (KeyValuePair<string, int> key in Keys68.Others)
            {
                int number = key.Value;
                others.DropDownItems.Add(key.Key, null, (sender, e) =>
                {
                    Say(string.Format("press key {0:x2}", number));
                    Say(string.Format("release key {0:x2}", number));
                });
            }
            var hands = new ToolStripMenuItem("入力(&I)");
            hands.DropDownItems.AddRange(new ToolStripItem[] { stick, padKeys, mouse, others, new ToolStripSeparator(), new ToolStripMenuItem(PadHint) { Enabled = false }, new ToolStripMenuItem(NoJapanese) { Enabled = false } });

            pause = Check("止めておく", Pause);
            reset = new ToolStripMenuItem("はじめから", null, (sender, e) => Begin(job));
            stop = new ToolStripMenuItem("やめる", null, (sender, e) => Quit());
            save = new ToolStripMenuItem("途中を保存");
            load = new ToolStripMenuItem("途中から再開");
            var playing = new ToolStripMenuItem("動作(&R)");
            playing.DropDownItems.AddRange(new ToolStripItem[] { pause, reset, stop, new ToolStripSeparator(), save, load });
            playing.DropDownOpening += (sender, e) => ListStates();

            picture = new ToolStripMenuItem("画面を保存", null, (sender, e) => SavePicture()) { ShortcutKeyDisplayString = "F12" };
            whole = Check("全画面", Whole);
            whole.ShortcutKeyDisplayString = "F11";
            var view = new ToolStripMenuItem("画面(&V)");
            view.DropDownItems.AddRange(new ToolStripItem[] { picture, whole });

            var sound = new ToolStripMenuItem("音量(&S)");
            foreach (int volume in new[] { 100, 70, 50, 30, 15, 0 }.Union(new[] { options.Volume }).OrderByDescending(one => one))
            {
                int chosen = volume;
                var item = new ToolStripMenuItem(volume == 0 ? "音を消す" : volume + " %") { Checked = volume == options.Volume };
                item.Click += (sender, e) =>
                {
                    options.Volume = chosen;
                    foreach (ToolStripMenuItem one in sound.DropDownItems)
                    {
                        one.Checked = one == item;
                    }
                    if (run != null)
                    {
                        run.Speaker.Volume = chosen;
                        if (run.Synth != null)
                        {
                            run.Synth.Volume = chosen;
                        }
                    }
                };
                sound.DropDownItems.Add(item);
            }

            string keptMidi = Path.Combine(home, "midi.txt");
            List<string> instruments = Synth.All();
            options.Midi = options.Midi ?? Synth.Kept(keptMidi, instruments);
            var midi = new ToolStripMenuItem("MIDI 音源(&D)");
            foreach (string name in new[] { Synth.None }.Concat(instruments).Union(new[] { options.Midi }))
            {
                string chosen = name;
                bool there = name == Synth.None || instruments.Contains(name);
                string text = name == Synth.None ? "つながない" : name.Replace("&", "&&") + (there ? "" : "（見つかりません）");
                var item = new ToolStripMenuItem(text) { Checked = name == options.Midi };
                item.Click += (sender, e) =>
                {
                    options.Midi = chosen;
                    foreach (ToolStripMenuItem one in midi.DropDownItems.OfType<ToolStripMenuItem>())
                    {
                        one.Checked = one == item;
                    }
                    Keep(keptMidi, chosen);
                };
                midi.DropDownItems.Add(item);
            }
            midi.DropDownItems.Add(new ToolStripSeparator());
            midi.DropDownItems.Add(new ToolStripMenuItem("次に始めるときから変わります") { Enabled = false });
            midi.DropDownItems.Add(new ToolStripMenuItem("ゲームの設定で MIDI の音源を選ぶと鳴ります") { Enabled = false });

            string kept = Path.Combine(home, "memory.txt");
            if (options.Memory == 0)
            {
                options.Memory = Memory.Kept(kept);
            }
            var memory = new ToolStripMenuItem("メモリー(&M)");
            foreach (int size in Memory.Sizes.Union(new[] { options.Memory }).OrderBy(one => one))
            {
                int chosen = size;
                var item = new ToolStripMenuItem(size + " MB") { Checked = size == options.Memory };
                item.Click += (sender, e) =>
                {
                    options.Memory = chosen;
                    foreach (ToolStripMenuItem one in memory.DropDownItems.OfType<ToolStripMenuItem>())
                    {
                        one.Checked = one == item;
                    }
                    Keep(kept, chosen.ToString());
                };
                memory.DropDownItems.Add(item);
            }
            memory.DropDownItems.Add(new ToolStripSeparator());
            memory.DropDownItems.Add(new ToolStripMenuItem("次に始めるときから変わります") { Enabled = false });

            string keptClock = Path.Combine(home, "clock.txt");
            if (options.Clock == 0)
            {
                options.Clock = Clock.Kept(keptClock);
            }
            var clockMenu = new ToolStripMenuItem("クロック(&C)");
            foreach (int mhz in Clock.Presets.Union(new[] { options.Clock }).OrderBy(one => one))
            {
                int chosen = mhz;
                var item = new ToolStripMenuItem(mhz + " MHz") { Checked = mhz == options.Clock };
                item.Click += (sender, e) =>
                {
                    options.Clock = chosen;
                    foreach (ToolStripMenuItem one in clockMenu.DropDownItems.OfType<ToolStripMenuItem>())
                    {
                        one.Checked = one == item;
                    }
                    Keep(keptClock, chosen.ToString());
                };
                clockMenu.DropDownItems.Add(item);
            }
            clockMenu.DropDownItems.Add(new ToolStripSeparator());
            clockMenu.DropDownItems.Add(new ToolStripMenuItem("次に始めるときから変わります") { Enabled = false });

            string keptCpu = Path.Combine(home, "cpu.txt");
            options.Cpu = options.Cpu ?? Processor.Kept(keptCpu);
            var cpuMenu = new ToolStripMenuItem("CPU(&P)");
            foreach (string model in Processor.Models)
            {
                string chosen = model;
                var item = new ToolStripMenuItem(model.ToUpperInvariant().Replace("+", " + ")) { Checked = model == options.Cpu };
                item.Click += (sender, e) =>
                {
                    options.Cpu = chosen;
                    foreach (ToolStripMenuItem one in cpuMenu.DropDownItems.OfType<ToolStripMenuItem>())
                    {
                        one.Checked = one == item;
                    }
                    Keep(keptCpu, chosen);
                };
                cpuMenu.DropDownItems.Add(item);
            }
            cpuMenu.DropDownItems.Add(new ToolStripSeparator());
            cpuMenu.DropDownItems.Add(new ToolStripMenuItem("次に始めるときから変わります") { Enabled = false });

            string keptExt = Path.Combine(home, "ext.txt");
            options.Ext = options.Ext ?? Processor.KeptEngines(keptExt);
            var extMenu = new ToolStripMenuItem("拡張(&E)");
            foreach (string engine in Processor.Engines)
            {
                string chosen = engine;
                string text = engine == "sylvia" ? "Sylvia（スプライト）" : engine == "olivia" ? "Olivia（3D）" : "まーきゅりーゆにっと（PCM・FM）";
                var item = new ToolStripMenuItem(text) { CheckOnClick = true, Checked = options.Ext.Split(',').Contains(engine) };
                item.CheckedChanged += (sender, e) =>
                {
                    options.Ext = Processor.Switch(options.Ext, chosen, item.Checked);
                    Keep(keptExt, options.Ext);
                };
                extMenu.DropDownItems.Add(item);
            }
            extMenu.DropDownItems.Add(new ToolStripSeparator());
            extMenu.DropDownItems.Add(new ToolStripMenuItem("次に始めるときから変わります") { Enabled = false });

            menu.Items.AddRange(new ToolStripItem[] { file, playing, hands, view, sound, midi, memory, clockMenu, cpuMenu, extMenu });
            menu.MenuActivate += (sender, e) =>
            {
                inMenu = true;
                LetGo();
            };
            menu.MenuDeactivate += (sender, e) => inMenu = false;
            strip.Items.AddRange(new ToolStripItem[] { state, input });
            Controls.AddRange(new Control[] { screen, strip, menu });
            MainMenuStrip = menu;
            float scale = DeviceDpi / 96f;
            ClientSize = new Size((int)(1024 * scale), (int)(768 * scale) + menu.PreferredSize.Height + strip.PreferredSize.Height);
            StartPosition = FormStartPosition.CenterScreen;

            screen.Mouse68 += Say;
            screen.Caught += Tell;
            clock.Tick += (sender, e) =>
            {
                if (moreInput)
                {
                    moreInput = false;
                    input.Text = "入力: " + lastInput;
                }
            };
            clock.Start();
            look.Tick += (sender, e) => keys.Pads(pads.Read(), run != null && !inMenu && !pause.Checked && ActiveForm == this);
            look.Start();
            Application.AddMessageFilter(this);
            Tell();
        }

        /// <summary>Writes what the user has chosen, for the next time.</summary>
        void Keep(string file, string chosen)
        {
            try
            {
                File.WriteAllText(file, chosen);
            }
            catch (Exception fault)
            {
                if (!(fault is IOException || fault is UnauthorizedAccessException))
                {
                    throw;
                }
                state.Text = "次の起動まで覚えておけません: " + fault.Message;
            }
        }

        static ToolStripMenuItem Check(string text, Action changed)
        {
            var item = new ToolStripMenuItem(text) { CheckOnClick = true };
            item.CheckedChanged += (sender, e) => changed();
            return item;
        }

        protected override void OnShown(EventArgs e)
        {
            base.OnShown(e);
            if (options.Run != null)
            {
                Begin(new Job { Title = "XNR", Arguments = options.Run });
            }
            else if (options.Play != null)
            {
                Game game = Game.All(options.Games).FirstOrDefault(one => one.Name == options.Play);
                if (game != null)
                {
                    Play(game);
                }
                else
                {
                    screen.Words = "ゲーム " + options.Play + " が " + options.Games + " にありません";
                }
            }
        }

        /// <summary>The menu of files, with the games that are there now.</summary>
        void List(ToolStripMenuItem file)
        {
            file.DropDownItems.Clear();
            foreach (Game game in Game.All(options.Games))
            {
                Game chosen = game;
                file.DropDownItems.Add(new ToolStripMenuItem(game.Title.Replace("&", "&&"), null, (sender, e) => Play(chosen)) { ShortcutKeyDisplayString = game.Hint });
            }
            if (file.DropDownItems.Count == 0)
            {
                file.DropDownItems.Add(new ToolStripMenuItem("ゲームは " + options.Games + " に置きます") { Enabled = false });
            }
            file.DropDownItems.Add(new ToolStripSeparator());
            file.DropDownItems.Add("ドライブを開く…", null, (sender, e) => Open("", ""));
            file.DropDownItems.Add("閉じる", null, (sender, e) => Close());
        }

        /// <summary>The places for the game that runs, or that ran last, as they are now.</summary>
        void ListStates()
        {
            save.DropDownItems.Clear();
            load.DropDownItems.Clear();
            save.Enabled = run != null;
            load.Enabled = job != null;
            if (job == null)
            {
                return;
            }
            var states = new States(Path.Combine(home, "states"), job);
            for (int place = 1; place <= States.Places; place++)
            {
                int chosen = place;
                save.DropDownItems.Add(states.Name(place), null, (sender, e) => KeepAt(states, chosen));
                var item = new ToolStripMenuItem(states.Name(place), null, (sender, e) => GoFrom(states.File(chosen))) { Enabled = states.Has(place) };
                load.DropDownItems.Add(item);
            }
        }

        void KeepAt(States states, int place)
        {
            if (run == null || states.Has(place) && MessageBox.Show(this, "前に保存した途中があります。上書きしますか？\n\n" + states.Name(place), Text, MessageBoxButtons.OKCancel, MessageBoxIcon.Question) != DialogResult.OK)
            {
                return;
            }
            try
            {
                string file = states.New(place);
                // The game may have ended while the question stood there.
                if (run != null)
                {
                    run.Child.Say("save " + file);
                }
            }
            catch (Exception fault)
            {
                if (!(fault is IOException || fault is UnauthorizedAccessException))
                {
                    throw;
                }
                state.Text = "途中を保存できません：" + fault.Message;
            }
        }

        void GoFrom(string file)
        {
            if (run == null)
            {
                Begin(job, file);
                return;
            }
            LetGo();
            run.Child.Say("load " + file);
            pause.Checked = false;
        }

        void Play(Game game)
        {
            try
            {
                Quit();
                Begin(game.Job(Path.Combine(home, "saves")));
            }
            catch (Exception fault)
            {
                if (!(fault is IOException || fault is UnauthorizedAccessException))
                {
                    throw;
                }
                screen.Words = fault.Message;
            }
        }

        void Open(string drive, string program)
        {
            string keptDrive = Path.Combine(home, "drive.txt");
            DriveConfig initial = DriveConfig.Load(keptDrive);
            if (!string.IsNullOrEmpty(drive))
            {
                initial.DriveA = drive;
            }
            if (!string.IsNullOrEmpty(program))
            {
                initial.Program = program;
            }
            using (var ask = new DriveDialog(initial))
            {
                if (ask.ShowDialog(this) != DialogResult.OK)
                {
                    return;
                }
                DriveConfig chosen = ask.Config();
                Job asked = chosen.BuildJob(options.Games);
                if (asked == null)
                {
                    MessageBox.Show(this, "指定されたドライブが見つからないか、プログラムの名前がありません。", Text, MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    return;
                }
                chosen.Save(keptDrive);
                Begin(asked);
            }
        }

        /// <summary>With a state it goes on from there.</summary>
        void Begin(Job asked, string from = null)
        {
            Quit();
            job = asked;
            screen.Clear();
            stick.Checked = asked.Stick;
            mouse.Checked = !asked.Stick;
            pause.Checked = false;
            List<string> arguments = Processor.With(options.Cpu, options.Ext, Clock.With(options.Clock, Memory.With(options.Memory, asked.Arguments))).ToList();
            Log(asked.Title + " begins: " + string.Join(" | ", arguments));
            var next = new Run(this);
            try
            {
                next.Speaker = new Speaker(options.Volume, options.Record);
            }
            catch (Exception fault)
            {
                if (!(fault is IOException || fault is UnauthorizedAccessException || fault is ArgumentException || fault is NotSupportedException))
                {
                    throw;
                }
                screen.Words = "音を録れません: " + fault.Message;
                Tell();
                return;
            }
            next.Synth = Synth.Open(options.Midi, options.Volume);
            if (next.Synth == null && options.Midi != Synth.None)
            {
                Log("midi: cannot open " + options.Midi);
                state.Text = "MIDI 音源を使えません: " + options.Midi;
            }
            run = next;
            try
            {
                next.Child = new Child(Path.Combine(home, "xnr.exe"), new[] { "play", "--sound" }.Concat(next.Synth == null ? new string[0] : new[] { "--midi" }).Concat(from == null ? new string[0] : new[] { "--state", from }).Concat(arguments), next);
            }
            catch (System.ComponentModel.Win32Exception fault)
            {
                next.Speaker.Close();
                if (next.Synth != null)
                {
                    next.Synth.Close();
                }
                run = null;
                screen.Words = "xnr.exe を起動できません: " + fault.Message;
            }
            Tell();
        }

        /// <summary>Ends what runs, without a word on the screen.</summary>
        void Quit()
        {
            Run old = run;
            if (old != null)
            {
                LetGo();
                run = null;
                old.Child.Stop();
                Close(old);
                screen.Clear();
                Tell();
            }
        }

        void Close(Run old)
        {
            if (!old.Over)
            {
                old.Over = true;
                Log(old.Speaker.Close());
                if (old.Synth != null)
                {
                    Log(old.Synth.Close());
                }
                Log(string.Format("drawing: {0} pictures, the longest {1:0} ms", screen.Drawn, screen.Longest));
            }
        }

        void Finish(Run old, string why)
        {
            if (old == run)
            {
                LetGo();
                Close(old);
                run = null;
                Log("ended: " + why);
                string kind = why.StartsWith("unsupported", StringComparison.Ordinal) ? "XNR がまだ持たない呼び出しで止まりました" : "終わりました";
                screen.Words = kind + "\n\n" + why.Trim();
                Tell();
            }
        }

        void Pause()
        {
            if (run != null)
            {
                LetGo();
                run.Speaker.Rest(pause.Checked);
                if (run.Synth != null)
                {
                    run.Synth.Rest(pause.Checked);
                }
                run.Child.Say(pause.Checked ? "pause" : "resume");
                Tell();
            }
        }

        /// <summary>A line of an input log for the guest.</summary>
        void Say(string line)
        {
            // What is released while it is paused has to be told.
            if (run != null && run.Child != null)
            {
                run.Child.Say(line);
                lastInput = line;
                moreInput = true;
            }
        }

        void LetGo()
        {
            keys.Release();
            screen.LetGo();
        }

        void Tell()
        {
            // Nobody else would take what the mouse says.
            screen.Catches = mouse.Checked && run != null && !pause.Checked;
            pause.Enabled = stop.Enabled = others.Enabled = run != null;
            reset.Enabled = job != null;
            string title = job == null ? "" : job.Title;
            Text = title.Length > 0 && title != "XNR" ? title + " - XNR" : "XNR";
            state.Text = run == null ? "「ファイル」から選ぶか、.X のファイルをここに落としてください"
                : pause.Checked ? "止めています"
                : screen.HasMouse ? "マウスを渡しています（中ボタンか Alt で戻る）"
                : job.Hint.Length > 0 ? job.Hint + "　A = Z、B = X"
                : NoJapanese;
        }

        void SavePicture()
        {
            using (Bitmap copy = screen.Copy())
            {
                if (copy == null)
                {
                    return;
                }
                try
                {
                    string folder = Path.Combine(home, "pictures");
                    Directory.CreateDirectory(folder);
                    string file = Path.Combine(folder, DateTime.Now.ToString("yyyyMMdd-HHmmss-fff") + ".png");
                    copy.Save(file, ImageFormat.Png);
                    state.Text = "保存しました: " + file;
                }
                catch (Exception fault)
                {
                    // Of a full disk GDI+ tells in its own way.
                    if (!(fault is IOException || fault is UnauthorizedAccessException || fault is System.Runtime.InteropServices.ExternalException))
                    {
                        throw;
                    }
                    state.Text = "保存できません: " + fault.Message;
                }
            }
        }

        void Whole()
        {
            menu.Visible = strip.Visible = !whole.Checked;
            WindowState = FormWindowState.Normal;
            FormBorderStyle = whole.Checked ? FormBorderStyle.None : FormBorderStyle.Sizable;
            WindowState = whole.Checked ? FormWindowState.Maximized : FormWindowState.Normal;
        }

        /// <summary>The keys for the guest, before the window makes something of them.</summary>
        public bool PreFilterMessage(ref Message message)
        {
            const int down = 0x100, up = 0x101, systemDown = 0x104, systemUp = 0x105;
            if (message.Msg != down && message.Msg != up && message.Msg != systemDown && message.Msg != systemUp)
            {
                return false;
            }
            Control target = FromChildHandle(message.HWnd);
            if (target == null || target.FindForm() != this || inMenu)
            {
                return false;
            }
            var key = (Keys)(int)message.WParam;
            long more = (long)message.LParam;
            bool goesDown = message.Msg == down || message.Msg == systemDown, again = (more & 1 << 30) != 0, withAlt = (more & 1 << 29) != 0;
            if (key == Keys.F11 || key == Keys.F12)
            {
                if (goesDown && !again && key == Keys.F11)
                {
                    whole.Checked = !whole.Checked;
                }
                else if (goesDown && !again)
                {
                    SavePicture();
                }
                return true;
            }
            int scan = (int)(more >> 16 & 0x1FF);
            if (!goesDown)
            {
                bool known = keys.Up(scan);
                return key == Keys.ShiftKey && (ModifierKeys & Keys.Shift) == 0 ? keys.NoShift() | known : known;
            }
            if (key == Keys.Menu)
            {
                LetGo();
            }
            if (key == Keys.Menu || withAlt || run == null || pause.Checked)
            {
                return false;
            }
            bool means = keys.Down(scan);
            if (!means && !again)
            {
                // Nothing is lost without a word.
                moreInput = false;
                input.Text = Keys68.WritesJapanese(scan) ? NoJapanese : "このキーは X68000 にありません";
            }
            return means;
        }

        protected override void OnDeactivate(EventArgs e)
        {
            base.OnDeactivate(e);
            LetGo();
        }

        protected override void OnDragEnter(DragEventArgs e)
        {
            e.Effect = e.Data.GetDataPresent(DataFormats.FileDrop) ? DragDropEffects.Copy : DragDropEffects.None;
        }

        /// <summary>A program is run from its folder. A folder or an image is a drive.</summary>
        protected override void OnDragDrop(DragEventArgs e)
        {
            string file = ((string[])e.Data.GetData(DataFormats.FileDrop))[0];
            bool program = File.Exists(file) && new[] { ".x", ".r" }.Contains(Path.GetExtension(file).ToLowerInvariant());
            // The other program waits until the drop is over.
            BeginInvoke((Action)(() => Open(program ? Path.GetDirectoryName(file) : file, program ? Path.GetFileName(file) : "COMMAND.X")));
        }

        protected override void OnFormClosing(FormClosingEventArgs e)
        {
            Quit();
            Application.RemoveMessageFilter(this);
            base.OnFormClosing(e);
        }

        void Log(string line)
        {
            lock (options)
            {
                try
                {
                    string file = Path.Combine(home, "xnr-window.log");
                    if (File.Exists(file) && new FileInfo(file).Length > 1000000)
                    {
                        File.Delete(file);
                    }
                    File.AppendAllText(file, DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss.f ") + line + Environment.NewLine, Encoding.UTF8);
                }
                catch (IOException)
                {
                    // Another window writes it now.
                }
                catch (UnauthorizedAccessException)
                {
                    // It plays without a log too.
                }
            }
        }
    }
}
