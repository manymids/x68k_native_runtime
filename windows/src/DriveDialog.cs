using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text;
using System.Windows.Forms;

namespace XnrWindow
{
    /// <summary>Persistent settings for the "ドライブを開く" dialog.</summary>
    sealed class DriveConfig
    {
        public static readonly string[] HddLetters = { "C", "D" };

        public string DriveA = "";
        public bool WritableA;
        public string DriveB = "";
        public bool WritableB;
        public string HddLetter = "C";
        public string Hdd = "";
        public bool WritableHdd;
        public string Program = "COMMAND.X";
        public string PathEnv = @"A:\;A:\SYS;A:\BIN;";
        public List<string> Before = new List<string>();
        public List<string> Devices = new List<string>();

        public static DriveConfig Load(string file)
        {
            var config = new DriveConfig();
            string[] lines;
            try
            {
                lines = File.ReadAllLines(file, Encoding.UTF8);
            }
            catch (IOException)
            {
                return config;
            }
            catch (UnauthorizedAccessException)
            {
                return config;
            }
            foreach (string line in lines)
            {
                int sep = line.IndexOf('=');
                if (sep <= 0)
                {
                    continue;
                }
                string key = line.Substring(0, sep).Trim();
                string value = line.Substring(sep + 1);
                switch (key)
                {
                    case "drive_a": config.DriveA = value; break;
                    case "writable_a": config.WritableA = value == "1"; break;
                    case "drive_b": config.DriveB = value; break;
                    case "writable_b": config.WritableB = value == "1"; break;
                    case "hdd_letter":
                        string letter = value.Trim().ToUpperInvariant();
                        if (HddLetters.Contains(letter))
                        {
                            config.HddLetter = letter;
                        }
                        break;
                    case "hdd": config.Hdd = value; break;
                    case "writable_hdd": config.WritableHdd = value == "1"; break;
                    case "program": config.Program = value; break;
                    case "path": config.PathEnv = value; break;
                    case "before":
                        if (value.Trim().Length > 0)
                        {
                            config.Before.Add(value);
                        }
                        break;
                    case "device":
                        if (value.Trim().Length > 0)
                        {
                            config.Devices.Add(value);
                        }
                        break;
                }
            }
            return config;
        }

        public void Save(string file)
        {
            var lines = new List<string>
            {
                "drive_a=" + DriveA,
                "writable_a=" + (WritableA ? "1" : "0"),
                "drive_b=" + DriveB,
                "writable_b=" + (WritableB ? "1" : "0"),
                "hdd_letter=" + HddLetter,
                "hdd=" + Hdd,
                "writable_hdd=" + (WritableHdd ? "1" : "0"),
                "program=" + Program,
                "path=" + PathEnv,
            };
            foreach (string line in Before.Where(one => one.Trim().Length > 0))
            {
                lines.Add("before=" + line.Trim());
            }
            foreach (string line in Devices.Where(one => one.Trim().Length > 0))
            {
                lines.Add("device=" + line.Trim());
            }
            try
            {
                File.WriteAllLines(file, lines, new UTF8Encoding(false));
            }
            catch (IOException)
            {
            }
            catch (UnauthorizedAccessException)
            {
            }
        }

        static bool Exists(string path)
        {
            return File.Exists(path) || Directory.Exists(path);
        }

        /// <summary>Builds a Job for `xnr play`, or null when a required path or program is missing.</summary>
        public Job BuildJob(string games)
        {
            string[] words = (Program ?? "").Trim().Split(new[] { ' ' }, 2, StringSplitOptions.RemoveEmptyEntries);
            string a = (DriveA ?? "").Trim();
            string b = (DriveB ?? "").Trim();
            string h = (Hdd ?? "").Trim();
            bool hddOnly = a.Length == 0 && h.Length > 0;
            if (words.Length == 0)
            {
                return null;
            }
            if (hddOnly)
            {
                if (!Exists(h))
                {
                    return null;
                }
            }
            else if (!Exists(a))
            {
                return null;
            }
            if (b.Length > 0 && !Exists(b))
            {
                return null;
            }
            if (!hddOnly && h.Length > 0 && !Exists(h))
            {
                return null;
            }
            var lines = new List<string>();
            if ((PathEnv ?? "").Trim().Length > 0)
            {
                lines.AddRange(new[] { "--path", PathEnv.Trim() });
            }
            foreach (string line in Before.Where(one => one.Trim().Length > 0))
            {
                lines.AddRange(new[] { "--before", line.Trim() });
            }
            foreach (string line in Devices.Where(one => one.Trim().Length > 0))
            {
                lines.AddRange(new[] { "--device", line.Trim() });
            }
            if (b.Length > 0)
            {
                lines.AddRange(new[] { "--mount", "B=" + b + (WritableB ? ":rw" : ":ro") });
            }
            if (hddOnly)
            {
                // On X68000 / Human68k, booting directly from HDD assigns the booted partition to A:.
                lines.AddRange(new[] { "--drive", h });
                if (WritableHdd)
                {
                    lines.Add("--writable");
                }
            }
            else
            {
                if (h.Length > 0)
                {
                    string letter = HddLetters.Contains(HddLetter) ? HddLetter : "C";
                    lines.AddRange(new[] { "--mount", letter + "=" + h + (WritableHdd ? ":rw" : ":ro") });
                }
                lines.AddRange(new[] { "--drive", a });
                if (WritableA)
                {
                    lines.Add("--writable");
                }
            }
            lines.AddRange(Game.Font(games));
            lines.AddRange(words);
            return new Job { Title = words[0], Arguments = lines };
        }
    }

    /// <summary>Asks for drives (A, optional B, optional HDD image) and for the program to run.</summary>
    sealed class DriveDialog : Form
    {
        readonly TextBox driveA = new TextBox(), driveB = new TextBox(), hdd = new TextBox();
        readonly TextBox program = new TextBox(), path = new TextBox(), before = new TextBox(), devices = new TextBox();
        readonly CheckBox writableA = new CheckBox { Text = "ドライブ A に書き込みを許す（元のファイルが変わります）", AutoSize = true };
        readonly CheckBox writableB = new CheckBox { Text = "ドライブ B に書き込みを許す", AutoSize = true };
        readonly CheckBox writableHdd = new CheckBox { Text = "HDD に書き込みを許す", AutoSize = true };
        readonly ComboBox hddLetter = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 54 };

        public DriveDialog(DriveConfig initial)
        {
            Text = "ドライブを開く";
            Font = SystemFonts.MessageBoxFont;
            AutoScaleMode = AutoScaleMode.Font;
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = MinimizeBox = ShowInTaskbar = false;
            StartPosition = FormStartPosition.CenterParent;
            AutoSize = true;
            AutoSizeMode = AutoSizeMode.GrowAndShrink;
            var table = new TableLayoutPanel { ColumnCount = 4, AutoSize = true, Padding = new Padding(12) };

            driveA.Text = initial.DriveA ?? "";
            writableA.Checked = initial.WritableA;
            driveB.Text = initial.DriveB ?? "";
            writableB.Checked = initial.WritableB;
            hdd.Text = initial.Hdd ?? "";
            writableHdd.Checked = initial.WritableHdd;
            foreach (string letter in DriveConfig.HddLetters)
            {
                hddLetter.Items.Add(letter + ":");
            }
            int selected = Array.IndexOf(DriveConfig.HddLetters, initial.HddLetter);
            hddLetter.SelectedIndex = selected >= 0 ? selected : 0;

            program.Text = string.IsNullOrWhiteSpace(initial.Program) ? "COMMAND.X" : initial.Program;
            path.Text = initial.PathEnv ?? @"A:\;A:\SYS;A:\BIN;";
            before.Lines = initial.Before.ToArray();
            devices.Lines = initial.Devices.ToArray();
            before.Multiline = devices.Multiline = true;
            before.AcceptsReturn = devices.AcceptsReturn = true;
            before.Height = devices.Height = 56;
            foreach (TextBox box in new[] { driveA, driveB, hdd, program, path, before, devices })
            {
                box.Width = 360;
                box.Anchor = AnchorStyles.Left | AnchorStyles.Right;
            }

            const string DiskFilter = "ディスクのイメージ (*.xdf;*.2hd;*.hdf;*.hds)|*.xdf;*.2hd;*.hdf;*.hds|すべてのファイル|*.*";
            const string HddFilter = "HDD イメージ (*.hdf;*.hds)|*.hdf;*.hds|すべてのディスク (*.xdf;*.2hd;*.hdf;*.hds)|*.xdf;*.2hd;*.hdf;*.hds|すべてのファイル|*.*";

            Row(table, "ドライブ A:", driveA, FolderButton("ドライブ A にするフォルダー", driveA), ImageButton(DiskFilter, driveA));
            Row(table, "", writableA);

            Row(table, "ドライブ B（省略可）:", driveB, FolderButton("ドライブ B にするフォルダー", driveB), ImageButton(DiskFilter, driveB));
            Row(table, "", writableB);

            var hddLabel = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0), Anchor = AnchorStyles.Left };
            hddLabel.Controls.Add(new Label { Text = "HDD（省略可）:", AutoSize = true, Margin = new Padding(0, 5, 4, 0) });
            hddLabel.Controls.Add(hddLetter);
            var clearHdd = new Button { Text = "クリア", AutoSize = true };
            clearHdd.Click += (sender, e) => hdd.Text = "";
            RowControl(table, hddLabel, hdd, ImageButton(HddFilter, hdd), clearHdd);
            Row(table, "", writableHdd);

            Row(table, "プログラムと引数:", program);
            Row(table, "PATH:", path);
            Row(table, "先に動かすもの:\n（1 行に 1 つ）", before);
            Row(table, "デバイスドライバー:\n（1 行に 1 つ）", devices);
            var ok = new Button { Text = "起動", DialogResult = DialogResult.OK, AutoSize = true };
            var cancel = new Button { Text = "やめる", DialogResult = DialogResult.Cancel, AutoSize = true };
            Row(table, "", new Label { AutoSize = true, Text = "例: COMMAND.X" });
            table.Controls.Add(ok, 2, table.RowCount);
            table.Controls.Add(cancel, 3, table.RowCount);
            Controls.Add(table);
            AcceptButton = ok;
            CancelButton = cancel;
        }

        Button FolderButton(string description, TextBox target)
        {
            var button = new Button { Text = "フォルダー…", AutoSize = true };
            button.Click += (sender, e) =>
            {
                using (var ask = new FolderBrowserDialog { Description = description, SelectedPath = Directory.Exists(target.Text) ? target.Text : "" })
                {
                    if (ask.ShowDialog(this) == DialogResult.OK)
                    {
                        target.Text = ask.SelectedPath;
                    }
                }
            };
            return button;
        }

        Button ImageButton(string filter, TextBox target)
        {
            var button = new Button { Text = "イメージ…", AutoSize = true };
            button.Click += (sender, e) =>
            {
                using (var ask = new OpenFileDialog { Filter = filter })
                {
                    if (ask.ShowDialog(this) == DialogResult.OK)
                    {
                        target.Text = ask.FileName;
                    }
                }
            };
            return button;
        }

        static void Row(TableLayoutPanel table, string name, params Control[] controls)
        {
            RowControl(table, new Label { Text = name, AutoSize = true, Anchor = AnchorStyles.Left }, controls);
        }

        static void RowControl(TableLayoutPanel table, Control label, params Control[] controls)
        {
            int row = table.RowCount++;
            table.Controls.Add(label, 0, row);
            for (int at = 0; at < controls.Length; at++)
            {
                table.Controls.Add(controls[at], at + 1, row);
            }
            if (controls.Length == 1 && controls[0] is CheckBox)
            {
                table.SetColumnSpan(controls[0], 3);
            }
        }

        /// <summary>Reads the current dialog fields into a DriveConfig.</summary>
        public DriveConfig Config()
        {
            string letter = hddLetter.SelectedIndex >= 0 ? DriveConfig.HddLetters[hddLetter.SelectedIndex] : "C";
            return new DriveConfig
            {
                DriveA = driveA.Text.Trim(),
                WritableA = writableA.Checked,
                DriveB = driveB.Text.Trim(),
                WritableB = writableB.Checked,
                HddLetter = letter,
                Hdd = hdd.Text.Trim(),
                WritableHdd = writableHdd.Checked,
                Program = program.Text.Trim(),
                PathEnv = path.Text.Trim(),
                Before = before.Lines.Where(line => line.Trim().Length > 0).Select(line => line.Trim()).ToList(),
                Devices = devices.Lines.Where(line => line.Trim().Length > 0).Select(line => line.Trim()).ToList(),
            };
        }

        /// <summary>What was asked for, or null when something is missing.</summary>
        public Job Job(string games)
        {
            return Config().BuildJob(games);
        }
    }
}
